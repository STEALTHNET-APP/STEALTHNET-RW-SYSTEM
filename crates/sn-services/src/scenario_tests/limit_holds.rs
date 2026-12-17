use super::limits::{
    add_rule, at, exceeds, limits_kit, notices, rule, set_lifetime, trial_subscription, user_of,
};
use crate::checkout::testkit::*;
use crate::{EnvFallbacks, ServiceDeps, Services, SystemClock};
use chrono::{DateTime, Utc};
use sn_domain::alerts::AlertKind;
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::module::ModuleId;
use sn_domain::paging::PageRequest;
use sn_domain::subscription::Subscription;
use sn_domain::tariff::Tariff;
use sn_domain::traffic::GIB;
use sn_modules::catalog::limits::{
    self, Audience, ExceedFilter, LimitsModule, Period, Restriction, RuleInput,
};
use sn_modules::{ModuleConfig, ModuleContext, ModuleRegistry};
use sn_remnawave::{SquadRef, UserStatus};
use sn_store::Db;
use std::sync::Arc;
use uuid::Uuid;

fn held(period: Period, gb: f64, restriction: Restriction, hours: u32) -> RuleInput {
    RuleInput {
        hold_hours: Some(hours),
        ..rule(period, gb, restriction)
    }
}

fn personal(input: RuleInput, clients: &[ClientId]) -> RuleInput {
    RuleInput {
        audience: Audience::Clients,
        client_ids: clients.to_vec(),
        ..input
    }
}

async fn skip(services: &Services, clients: &[ClientId]) {
    let list: Vec<String> = clients.iter().map(|id| id.0.to_string()).collect();
    services
        .modules()
        .set_config(
            services.store(),
            ModuleId::Limits,
            ModuleConfig::from_value(&serde_json::json!({ "skip": list.join(", ") })),
            None,
        )
        .await
        .unwrap();
}

async fn told(services: &Services, client_id: ClientId) -> Vec<(String, String)> {
    notices(services, client_id)
        .await
        .into_iter()
        .filter(|(template, _)| template.starts_with("traffic_"))
        .map(|(template, params)| (template, params["until"].as_str().unwrap().to_string()))
        .collect()
}

async fn over(ctx: &ModuleContext, kit: &Kit, sub: &Subscription, now: DateTime<Utc>, gb: u64) {
    let user = user_of(sub);
    let used = kit
        .remna
        .user(user)
        .unwrap()
        .user_traffic
        .lifetime_used_traffic_bytes;
    set_lifetime(kit, user, u64::try_from(used).unwrap() + gb * GIB);
    limits::scan_at(ctx, now).await.unwrap();
}

fn status(kit: &Kit, sub: &Subscription) -> UserStatus {
    kit.remna.user(user_of(sub)).unwrap().status
}

async fn lifted(ctx: &ModuleContext, now: DateTime<Utc>) -> usize {
    let report = limits::lift_due(ctx, now, false).await.unwrap();
    assert_eq!(report.failed, 0);
    report.lifted
}

async fn ends(services: &Services, sub: SubscriptionId) -> Vec<Option<DateTime<Utc>>> {
    exceeds(services, sub)
        .await
        .iter()
        .map(|row| row.lift_due_at)
        .collect()
}

#[tokio::test]
async fn суточное_правило_держит_семьдесят_два_часа_и_называет_верное_время() {
    let Some(kit) = limits_kit().await else {
        return;
    };
    let services = &kit.services;
    let (client_id, sub) = trial_subscription(&kit, 7_101).await;
    add_rule(services, held(Period::Day, 10.0, Restriction::Disable, 72)).await;
    assert!(services.alerts().collect().await.unwrap().is_empty());
    let ctx = services.module_context();
    over(&ctx, &kit, &sub, at(10, 10, 0), 0).await;
    over(&ctx, &kit, &sub, at(10, 10, 10), 11).await;
    assert_eq!(status(&kit, &sub), UserStatus::Disabled);
    assert_eq!(ends(services, sub.id).await, [Some(at(13, 10, 10))]);
    assert_eq!(
        told(services, client_id).await,
        [(
            limits::TEMPLATE_RESTRICTED.to_string(),
            "13.11 в 10:10".to_string()
        )]
    );
    let alerts = services.alerts().collect().await.unwrap();
    let alert = alerts
        .iter()
        .find(|a| a.kind == AlertKind::Traffic)
        .unwrap();
    assert!(
        alert.html.contains("Доступ ограничен до 13.11 в 10:10"),
        "{}",
        alert.html
    );
    for early in [at(11, 0, 1), at(12, 0, 1), at(13, 10, 9)] {
        limits::scan_at(&ctx, early).await.unwrap();
        assert_eq!(lifted(&ctx, early).await, 0);
        assert_eq!(status(&kit, &sub), UserStatus::Disabled);
    }
    let mut conn = services.store().conn().await.unwrap();
    let page = PageRequest {
        after: None,
        limit: 10,
    };
    let shown = limits::store::list(&mut conn, ExceedFilter::Current, None, at(12, 9, 0), page)
        .await
        .unwrap();
    assert_eq!(shown.items.len(), 1);
    assert_eq!(shown.items[0].held_until, Some(at(13, 10, 10)));
    let counts = limits::store::counts(&mut conn, at(12, 9, 0))
        .await
        .unwrap();
    assert_eq!((counts.current, counts.restricted), (1, 1));
    drop(conn);
    assert_eq!(lifted(&ctx, at(13, 10, 11)).await, 1);
    assert_eq!(status(&kit, &sub), UserStatus::Active);
    assert_eq!(
        told(services, client_id).await.last().unwrap().0,
        limits::TEMPLATE_LIFTED
    );
    over(&ctx, &kit, &sub, at(13, 12, 0), 9).await;
    assert_eq!(status(&kit, &sub), UserStatus::Active);
    over(&ctx, &kit, &sub, at(13, 13, 0), 2).await;
    assert_eq!(status(&kit, &sub), UserStatus::Disabled);
    assert_eq!(
        ends(services, sub.id).await,
        [Some(at(13, 10, 10)), Some(at(16, 13, 0))]
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn недельное_правило_после_снятия_молчит_до_конца_недели_и_срабатывает_в_новой() {
    let Some(kit) = limits_kit().await else {
        return;
    };
    let services = &kit.services;
    let (client_id, sub) = trial_subscription(&kit, 7_102).await;
    add_rule(services, held(Period::Week, 30.0, Restriction::Disable, 72)).await;
    let ctx = services.module_context();
    over(&ctx, &kit, &sub, at(9, 9, 0), 0).await;
    over(&ctx, &kit, &sub, at(10, 10, 10), 31).await;
    assert_eq!(lifted(&ctx, at(13, 10, 9)).await, 0);
    assert_eq!(lifted(&ctx, at(13, 10, 10)).await, 1);
    assert_eq!(status(&kit, &sub), UserStatus::Active);
    let before = told(services, client_id).await.len();
    for day in [13, 14, 15] {
        over(&ctx, &kit, &sub, at(day, 20, 0), 100).await;
        assert_eq!(status(&kit, &sub), UserStatus::Active);
    }
    assert_eq!(told(services, client_id).await.len(), before);
    over(&ctx, &kit, &sub, at(16, 0, 10), 1).await;
    over(&ctx, &kit, &sub, at(22, 20, 0), 40).await;
    assert_eq!(status(&kit, &sub), UserStatus::Disabled);
    assert_eq!(
        ends(services, sub.id).await,
        [Some(at(13, 10, 10)), Some(at(25, 20, 0))]
    );
    for after_window in [at(23, 0, 1), at(25, 19, 59)] {
        limits::scan_at(&ctx, after_window).await.unwrap();
        assert_eq!(lifted(&ctx, after_window).await, 0);
        assert_eq!(status(&kit, &sub), UserStatus::Disabled);
    }
    assert_eq!(lifted(&ctx, at(25, 20, 0)).await, 1);
    assert_eq!(status(&kit, &sub), UserStatus::Active);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn перезапуск_и_правка_правила_не_сбивают_срок_действующей_меры() {
    let Some(kit) = limits_kit().await else {
        return;
    };
    let services = &kit.services;
    let (_, sub) = trial_subscription(&kit, 7_103).await;
    let input = held(Period::Day, 5.0, Restriction::Disable, 72);
    let ctx = services.module_context();
    let saved = limits::save(&ctx, None, &input, None).await.unwrap();
    over(&ctx, &kit, &sub, at(10, 9, 0), 0).await;
    over(&ctx, &kit, &sub, at(10, 9, 10), 6).await;
    let shorter = RuleInput {
        hold_hours: Some(1),
        ..input
    };
    limits::save(&ctx, Some(saved.id), &shorter, None)
        .await
        .unwrap();

    let again = Services::new(ServiceDeps {
        store: kit.db.store.clone(),
        payments: Arc::new(sn_payments::ProviderRegistry::new(Vec::new())),
        modules: Arc::new(ModuleRegistry::new(vec![Arc::new(LimitsModule)]).unwrap()),
        secrets: None,
        clock: Arc::new(SystemClock),
        env: EnvFallbacks::default(),
    });
    again.reload().await.unwrap();
    again.set_remna(Some(kit.remna.clone()));
    let fresh = again.module_context();
    let calls = kit.remna.calls_of("disable_user").len();
    for early in [at(10, 10, 20), at(11, 0, 1), at(13, 9, 9)] {
        limits::scan_at(&fresh, early).await.unwrap();
        assert_eq!(lifted(&fresh, early).await, 0);
    }
    assert_eq!(kit.remna.calls_of("disable_user").len(), calls);
    assert_eq!(status(&kit, &sub), UserStatus::Disabled);
    assert_eq!(lifted(&fresh, at(13, 9, 10)).await, 1);
    assert_eq!(status(&kit, &sub), UserStatus::Active);
    assert_eq!(lifted(&fresh, at(13, 9, 20)).await, 0);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn правило_для_выбранных_не_трогает_остальных_и_пустеет_вместе_с_клиентом() {
    let Some(kit) = limits_kit().await else {
        return;
    };
    let services = &kit.services;
    let (chosen, first) = trial_subscription(&kit, 7_104).await;
    let (other, second) = trial_subscription(&kit, 7_105).await;
    let ctx = services.module_context();
    let input = personal(held(Period::Day, 5.0, Restriction::Disable, 72), &[chosen]);
    let saved = limits::save(&ctx, None, &input, None).await.unwrap();
    assert_eq!(saved.client_ids, [chosen]);
    let missing = personal(input.clone(), &[chosen, ClientId(i64::MAX)]);
    let err = limits::save(&ctx, Some(saved.id), &missing, None)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("клиента больше нет"), "{err}");
    let kept = {
        let mut conn = services.store().conn().await.unwrap();
        limits::store::rule(&mut conn, saved.id)
            .await
            .unwrap()
            .unwrap()
    };
    assert_eq!(kept.client_ids, [chosen]);
    for (now, gb) in [(at(10, 9, 0), 0), (at(10, 9, 10), 6)] {
        over(&ctx, &kit, &second, now, gb).await;
        over(&ctx, &kit, &first, now, gb).await;
    }
    assert_eq!(status(&kit, &first), UserStatus::Disabled);
    assert_eq!(status(&kit, &second), UserStatus::Active);
    assert!(told(services, other).await.is_empty());
    assert_eq!(lifted(&ctx, at(13, 9, 10)).await, 1);
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query("DELETE FROM traffic_limit_rule_clients WHERE client_id = $1")
        .bind(chosen.0)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    over(&ctx, &kit, &first, at(14, 9, 0), 50).await;
    over(&ctx, &kit, &second, at(14, 9, 10), 50).await;
    assert_eq!(status(&kit, &first), UserStatus::Active);
    assert_eq!(status(&kit, &second), UserStatus::Active);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn клиент_в_двух_правилах_узнаёт_один_общий_срок() {
    let Some(kit) = limits_kit().await else {
        return;
    };
    let services = &kit.services;
    let (client_id, sub) = trial_subscription(&kit, 7_106).await;
    add_rule(services, rule(Period::Day, 5.0, Restriction::Disable)).await;
    add_rule(
        services,
        personal(
            held(Period::Day, 4.0, Restriction::Disable, 72),
            &[client_id],
        ),
    )
    .await;
    let ctx = services.module_context();
    assert!(services.alerts().collect().await.unwrap().is_empty());
    over(&ctx, &kit, &sub, at(10, 9, 0), 0).await;
    over(&ctx, &kit, &sub, at(10, 9, 10), 6).await;
    assert_eq!(kit.remna.calls_of("disable_user").len(), 1);
    let sent = told(services, client_id).await;
    assert_eq!(sent.len(), 2);
    assert!(
        sent.iter().all(|(_, until)| until == "13.11 в 09:10"),
        "{sent:?}"
    );
    let alerts = services.alerts().collect().await.unwrap();
    for alert in alerts.iter().filter(|a| a.kind == AlertKind::Traffic) {
        assert!(
            alert.html.contains("ограничен до 13.11 в 09:10"),
            "{}",
            alert.html
        );
    }
    assert_eq!(lifted(&ctx, at(11, 0, 1)).await, 1);
    assert_eq!(status(&kit, &sub), UserStatus::Disabled);
    assert_eq!(told(services, client_id).await.len(), 2, "доступа ещё нет");
    assert_eq!(lifted(&ctx, at(13, 9, 10)).await, 1);
    assert_eq!(status(&kit, &sub), UserStatus::Active);
    let sent = told(services, client_id).await;
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[2].0, limits::TEMPLATE_LIFTED);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn не_трогать_сильнее_правил_но_действующую_меру_молча_не_снимает() {
    let Some(kit) = limits_kit().await else {
        return;
    };
    let services = &kit.services;
    let (quiet, quiet_sub) = trial_subscription(&kit, 7_107).await;
    let (held_client, held_sub) = trial_subscription(&kit, 7_108).await;
    skip(services, &[quiet]).await;
    add_rule(services, rule(Period::Day, 5.0, Restriction::Disable)).await;
    add_rule(
        services,
        personal(held(Period::Week, 5.0, Restriction::Squad, 72), &[quiet]),
    )
    .await;
    let ctx = services.module_context();
    for (now, gb) in [(at(10, 9, 0), 0), (at(10, 9, 10), 6)] {
        over(&ctx, &kit, &quiet_sub, now, gb).await;
        over(&ctx, &kit, &held_sub, now, gb).await;
    }
    assert!(exceeds(services, quiet_sub.id).await.is_empty());
    assert!(told(services, quiet).await.is_empty());
    assert_eq!(status(&kit, &quiet_sub), UserStatus::Active);
    assert_eq!(status(&kit, &held_sub), UserStatus::Disabled);

    skip(services, &[quiet, held_client]).await;
    limits::scan_at(&ctx, at(10, 9, 20)).await.unwrap();
    assert_eq!(lifted(&ctx, at(10, 9, 20)).await, 0);
    assert_eq!(status(&kit, &held_sub), UserStatus::Disabled);
    let row = exceeds(services, held_sub.id).await.remove(0);
    let holds = {
        let mut conn = services.store().conn().await.unwrap();
        limits::store::holds_of(&mut conn, &[quiet, held_client])
            .await
            .unwrap()
    };
    assert_eq!(holds.len(), 1);
    let hold = &holds[&held_client][0];
    assert_eq!(
        (hold.kind, hold.id, hold.until),
        ("rule", row.id, at(11, 0, 0))
    );
    let admin = super::owner(services).await;
    limits::lift_by_admin(&ctx, row.id, admin).await.unwrap();
    assert_eq!(status(&kit, &held_sub), UserStatus::Active);
    over(&ctx, &kit, &held_sub, at(10, 9, 30), 50).await;
    assert_eq!(status(&kit, &held_sub), UserStatus::Active);

    skip(services, &[]).await;
    over(&ctx, &kit, &quiet_sub, at(10, 9, 40), 1).await;
    assert_eq!(
        exceeds(services, quiet_sub.id).await[0].used_bytes,
        i64::try_from(7 * GIB).unwrap(),
        "расход считался и пока клиент был в списке"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn не_трогать_останавливает_и_отложенную_попытку_ограничить() {
    let Some(kit) = limits_kit().await else {
        return;
    };
    let services = &kit.services;
    let (client_id, sub) = trial_subscription(&kit, 7_109).await;
    add_rule(services, rule(Period::Day, 5.0, Restriction::Disable)).await;
    let ctx = services.module_context();
    over(&ctx, &kit, &sub, at(10, 9, 0), 0).await;
    kit.remna
        .fail_on("disable_user", sn_remnawave::fake::Fault::ServerError);
    over(&ctx, &kit, &sub, at(10, 9, 10), 6).await;
    assert_eq!(exceeds(services, sub.id).await.len(), 1);
    skip(services, &[client_id]).await;
    limits::scan_at(&ctx, at(10, 9, 20)).await.unwrap();
    assert_eq!(status(&kit, &sub), UserStatus::Active);
    kit.db.cleanup().await;
}

fn squads(kit: &Kit, sub: &Subscription) -> Vec<u128> {
    let mut found: Vec<u128> = kit
        .remna
        .user(user_of(sub))
        .unwrap()
        .active_internal_squads
        .iter()
        .map(|s| s.uuid.as_u128())
        .collect();
    found.sort_unstable();
    found
}

async fn renew(kit: &Kit, client_id: ClientId, tariff: &Tariff, sub: &Subscription) {
    credit(&kit.services, client_id, 10_000).await;
    let order = buy_with_balance(&kit.services, client_id, cart(tariff, 30, Some(sub))).await;
    kit.services.fulfillment().run(order.id).await.unwrap();
}

#[tokio::test]
async fn продление_во_время_перевода_возвращает_все_сквады_и_закрывает_меру() {
    let Some(kit) = limits_kit().await else {
        return;
    };
    let services = &kit.services;
    let tariff = standard(services).await;
    let client_id = client(services, 7_110).await;
    let sub = provision(&kit, client_id, &tariff, 30).await;
    let own = squads(&kit, &sub);
    set_user(&kit, &sub, |user| {
        user.active_internal_squads.push(SquadRef {
            uuid: Uuid::from_u128(9),
            name: "Сквад 9".into(),
        });
    })
    .await;
    let full = squads(&kit, &sub);
    assert_eq!(full.len(), own.len() + 1);
    add_rule(services, held(Period::Day, 5.0, Restriction::Squad, 72)).await;
    add_rule(services, held(Period::Week, 20.0, Restriction::Squad, 48)).await;
    let ctx = services.module_context();
    over(&ctx, &kit, &sub, at(9, 9, 0), 0).await;
    over(&ctx, &kit, &sub, at(9, 9, 10), 6).await;
    assert_eq!(squads(&kit, &sub), [3]);

    renew(&kit, client_id, &tariff, &sub).await;
    assert_eq!(squads(&kit, &sub), full);
    let rows = exceeds(services, sub.id).await;
    assert_eq!(rows[0].lift_reason.as_deref(), Some("changed"));
    assert_eq!(lifted(&ctx, at(12, 9, 10)).await, 0);
    assert_eq!(squads(&kit, &sub), full);

    over(&ctx, &kit, &sub, at(12, 9, 15), 0).await;
    over(&ctx, &kit, &sub, at(12, 9, 20), 15).await;
    assert_eq!(squads(&kit, &sub), [3]);
    let until = told(services, client_id).await;
    assert_eq!(until.last().unwrap().1, "15.11 в 09:20");
    assert_eq!(lifted(&ctx, at(14, 9, 20)).await, 1);
    assert_eq!(squads(&kit, &sub), [3]);
    assert_eq!(lifted(&ctx, at(15, 9, 20)).await, 1);
    assert_eq!(squads(&kit, &sub), full);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn продление_выключенной_подписки_включает_её_и_закрывает_меру() {
    let Some(kit) = limits_kit().await else {
        return;
    };
    let services = &kit.services;
    let tariff = standard(services).await;
    let client_id = client(services, 7_111).await;
    let sub = provision(&kit, client_id, &tariff, 30).await;
    add_rule(services, held(Period::Day, 5.0, Restriction::Disable, 72)).await;
    let ctx = services.module_context();
    over(&ctx, &kit, &sub, at(10, 9, 0), 0).await;
    over(&ctx, &kit, &sub, at(10, 9, 10), 6).await;
    assert_eq!(status(&kit, &sub), UserStatus::Disabled);
    credit(services, client_id, 10_000).await;
    let refused = services
        .checkout()
        .start(
            client_id,
            &crate::checkout::CheckoutRequest {
                cart: cart(&tariff, 30, Some(&sub)),
                provider: sn_domain::payment::providers::BALANCE.into(),
                method: None,
                channel: crate::checkout::Channel::Cabinet,
                return_url: None,
            },
        )
        .await;
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(lifted(&ctx, at(13, 9, 10)).await, 1);
    assert_eq!(status(&kit, &sub), UserStatus::Active);
    renew(&kit, client_id, &tariff, &sub).await;
    assert_eq!(status(&kit, &sub), UserStatus::Active);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn перевод_в_сквад_продлевается_новым_превышением_и_не_теряет_сквады() {
    let Some(kit) = limits_kit().await else {
        return;
    };
    let services = &kit.services;
    let (_, sub) = trial_subscription(&kit, 7_112).await;
    let full = squads(&kit, &sub);
    add_rule(services, held(Period::Day, 5.0, Restriction::Squad, 72)).await;
    let ctx = services.module_context();
    over(&ctx, &kit, &sub, at(10, 9, 0), 0).await;
    over(&ctx, &kit, &sub, at(10, 9, 10), 6).await;
    let updates = kit.remna.calls_of("update_user").len();
    over(&ctx, &kit, &sub, at(11, 9, 0), 0).await;
    over(&ctx, &kit, &sub, at(11, 9, 10), 6).await;
    assert_eq!(
        kit.remna.calls_of("update_user").len(),
        updates,
        "клиент уже в этом скваде"
    );
    assert_eq!(
        ends(services, sub.id).await,
        [Some(at(13, 9, 10)), Some(at(14, 9, 10))]
    );
    assert_eq!(lifted(&ctx, at(13, 9, 10)).await, 1);
    assert_eq!(squads(&kit, &sub), [3]);
    assert_eq!(lifted(&ctx, at(14, 9, 10)).await, 1);
    assert_eq!(squads(&kit, &sub), full);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_новых_настроек_запросов_к_remnawave_столько_же() {
    let Some(kit) = limits_kit().await else {
        return;
    };
    let services = &kit.services;
    let (_, sub) = trial_subscription(&kit, 7_113).await;
    let ctx = services.module_context();
    let user = user_of(&sub);
    set_lifetime(&kit, user, GIB);
    let before = kit.remna.calls().len();
    limits::scan_at(&ctx, at(10, 9, 0)).await.unwrap();
    assert_eq!(kit.remna.calls().len(), before, "правил нет — запросов нет");
    add_rule(services, rule(Period::Day, 5.0, Restriction::Disable)).await;
    limits::scan_at(&ctx, at(10, 9, 10)).await.unwrap();
    let plain = kit.remna.calls().len() - before;
    skip(services, &[ClientId(i64::MAX)]).await;
    let before = kit.remna.calls().len();
    limits::scan_at(&ctx, at(10, 9, 20)).await.unwrap();
    assert_eq!(kit.remna.calls().len() - before, plain);
    over(&ctx, &kit, &sub, at(10, 9, 30), 6).await;
    assert_eq!(ends(services, sub.id).await, [Some(at(11, 0, 0))]);
    kit.db.cleanup().await;
}
