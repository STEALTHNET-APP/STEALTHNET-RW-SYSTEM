use super::*;
use sn_domain::ids::SquadId;
use sn_domain::order::{Order, OrderKind};
use sn_domain::settings::{TrialSettings, TrialVariant, keys};
use sn_domain::traffic::TrafficReset;
use sn_remnawave::fake::FakeRemnawave;
use sn_remnawave::{InternalSquad, SquadInfo};

fn remnawave() -> Arc<FakeRemnawave> {
    let remna = Arc::new(FakeRemnawave::new());
    remna.set_squads(
        [1u128, 2]
            .into_iter()
            .map(|n| InternalSquad {
                uuid: uuid::Uuid::from_u128(n),
                name: format!("Сквад {n}"),
                view_position: 0,
                info: SquadInfo::default(),
                inbounds: Vec::new(),
            })
            .collect(),
    );
    remna
}

fn variant(id: u32, name: &str, days: u32, devices: u32, squad: u128) -> TrialVariant {
    TrialVariant {
        id,
        name: name.into(),
        enabled: true,
        days,
        squads: vec![SquadId(uuid::Uuid::from_u128(squad))],
        traffic: TrafficPolicy::UNLIMITED,
        devices,
    }
}

async fn set_trial(services: &Services, variants: Vec<TrialVariant>) {
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::TRIAL,
                &TrialSettings {
                    enabled: true,
                    variants,
                    ..TrialSettings::default()
                },
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    services.set_remna(Some(remnawave()));
}

async fn trial_orders(services: &Services, telegram_id: i64) -> Vec<Order> {
    let client = client_of(services, telegram_id).await.unwrap();
    let mut conn = services.store().conn().await.unwrap();
    conn.orders()
        .for_client(
            client.id,
            sn_domain::paging::PageRequest::new(Some(20), None),
        )
        .await
        .unwrap()
        .items
        .into_iter()
        .filter(|o| o.kind == OrderKind::Trial)
        .collect()
}

async fn two_variants(services: &Services) {
    let mut europe = variant(2, "Европа", 1, 2, 2);
    europe.traffic = TrafficPolicy {
        limit_bytes: Some(10 * 1024 * 1024 * 1024),
        reset: TrafficReset::NoReset,
    };
    set_trial(services, vec![variant(1, "Россия", 3, 1, 1), europe]).await;
}

#[tokio::test]
async fn в_боте_клиент_выбирает_вариант_пробного_периода() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    two_variants(&services).await;
    handle_update(&ctx, text_update(1, 771, "/start")).await;
    assert!(last_buttons(&server).await.contains(&"trial".to_string()));
    handle_update(&ctx, callback_update(2, 771, "trial")).await;
    let choice = last_text(&server).await;
    assert!(choice.contains("Выберите пробный период"), "{choice}");
    assert!(
        choice.contains("Россия — 3\u{a0}дня, устройств: 1, трафик без лимита"),
        "{choice}"
    );
    assert!(
        choice.contains("Европа — 1\u{a0}день, устройств: 2, трафик: 10"),
        "{choice}"
    );
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&"trial:1".to_string()), "{buttons:?}");
    assert!(buttons.contains(&"trial:2".to_string()), "{buttons:?}");
    let labels = last_labels(&server).await;
    assert!(
        labels.contains(&"Европа · 1\u{a0}день".to_string()),
        "{labels:?}"
    );
    assert!(trial_orders(&services, 771).await.is_empty());
    handle_update(&ctx, callback_update(3, 771, "trial:2")).await;
    let started = last_text(&server).await;
    assert!(started.contains("Пробный период оформляется"), "{started}");
    let orders = trial_orders(&services, 771).await;
    assert_eq!(orders.len(), 1);
    let snapshot = orders[0].snapshot.as_ref().unwrap();
    assert_eq!((snapshot.name.as_str(), snapshot.days), ("Европа", 1));
    handle_update(&ctx, callback_update(4, 771, "trial:1")).await;
    assert!(
        last_text(&server)
            .await
            .contains("Пробный период уже был использован")
    );
    assert_eq!(trial_orders(&services, 771).await.len(), 1);
    handle_update(&ctx, text_update(5, 772, "/start")).await;
    handle_update(&ctx, callback_update(6, 772, "trial:9")).await;
    let gone = last_text(&server).await;
    assert!(
        gone.contains("Этот вариант пробного периода сейчас недоступен"),
        "{gone}"
    );
    assert!(gone.contains("Выберите пробный период"), "{gone}");
    assert!(trial_orders(&services, 772).await.is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn один_вариант_в_боте_включается_сразу_без_выбора() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let mut off = variant(5, "Европа", 1, 1, 2);
    off.enabled = false;
    set_trial(&services, vec![variant(4, "", 3, 1, 1), off]).await;
    handle_update(&ctx, text_update(1, 781, "/start")).await;
    handle_update(&ctx, callback_update(2, 781, "trial")).await;
    let started = last_text(&server).await;
    assert!(started.contains("Пробный период оформляется"), "{started}");
    let orders = trial_orders(&services, 781).await;
    assert_eq!(orders.len(), 1);
    assert_eq!(orders[0].snapshot.as_ref().unwrap().name, "Пробный период");
    db.cleanup().await;
}

#[tokio::test]
async fn кнопка_я_не_робот_помнит_выбранный_вариант() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    two_variants(&services).await;
    antibot_mode(&services, "confirm").await;
    handle_update(&ctx, text_update(1, 791, "/start")).await;
    let client = client_of(&services, 791).await.unwrap();
    {
        let mut conn = services.store().conn().await.unwrap();
        sn_modules::catalog::antibot::store::save_mark(
            &mut conn,
            client.id,
            &[sn_modules::catalog::antibot::signals::Signal::DisposableEmail],
            &serde_json::json!({}),
        )
        .await
        .unwrap();
    }
    handle_update(&ctx, callback_update(2, 791, "trial:2")).await;
    let asked = last_text(&server).await;
    assert!(asked.contains("подтвердите, что вы не робот"), "{asked}");
    let button = last_buttons(&server)
        .await
        .into_iter()
        .find(|b| b.starts_with("ab:"))
        .unwrap();
    assert!(button.ends_with(":2"), "{button}");
    assert!(button.len() <= 64, "{button}");
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query(
            "UPDATE antibot_checks SET created_at = now() - interval '5 seconds' WHERE client_id = $1",
        )
        .bind(client.id.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    handle_update(&ctx, callback_update(3, 791, &button)).await;
    let started = last_text(&server).await;
    assert!(started.contains("Пробный период оформляется"), "{started}");
    let orders = trial_orders(&services, 791).await;
    assert_eq!(orders.len(), 1);
    assert_eq!(orders[0].snapshot.as_ref().unwrap().name, "Европа");

    handle_update(&ctx, text_update(4, 792, "/start")).await;
    let other = client_of(&services, 792).await.unwrap();
    {
        let mut conn = services.store().conn().await.unwrap();
        sn_modules::catalog::antibot::store::save_mark(
            &mut conn,
            other.id,
            &[sn_modules::catalog::antibot::signals::Signal::DisposableEmail],
            &serde_json::json!({}),
        )
        .await
        .unwrap();
    }
    handle_update(&ctx, callback_update(5, 792, "trial:1")).await;
    let token = last_buttons(&server)
        .await
        .into_iter()
        .find_map(|b| {
            b.strip_prefix("ab:")
                .and_then(|rest| rest.split_once(':'))
                .map(|(token, _)| token.to_string())
        })
        .unwrap();
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query(
            "UPDATE antibot_checks SET created_at = now() - interval '5 seconds' WHERE client_id = $1",
        )
        .bind(other.id.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    handle_update(&ctx, callback_update(6, 792, &format!("ab:{token}"))).await;
    let choice = last_text(&server).await;
    assert!(choice.contains("Выберите пробный период"), "{choice}");
    assert!(trial_orders(&services, 792).await.is_empty());
    handle_update(&ctx, callback_update(7, 792, "trial:1")).await;
    let started = last_text(&server).await;
    assert!(started.contains("Пробный период оформляется"), "{started}");
    assert_eq!(
        trial_orders(&services, 792).await[0]
            .snapshot
            .as_ref()
            .unwrap()
            .name,
        "Россия"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn в_веб_режиме_после_пробного_периода_кнопка_подписки_открывает_мини_приложение() {
    use super::notify_web::{app, cb, menu_mode, miniapp_off, shown_to, targets};
    use sn_domain::bot_layout::MenuMode;
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let admin = menu_mode(&services, MenuMode::Classic).await;
    let started = async |chat: i64| {
        set_trial(&services, vec![variant(4, "", 3, 1, 1)]).await;
        handle_update(&ctx, text_update(chat * 10, chat, "/start")).await;
        handle_update(&ctx, callback_update(chat * 10 + 1, chat, "trial")).await;
        assert!(
            last_text(&server)
                .await
                .contains("Пробный период оформляется")
        );
        targets(&shown_to(&server, chat).await)
    };
    assert_eq!(started(791).await, [cb("subs"), cb("m")]);
    menu_mode(&services, MenuMode::Web).await;
    assert_eq!(started(792).await, [app(""), cb("m")]);
    miniapp_off(&services, admin).await;
    assert_eq!(started(793).await, [cb("subs"), cb("m")]);
    db.cleanup().await;
}

#[tokio::test]
async fn пока_пробный_период_не_выдан_бот_пишет_что_подписка_готовится() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    set_trial(&services, vec![variant(1, "", 3, 1, 1)]).await;
    handle_update(&ctx, text_update(1, 801, "/start")).await;
    handle_update(&ctx, callback_update(2, 801, "subs")).await;
    assert!(last_text(&server).await.contains("Подписки пока нет"));
    handle_update(&ctx, callback_update(3, 801, "trial")).await;
    handle_update(&ctx, callback_update(4, 801, "subs")).await;
    let waiting = last_text(&server).await;
    assert!(waiting.contains("Подписка готовится"), "{waiting}");
    assert_eq!(last_buttons(&server).await, ["subs", "m"]);
    assert!(last_labels(&server).await.contains(&"Обновить".to_string()));
    handle_update(&ctx, callback_update(5, 801, "m")).await;
    let menu = last_text(&server).await;
    assert!(menu.contains("Подписка готовится"), "{menu}");
    assert!(!menu.contains("Подписки пока нет"), "{menu}");
    let order = trial_orders(&services, 801).await.remove(0);
    services.fulfillment().run(order.id).await.unwrap();
    handle_update(&ctx, callback_update(6, 801, "subs")).await;
    let ready = last_text(&server).await;
    assert!(!ready.contains("готовится"), "{ready}");
    assert!(ready.contains("3\u{a0}дня"), "{ready}");
    db.cleanup().await;
}

#[tokio::test]
async fn застрявший_на_сутки_пробный_период_не_прячет_покупку() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    set_trial(&services, vec![variant(1, "", 3, 1, 1)]).await;
    handle_update(&ctx, text_update(1, 802, "/start")).await;
    handle_update(&ctx, callback_update(2, 802, "trial")).await;
    let order = trial_orders(&services, 802).await.remove(0);
    let age = async |age: &str, status: &str| {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query(
            "UPDATE orders SET created_at = now() - $2::interval, status = $3 WHERE id = $1",
        )
        .bind(order.id.0)
        .bind(age)
        .bind(status)
        .execute(conn.conn())
        .await
        .unwrap();
    };
    age("1 hour", "review").await;
    handle_update(&ctx, callback_update(3, 802, "subs")).await;
    assert!(last_text(&server).await.contains("Подписка готовится"));
    age("25 hours", "review").await;
    handle_update(&ctx, callback_update(4, 802, "subs")).await;
    assert!(last_text(&server).await.contains("Подписки пока нет"));
    assert!(last_buttons(&server).await.contains(&"buy".to_string()));
    db.cleanup().await;
}

async fn each_variant(services: &Services, on: bool) {
    each_beside(services, on, false).await;
}

async fn each_beside(services: &Services, on: bool, beside: bool) {
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::TRIAL,
                &TrialSettings {
                    enabled: true,
                    each_variant: on,
                    with_subscription: beside,
                    variants: vec![
                        variant(1, "Обычный", 3, 1, 1),
                        variant(2, "Мобильный", 2, 1, 2),
                    ],
                    ..TrialSettings::default()
                },
                None,
            )
            .await
            .unwrap();
        conn.settings()
            .set_as(
                keys::MULTI_SUBSCRIPTIONS,
                &serde_json::json!({ "enabled": beside }),
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
}

async fn finish_trial(services: &Services, telegram_id: i64) {
    let client = client_of(services, telegram_id).await.unwrap();
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query(
        "UPDATE subscriptions SET expire_at = now() - interval '1 hour', status = 'expired' WHERE client_id = $1",
    )
    .bind(client.id.0)
    .execute(conn.conn())
    .await
    .unwrap();
}

#[tokio::test]
async fn следующий_вариант_появляется_в_меню_когда_прошлый_закончился() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let remna = remnawave();
    each_variant(&services, true).await;
    services.set_remna(Some(remna.clone()));
    handle_update(&ctx, text_update(1, 811, "/start")).await;
    let labels = last_labels(&server).await;
    assert!(last_buttons(&server).await.contains(&"trial".to_string()));
    assert!(!labels.iter().any(|l| l.contains('«')), "{labels:?}");
    handle_update(&ctx, callback_update(2, 811, "trial:2")).await;
    assert!(
        last_text(&server)
            .await
            .contains("Пробный период оформляется")
    );
    let order = trial_orders(&services, 811).await.remove(0);
    services.fulfillment().run(order.id).await.unwrap();
    handle_update(&ctx, callback_update(3, 811, "m")).await;
    assert!(!last_buttons(&server).await.contains(&"trial".to_string()));
    handle_update(&ctx, callback_update(4, 811, "trial:1")).await;
    let refused = last_text(&server).await;
    assert!(refused.contains("когда закончится нынешний"), "{refused}");

    finish_trial(&services, 811).await;
    handle_update(&ctx, callback_update(5, 811, "m")).await;
    assert!(last_buttons(&server).await.contains(&"trial".to_string()));
    let labels = last_labels(&server).await;
    assert!(
        labels.contains(&"Попробовать «Обычный»".to_string()),
        "{labels:?}"
    );
    handle_update(&ctx, callback_update(6, 811, "trial:2")).await;
    let used = last_text(&server).await;
    assert!(used.contains("Этот вариант пробного периода уже"), "{used}");
    assert_eq!(
        last_buttons(&server)
            .await
            .iter()
            .filter(|b| b.starts_with("trial:"))
            .collect::<Vec<_>>(),
        ["trial:1"]
    );
    handle_update(&ctx, callback_update(7, 811, "trial")).await;
    assert!(
        last_text(&server)
            .await
            .contains("Пробный период оформляется")
    );
    let orders = trial_orders(&services, 811).await;
    assert_eq!(orders.len(), 2);
    assert!(
        orders
            .iter()
            .any(|o| o.snapshot.as_ref().unwrap().name == "Обычный")
    );
    db.cleanup().await;
}

#[tokio::test]
async fn с_выключенной_настройкой_кнопка_после_пробного_не_возвращается() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let remna = remnawave();
    each_variant(&services, false).await;
    services.set_remna(Some(remna.clone()));
    handle_update(&ctx, text_update(1, 812, "/start")).await;
    handle_update(&ctx, callback_update(2, 812, "trial:2")).await;
    let order = trial_orders(&services, 812).await.remove(0);
    services.fulfillment().run(order.id).await.unwrap();
    finish_trial(&services, 812).await;
    handle_update(&ctx, callback_update(3, 812, "m")).await;
    assert!(!last_buttons(&server).await.contains(&"trial".to_string()));
    handle_update(&ctx, callback_update(4, 812, "trial:1")).await;
    assert_eq!(trial_orders(&services, 812).await.len(), 1);
    db.cleanup().await;
}

#[tokio::test]
async fn в_боте_можно_взять_оба_варианта_сразу() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let remna = remnawave();
    each_beside(&services, true, true).await;
    services.set_remna(Some(remna.clone()));
    handle_update(&ctx, text_update(1, 813, "/start")).await;
    handle_update(&ctx, callback_update(2, 813, "trial:1")).await;
    let order = trial_orders(&services, 813).await.remove(0);
    services.fulfillment().run(order.id).await.unwrap();
    handle_update(&ctx, callback_update(3, 813, "m")).await;
    let labels = last_labels(&server).await;
    assert!(
        labels.contains(&"Попробовать «Мобильный»".to_string()),
        "{labels:?}"
    );
    handle_update(&ctx, callback_update(4, 813, "trial")).await;
    let orders = trial_orders(&services, 813).await;
    assert_eq!(orders.len(), 2);
    let second = orders.iter().find(|o| o.id != order.id).unwrap().id;
    services.fulfillment().run(second).await.unwrap();
    assert_eq!(remna.users().len(), 2);
    handle_update(&ctx, callback_update(5, 813, "m")).await;
    let menu = last_text(&server).await;
    assert!(
        menu.contains("Обычный") && menu.contains("Мобильный"),
        "{menu}"
    );
    assert!(!last_buttons(&server).await.contains(&"trial".to_string()));
    handle_update(&ctx, callback_update(6, 813, "subs")).await;
    let labels = last_labels(&server).await;
    for name in ["Обычный", "Мобильный"] {
        assert!(labels.iter().any(|l| l.contains(name)), "{labels:?}");
    }
    db.cleanup().await;
}

#[tokio::test]
async fn общая_кнопка_оставляет_выбор_последнего_пробного_варианта() {
    use sn_services::bot_layout::LayoutUpdate;
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    each_beside(&services, true, true).await;
    let owner = services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-раскладки")
        .await
        .unwrap()
        .0;
    let ops = services.bot_layout();
    assert!(!ops.view().await.unwrap().trial_always_choose);
    let set = async |on: bool| {
        let update = LayoutUpdate {
            trial_always_choose: Some(on),
            ..Default::default()
        };
        assert_eq!(
            ops.update(&update, owner)
                .await
                .unwrap()
                .trial_always_choose,
            on
        );
        services.set_remna(Some(remnawave()));
    };
    set(true).await;
    handle_update(&ctx, text_update(1, 875, "/start")).await;
    let before = last_labels(&server).await;
    assert!(
        before.contains(&"Попробовать бесплатно".to_string()),
        "{before:?}"
    );
    handle_update(&ctx, callback_update(2, 875, "trial")).await;
    let options = last_buttons(&server).await;
    assert!(options.contains(&"trial:1".to_string()) && options.contains(&"trial:2".to_string()));
    handle_update(&ctx, callback_update(3, 875, "trial:1")).await;
    let first = trial_orders(&services, 875).await.remove(0);
    services.fulfillment().run(first.id).await.unwrap();
    handle_update(&ctx, callback_update(4, 875, "m")).await;
    let labels = last_labels(&server).await;
    assert!(
        labels.contains(&"Попробовать бесплатно".to_string()),
        "{labels:?}"
    );
    assert!(!labels.iter().any(|s| s.contains("Мобильный")));
    handle_update(&ctx, callback_update(5, 875, "trial")).await;
    let text = last_text(&server).await;
    assert!(
        text.contains("Мобильный") && !text.contains("Обычный"),
        "{text}"
    );
    let options = last_buttons(&server).await;
    assert_eq!(
        options
            .iter()
            .filter(|s| s.starts_with("trial:"))
            .collect::<Vec<_>>(),
        ["trial:2"]
    );
    assert_eq!(trial_orders(&services, 875).await.len(), 1);
    handle_update(&ctx, callback_update(6, 875, "trial:2")).await;
    let orders = trial_orders(&services, 875).await;
    assert_eq!(orders.len(), 2);
    let second = orders.iter().find(|o| o.id != first.id).unwrap().id;
    services.fulfillment().run(second).await.unwrap();
    handle_update(&ctx, callback_update(7, 875, "m")).await;
    assert!(!last_buttons(&server).await.contains(&"trial".to_string()));
    handle_update(&ctx, callback_update(8, 875, "trial")).await;
    assert_eq!(trial_orders(&services, 875).await.len(), 2);
    set(false).await;
    assert!(!ops.view().await.unwrap().trial_always_choose);
    db.cleanup().await;
}
