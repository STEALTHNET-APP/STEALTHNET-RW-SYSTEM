use super::*;
use crate::subscriptions::tests::{Env, env};
use sn_remnawave::fake::sample_user;
use sn_remnawave::{ExternalSquad, ExternalSquadInfo};
use std::sync::Arc;

const ADMIN: AdminId = AdminId(1);

fn squad(n: u128, name: &str) -> ExternalSquad {
    ExternalSquad {
        uuid: Uuid::from_u128(0xe000_0000_0000_4000_8000_0000_0000_0000 + n),
        name: name.into(),
        view_position: i64::try_from(n).unwrap(),
        info: ExternalSquadInfo::default(),
        subscription_settings: None,
        hwid_settings: None,
        custom_remarks: None,
        subpage_config_uuid: None,
    }
}

fn input(squad: Option<&ExternalSquad>, domain: Option<&str>) -> SharedInput {
    SharedInput {
        external_squad: squad.map(|s| SquadId(s.uuid)),
        link_domain: domain.map(str::to_string),
    }
}

fn ops(env: &Env) -> RemnaShared<'_> {
    RemnaShared::new(&env.services).with_pace(Pace::quick())
}

async fn save(env: &Env, input: &SharedInput) -> ServiceResult<SharedView> {
    let saved = ops(env).update(input, ADMIN).await;
    let api: Arc<dyn RemnawaveApi> = env.fake.clone();
    env.services.set_remna(Some(api));
    saved?;
    ops(env).view().await
}

async fn audit(env: &Env, action: &str) -> Vec<serde_json::Value> {
    let mut conn = env.db.store.conn().await.unwrap();
    sqlx::query_scalar("SELECT details FROM audit_log WHERE action = $1 ORDER BY id")
        .bind(action)
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

fn in_squad(user: RemnaUser, squad: &ExternalSquad) -> RemnaUser {
    RemnaUser {
        external_squad_uuid: Some(squad.uuid),
        ..user
    }
}

#[tokio::test]
async fn сквад_и_домен_панели_сохраняются_и_пишутся_в_журнал() {
    let Some(env) = env().await else {
        return;
    };
    let a = squad(1, "Панель А");
    let b = squad(2, "Панель Б");
    env.fake.set_external_squads(vec![b.clone(), a.clone()]);

    let view = save(&env, &input(Some(&a), Some(" HTTPS://Sub2.Example.com/ ")))
        .await
        .unwrap();
    assert_eq!(view.external_squad, Some(SquadId(a.uuid)));
    assert_eq!(view.link_domain.as_deref(), Some("sub2.example.com"));
    let names: Vec<String> = view.squads.unwrap().into_iter().map(|s| s.name).collect();
    assert_eq!(names, vec!["Панель А", "Панель Б"]);
    let shared = env.services.settings().shared_remna.clone();
    assert_eq!(shared.external_squad, Some(SquadId(a.uuid)));
    assert_eq!(shared.link_domain.as_deref(), Some("sub2.example.com"));
    let records = audit(&env, AUDIT_SETTINGS).await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["squad_name"], "Панель А");
    assert_eq!(
        records[0]["from"]["external_squad"],
        serde_json::Value::Null
    );
    assert_eq!(records[0]["to"]["link_domain"], "sub2.example.com");

    save(&env, &input(Some(&a), Some("sub2.example.com")))
        .await
        .unwrap();
    assert_eq!(audit(&env, AUDIT_SETTINGS).await.len(), 1);

    let bad = save(&env, &input(Some(&a), Some("http://sub2.example.com")))
        .await
        .unwrap_err();
    assert_eq!(bad.code(), LINK_INVALID);
    let gone = save(&env, &input(Some(&squad(9, "Удалённый")), None))
        .await
        .unwrap_err();
    assert_eq!(gone.code(), SQUAD_GONE);
    assert_eq!(
        env.services.settings().shared_remna.external_squad,
        Some(SquadId(a.uuid))
    );

    save(&env, &input(None, None)).await.unwrap();
    let off = env.services.settings().shared_remna.clone();
    assert!(!off.shared());
    assert_eq!(off.link_domain, None);
    assert_eq!(off.former, vec![SquadId(a.uuid)]);
    env.finish().await;
}

#[tokio::test]
async fn перевод_трогает_только_подписки_этой_панели() {
    let Some(env) = env().await else {
        return;
    };
    let a = squad(1, "Панель А");
    let b = squad(2, "Панель Б");
    env.fake.set_external_squads(vec![a.clone(), b.clone()]);
    let client = env.client().await;
    for id in 1..=3 {
        env.linked(client.id, sample_user(id, &format!("ours_{id}")))
            .await;
    }
    env.linked(client.id, in_squad(sample_user(4, "ours_4"), &a))
        .await;
    env.linked(client.id, in_squad(sample_user(5, "twin_5"), &b))
        .await;
    env.linked(client.id, sample_user(6, "ours_6")).await;
    env.fake.insert_user(RemnaUser {
        short_uuid: "other6".into(),
        ..sample_user(6, "someone_else")
    });
    env.linked(client.id, sample_user(7, "ours_7")).await;
    env.fake.delete_user(RemnaUserId(7)).await.unwrap();
    env.fake
        .insert_user(in_squad(sample_user(8, "panel_b_user"), &b));
    env.fake.insert_user(sample_user(9, "manual_user"));

    let off = ops(&env).move_now(ADMIN).await.unwrap_err();
    assert_eq!(off.code(), MOVE_OFF);

    save(&env, &input(Some(&a), None)).await.unwrap();
    let report = ops(&env).move_now(ADMIN).await.unwrap();
    assert_eq!(report.stage, MoveStage::Done);
    assert_eq!(
        (
            report.moved,
            report.already,
            report.foreign,
            report.changed,
            report.missing,
            report.failed
        ),
        (3, 1, 1, 1, 1, 0)
    );
    assert_eq!(report.scanned, 8);
    for id in 1..=4 {
        assert_eq!(
            env.fake.user(RemnaUserId(id)).unwrap().external_squad_uuid,
            Some(a.uuid),
            "{id}"
        );
    }
    for (id, expected) in [(5, Some(b.uuid)), (6, None), (8, Some(b.uuid)), (9, None)] {
        assert_eq!(
            env.fake.user(RemnaUserId(id)).unwrap().external_squad_uuid,
            expected,
            "{id}"
        );
    }
    let touched: Vec<i64> = env
        .fake
        .calls_of("bulk_update_users")
        .iter()
        .flat_map(|call| {
            call["userIds"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap())
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(touched, vec![1, 2, 3]);
    assert_eq!(audit(&env, AUDIT_MOVE_STARTED).await.len(), 1);
    let finished = audit(&env, AUDIT_MOVE_FINISHED).await;
    assert_eq!(finished[0]["moved"], 3);
    assert_eq!(finished[0]["foreign"], 1);

    let again = ops(&env).move_now(ADMIN).await.unwrap();
    assert_eq!((again.moved, again.already, again.foreign), (0, 4, 1));
    let status = ops(&env).move_status().await.unwrap().unwrap();
    assert_eq!(status.report.already, 4);
    assert!(!status.interrupted);
    env.finish().await;
}

#[tokio::test]
async fn после_смены_сквада_панели_подписки_уходят_из_прежнего() {
    let Some(env) = env().await else {
        return;
    };
    let a = squad(1, "Старый");
    let b = squad(2, "Чужой");
    let c = squad(3, "Новый");
    env.fake
        .set_external_squads(vec![a.clone(), b.clone(), c.clone()]);
    let client = env.client().await;
    env.linked(client.id, in_squad(sample_user(1, "ours_1"), &a))
        .await;
    env.linked(client.id, in_squad(sample_user(2, "ours_2"), &a))
        .await;
    env.linked(client.id, in_squad(sample_user(3, "twin_3"), &b))
        .await;

    save(&env, &input(Some(&a), None)).await.unwrap();
    save(&env, &input(Some(&c), None)).await.unwrap();
    assert_eq!(
        env.services.settings().shared_remna.former,
        vec![SquadId(a.uuid)]
    );
    let report = ops(&env).move_now(ADMIN).await.unwrap();
    assert_eq!((report.moved, report.foreign), (2, 1));
    assert_eq!(
        env.fake.user(RemnaUserId(1)).unwrap().external_squad_uuid,
        Some(c.uuid)
    );
    assert_eq!(
        env.fake.user(RemnaUserId(3)).unwrap().external_squad_uuid,
        Some(b.uuid)
    );
    env.finish().await;
}

#[tokio::test]
async fn второй_перевод_ждёт_первого_а_прерванный_можно_повторить() {
    let Some(env) = env().await else {
        return;
    };
    let a = squad(1, "Панель А");
    env.fake.set_external_squads(vec![a.clone()]);
    let client = env.client().await;
    env.linked(client.id, sample_user(1, "ours_1")).await;
    save(&env, &input(Some(&a), None)).await.unwrap();

    let now = env.services.now();
    let mut running = MoveReport {
        stage: MoveStage::Running,
        squad: SquadId(a.uuid),
        started_at: now,
        updated_at: now,
        finished_at: None,
        admin: Some(ADMIN),
        scanned: 0,
        ours: 0,
        moved: 0,
        already: 0,
        foreign: 0,
        changed: 0,
        missing: 0,
        failed: 0,
        examples: Vec::new(),
        error: None,
    };
    {
        let mut conn = env.db.store.conn().await.unwrap();
        store(&mut conn, &running).await.unwrap();
    }
    let busy = ops(&env).move_now(ADMIN).await.unwrap_err();
    assert_eq!(busy.code(), MOVE_RUNNING);

    running.updated_at = now - Duration::minutes(10);
    {
        let mut conn = env.db.store.conn().await.unwrap();
        store(&mut conn, &running).await.unwrap();
    }
    assert!(ops(&env).move_status().await.unwrap().unwrap().interrupted);
    let report = ops(&env).move_now(ADMIN).await.unwrap();
    assert_eq!(report.moved, 1);

    env.fake.set_external_squads(Vec::new());
    let gone = ops(&env).move_now(ADMIN).await.unwrap_err();
    assert_eq!(gone.code(), SQUAD_GONE);
    env.finish().await;
}

#[tokio::test]
async fn сбой_remnawave_останавливает_перевод_с_понятным_итогом() {
    let Some(env) = env().await else {
        return;
    };
    let a = squad(1, "Панель А");
    env.fake.set_external_squads(vec![a.clone()]);
    let client = env.client().await;
    env.linked(client.id, sample_user(1, "ours_1")).await;
    save(&env, &input(Some(&a), None)).await.unwrap();
    for _ in 0..3 {
        env.fake
            .fail_on("bulk_update_users", sn_remnawave::fake::Fault::Unavailable);
    }
    let report = ops(&env).move_now(ADMIN).await.unwrap();
    assert_eq!(report.stage, MoveStage::Failed);
    assert_eq!(report.failed, 1);
    assert!(
        report
            .error
            .as_deref()
            .unwrap()
            .contains("нажмите кнопку ещё раз")
    );
    assert_eq!(
        env.fake.user(RemnaUserId(1)).unwrap().external_squad_uuid,
        None
    );
    env.finish().await;
}

#[tokio::test]
async fn клиент_видит_ссылку_с_доменом_своей_панели() {
    let Some(env) = env().await else {
        return;
    };
    let a = squad(1, "Панель А");
    env.fake.set_external_squads(vec![a.clone()]);
    let client = env.client().await;
    let user = RemnaUser {
        subscription_url: "https://sub.example.com/sub/short1".into(),
        ..sample_user(1, "ours_1")
    };
    let sub = env.linked(client.id, user).await;
    let actor = Actor::Admin(ADMIN);
    let before = env
        .services
        .subscriptions()
        .view(sub.id, actor, true)
        .await
        .unwrap();
    assert_eq!(
        before.subscription_url.as_deref(),
        Some("https://sub.example.com/sub/short1")
    );
    save(&env, &input(Some(&a), Some("sub2.example.com/sub")))
        .await
        .unwrap();
    let after = env
        .services
        .subscriptions()
        .view(sub.id, actor, true)
        .await
        .unwrap();
    assert_eq!(
        after.subscription_url.as_deref(),
        Some("https://sub2.example.com/sub/short1")
    );
    env.finish().await;
}

#[tokio::test]
async fn настройки_подписки_правят_сквад_панели_и_не_стирают_его_поля() {
    let Some(env) = env().await else { return };
    let global = sn_remnawave::SubscriptionSettings {
        uuid: Uuid::from_u128(0x5e77),
        is_show_custom_remarks: false,
        custom_remarks: sn_remnawave::CustomRemarks {
            expired_users: vec!["Общая Remnawave".into()],
            ..Default::default()
        },
        hwid_settings: Some(sn_remnawave::HwidSettings {
            enabled: true,
            fallback_device_limit: 3,
            max_devices_announce: None,
        }),
        randomize_hosts: false,
        serve_json_at_base_subscription: false,
    };
    env.fake.set_subscription_settings(global.clone());
    let mut kept = serde_json::Map::new();
    kept.insert("laterOption".into(), json!("как было"));
    let mut panel = squad(1, "Панель А");
    panel.subscription_settings = Some(sn_remnawave::SquadSubscriptionSettings {
        randomize_hosts: Some(true),
        serve_json_at_base_subscription: Some(true),
        other: kept.clone(),
        ..Default::default()
    });
    let other = squad(2, "Панель Б");
    env.fake
        .set_external_squads(vec![panel.clone(), other.clone()]);
    save(&env, &input(Some(&panel), None)).await.unwrap();
    let settings = env.services.settings_ops();

    let view = settings.subscription_settings().await.unwrap();
    let scope = view.squad.clone().unwrap();
    assert_eq!(scope.name, "Панель А");
    assert!(!scope.own_hwid && !scope.own_remarks && !scope.own_show_remarks);
    assert_eq!(view.settings.custom_remarks, global.custom_remarks);

    let remarks = sn_remnawave::CustomRemarks {
        expired_users: vec!["Подписка панели А закончилась".into()],
        limited_users: vec!["Трафик закончился".into()],
        disabled_users: vec!["Подписка отключена".into()],
        empty_hosts: vec!["Нет серверов".into()],
        hwid_max_devices_exceeded: vec!["Много устройств".into()],
        hwid_not_supported: vec!["Обновите приложение".into()],
    };
    let hwid = sn_remnawave::HwidSettings {
        enabled: true,
        fallback_device_limit: 5,
        max_devices_announce: None,
    };
    let view = settings
        .update_subscription_settings(
            &crate::settings::SubscriptionSettingsUpdate {
                hwid: Some(hwid.clone()),
                show_custom_remarks: Some(true),
                custom_remarks: Some(remarks.clone()),
            },
            ADMIN,
        )
        .await
        .unwrap();
    let scope = view.squad.clone().unwrap();
    assert!(scope.own_hwid && scope.own_remarks && scope.own_show_remarks);
    assert_eq!(view.settings.custom_remarks, remarks);
    assert_eq!(view.settings.hwid_settings, Some(hwid.clone()));
    assert!(view.settings.is_show_custom_remarks);

    let stored = env.fake.external_squad(panel.uuid).await.unwrap();
    assert_eq!(
        stored.subscription_settings,
        Some(sn_remnawave::SquadSubscriptionSettings {
            is_show_custom_remarks: Some(true),
            randomize_hosts: Some(true),
            serve_json_at_base_subscription: Some(true),
            other: kept,
        })
    );
    assert_eq!(stored.hwid_settings, Some(hwid));
    assert_eq!(stored.custom_remarks, Some(remarks));
    let untouched = env.fake.external_squad(other.uuid).await.unwrap();
    assert_eq!(
        (
            untouched.subscription_settings,
            untouched.hwid_settings,
            untouched.custom_remarks
        ),
        (None, None, None)
    );
    assert_eq!(env.fake.subscription_settings().await.unwrap(), global);
    assert!(
        !env.fake
            .calls()
            .iter()
            .any(|c| c == "update_subscription_settings")
    );
    let journal = audit(&env, "settings.remnawave_subscription").await;
    assert_eq!(journal.last().unwrap()["squad"], json!(panel.uuid));
    env.finish().await;
}
