use super::*;
use crate::audit_journal::JournalItem;
use crate::audit_journal::clearing::{
    ClearScope, KEPT, RETENTION_AUDIT, RETENTION_KEY, RetentionSweep,
};
use crate::audit_journal::labels::Area;
use sn_domain::access::{AdminPrincipal, AdminRole};
use sn_domain::alerts::AlertKind;

fn principal(admin_id: AdminId, role: AdminRole) -> AdminPrincipal {
    AdminPrincipal {
        admin_id,
        role,
        permissions: Vec::new(),
        session_id: 1,
        api_key: None,
        utm_links: None,
        utm_sums: false,
        utm_sources: None,
        module_pages: Default::default(),
    }
}

async fn record(services: &Services, action: &str, days_ago: i32) -> i64 {
    let mut conn = services.store().conn().await.unwrap();
    let id = conn
        .audit()
        .record(&Actor::System.audit(action, "client", None, serde_json::json!({})))
        .await
        .unwrap();
    sqlx::query(
        "UPDATE audit_log SET created_at = now() - make_interval(days => $2) WHERE id = $1",
    )
    .bind(id)
    .bind(days_ago)
    .execute(conn.conn())
    .await
    .unwrap();
    id
}

async fn left(services: &Services, ids: &[i64]) -> Vec<i64> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT id FROM audit_log WHERE id = ANY($1) ORDER BY id")
        .bind(ids)
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

async fn last_of(services: &Services, action: &str) -> JournalItem {
    let id: i64 = {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query_scalar("SELECT max(id) FROM audit_log WHERE action = $1")
            .bind(action)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    services.audit_journal().entry(id).await.unwrap()
}

fn field(item: &JournalItem, key: &str) -> (Option<String>, String) {
    let found = item.fields.iter().find(|f| f.key == key).unwrap();
    (found.label.clone(), found.value.clone())
}

fn security(got: &[crate::alerts::Alert]) -> Vec<String> {
    got.iter()
        .filter(|a| a.kind == AlertKind::Security)
        .map(|a| format!("{} → {}", a.html, a.path))
        .collect()
}

#[tokio::test]
async fn журнал_очищает_только_владелец_а_нужные_панели_записи_остаются() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let journal = services.audit_journal();
    let owner_id = owner(services).await;
    let owner = principal(owner_id, AdminRole::Owner);
    let old_settings = record(services, "settings.core", 120).await;
    let old_client = record(services, "client.block", 100).await;
    let old_unknown = record(services, "demo.something", 100).await;
    let fresh = record(services, "settings.core", 1).await;
    let mut kept = Vec::new();
    for action in KEPT {
        kept.push(record(services, action, 200).await);
    }
    let ours = [old_settings, old_client, old_unknown, fresh];

    for role in [
        AdminRole::Admin,
        AdminRole::Support,
        AdminRole::ReadOnly,
        AdminRole::Custom,
    ] {
        let other = principal(owner_id, role);
        assert_eq!(
            code(journal.clear_preview(&other, &ClearScope::default()).await),
            "auth.forbidden"
        );
        assert_eq!(
            code(
                journal
                    .clear(&other, &ClearScope::default(), (PASSWORD, None), None)
                    .await
            ),
            "auth.forbidden"
        );
    }
    let mut keyed = owner.clone();
    keyed.api_key = Some(1);
    assert_eq!(
        code(
            journal
                .clear(&keyed, &ClearScope::default(), (PASSWORD, None), None)
                .await
        ),
        "auth.forbidden"
    );
    assert_eq!(
        code(
            journal
                .clear(
                    &owner,
                    &ClearScope::default(),
                    ("не тот пароль", None),
                    None
                )
                .await
        ),
        "auth.wrong_password"
    );
    assert_eq!(left(services, &ours).await, ours);

    let month = ClearScope {
        older_than_days: Some(30),
        areas: None,
    };
    let preview = journal.clear_preview(&owner, &month).await.unwrap();
    assert_eq!(preview.removed, 3);
    assert_eq!(preview.spared, KEPT.len() as i64);
    let count = |area: Area| {
        preview
            .areas
            .iter()
            .find(|a| a.id == area)
            .map(|a| a.count)
            .unwrap()
    };
    assert_eq!(count(Area::Settings), 1);
    assert_eq!(count(Area::Clients), 1);
    assert_eq!(count(Area::Subscriptions), 0);
    assert_eq!(count(Area::Money), 0);

    let settings_only = ClearScope {
        older_than_days: Some(30),
        areas: Some(vec!["settings".into()]),
    };
    let done = journal
        .clear(
            &owner,
            &settings_only,
            (PASSWORD, None),
            Some("198.51.100.7".into()),
        )
        .await
        .unwrap();
    assert_eq!(done.removed, 1);
    assert_eq!(
        left(services, &ours).await,
        vec![old_client, old_unknown, fresh]
    );
    let item = services.audit_journal().entry(done.record).await.unwrap();
    assert_eq!(item.title, "Журнал действий очищен");
    assert_eq!(item.ip.as_deref(), Some("198.51.100.7"));
    assert_eq!(
        field(&item, "count"),
        (Some("Удалено записей".into()), "1".into())
    );
    assert_eq!(field(&item, "older_than_days").1, "старше 30 дней");
    assert_eq!(field(&item, "sections").1, "Настройки");
    let target = item.target.unwrap();
    assert_eq!(target.label, "Журнал действий");
    assert_eq!(target.link.as_deref(), Some("/admin/audit"));

    let all = journal
        .clear(&owner, &ClearScope::default(), (PASSWORD, None), None)
        .await
        .unwrap();
    assert!(all.removed >= 3, "{all:?}");
    assert!(left(services, &ours).await.is_empty());
    assert_eq!(left(services, &kept).await, kept);
    assert_eq!(left(services, &[done.record]).await, vec![done.record]);
    let item = services.audit_journal().entry(all.record).await.unwrap();
    assert_eq!(field(&item, "older_than_days").1, "все записи");
    assert_eq!(field(&item, "sections").1, "все");
    assert_eq!(
        field(&item, "spared").1,
        (KEPT.len() + 1).to_string(),
        "{item:?}"
    );
    assert_eq!(
        code(
            journal
                .clear(&owner, &ClearScope::default(), (PASSWORD, None), None)
                .await
        ),
        "audit.nothing_to_clear"
    );
    env.db.cleanup().await;
}

#[tokio::test]
async fn срок_хранения_по_умолчанию_выключен_и_удаляет_только_старое() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let journal = services.audit_journal();
    let owner_id = owner(services).await;
    let owner = principal(owner_id, AdminRole::Owner);
    let view = journal.retention(&owner).await.unwrap();
    assert_eq!(view.days, None);
    assert_eq!(view.choices, [30, 90, 180, 365]);
    assert!(view.can_manage);
    assert!(
        !journal
            .retention(&principal(owner_id, AdminRole::Admin))
            .await
            .unwrap()
            .can_manage
    );

    let ancient = record(services, "settings.core", 400).await;
    let needed = record(services, "subscription.add_days", 400).await;
    let recent = record(services, "settings.core", 10).await;
    let ours = [ancient, needed, recent];
    let mut sweep = RetentionSweep::starting_in(std::time::Duration::ZERO);
    assert_eq!(sweep.run(services).await.unwrap(), 0);
    assert!(journal.expire().await.unwrap().is_none());
    assert_eq!(left(services, &ours).await, ours);

    assert_eq!(
        code(
            journal
                .set_retention(&owner, Some(60), (PASSWORD, None), None)
                .await
        ),
        "audit.retention_days"
    );
    assert_eq!(
        code(
            journal
                .set_retention(
                    &principal(owner_id, AdminRole::Admin),
                    Some(90),
                    (PASSWORD, None),
                    None
                )
                .await
        ),
        "auth.forbidden"
    );
    assert_eq!(
        code(
            journal
                .set_retention(&owner, Some(90), ("не тот пароль", None), None)
                .await
        ),
        "auth.wrong_password"
    );
    let view = journal
        .set_retention(&owner, Some(90), (PASSWORD, None), None)
        .await
        .unwrap();
    assert_eq!(view.days, Some(90));
    let item = last_of(services, RETENTION_AUDIT).await;
    assert_eq!(item.title, "Изменён срок хранения журнала");
    assert_eq!(item.changes.len(), 1, "{item:?}");
    assert_eq!(item.changes[0].label, "Хранить записи");
    assert_eq!(item.changes[0].before, "всегда");
    assert_eq!(item.changes[0].after, "90 дней");

    let mut sweep = RetentionSweep::starting_in(std::time::Duration::ZERO);
    assert_eq!(sweep.run(services).await.unwrap(), 1);
    assert_eq!(left(services, &ours).await, vec![needed, recent]);
    assert_eq!(sweep.run(services).await.unwrap(), 0);
    let item = last_of(services, "audit.expired").await;
    assert_eq!(
        item.title,
        "Старые записи журнала удалены по сроку хранения"
    );
    assert_eq!(field(&item, "count").1, "1");
    assert_eq!(field(&item, "older_than_days").1, "старше 90 дней");
    assert!(item.fields.iter().all(|f| f.key != "sections"), "{item:?}");

    let view = journal
        .set_retention(&owner, None, (PASSWORD, None), None)
        .await
        .unwrap();
    assert_eq!(view.days, None);
    let saved = {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings().get(RETENTION_KEY).await.unwrap()
    };
    assert!(saved.is_none());
    let item = last_of(services, RETENTION_AUDIT).await;
    assert_eq!(item.changes[0].before, "90 дней");
    assert_eq!(item.changes[0].after, "всегда");
    let old = record(services, "settings.core", 400).await;
    assert!(journal.expire().await.unwrap().is_none());
    assert_eq!(left(services, &[old]).await, vec![old]);
    env.db.cleanup().await;
}

#[tokio::test]
async fn очистка_журнала_и_смена_срока_приходят_в_тему_безопасности() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let alerts = services.alerts();
    let journal = services.audit_journal();
    let owner = principal(owner(services).await, AdminRole::Owner);
    assert!(alerts.collect().await.unwrap().is_empty());
    record(services, "settings.core", 100).await;
    record(services, "client.block", 100).await;
    journal
        .clear(
            &owner,
            &ClearScope {
                older_than_days: Some(30),
                areas: Some(vec!["settings".into(), "clients".into()]),
            },
            (PASSWORD, None),
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        security(&alerts.collect().await.unwrap()),
        vec![
            "<b>Журнал действий очищен</b>\nКто: owner@example.com\nУдалено записей: 2\nКакие: старше 30 дней\nРазделы: Клиенты, Настройки → /admin/audit"
                .to_string()
        ]
    );
    assert!(security(&alerts.collect().await.unwrap()).is_empty());
    journal
        .set_retention(&owner, Some(180), (PASSWORD, None), None)
        .await
        .unwrap();
    assert_eq!(
        security(&alerts.collect().await.unwrap()),
        vec![
            "<b>Изменён срок хранения журнала действий</b>\nКто: owner@example.com\nБыло: всегда\nСтало: 180 дней → /admin/audit"
                .to_string()
        ]
    );
    record(services, "settings.core", 400).await;
    journal.expire().await.unwrap().unwrap();
    assert!(security(&alerts.collect().await.unwrap()).is_empty());
    env.db.cleanup().await;
}
