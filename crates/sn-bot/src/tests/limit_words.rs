use super::client_letters::{
    decoded, email_client, fake_smtp, handler_for, mail_on, site_on, subject_of,
};
use super::single_subscription::{give, set_multi, tariff_in};
use super::*;
use serde_json::json;
use sn_domain::bot_content::visible_len;
use sn_domain::client::Locale;
use sn_domain::ids::SubscriptionId;
use sn_domain::settings::{TrialSettings, keys};
use sn_modules::catalog::limits::{self, quotas};
use sn_modules::catalog::torrents;
use sn_services::bot_content::{ContentUpdate, TranslationUpdate};
use sn_services::mail_letters::{DraftTexts, LangDrafts, LettersUpdate};

const OWN: &str = "<b>{tariff}</b>, подписка №{sub_index}: {used} из {limit}";
const OWN_EN: &str = "<b>{tariff}</b>, subscription #{sub_index}: {used} of {limit}";
const NAME: &str = "🚀 Быстрый <1> & тихий";
const NAME_HTML: &str = "🚀 Быстрый &lt;1&gt; &amp; тихий";
const ALL: [(&str, &str); 10] = [
    (limits::TEMPLATE_WARNING, "notify.traffic_warning"),
    (limits::TEMPLATE_RESTRICTED, "notify.traffic_restricted"),
    (limits::TEMPLATE_LIFTED, "notify.traffic_lifted"),
    (quotas::TEMPLATE_EARLY, "notify.node_quota_early"),
    (quotas::TEMPLATE_WARNING, "notify.node_quota_warning"),
    (quotas::TEMPLATE_CUT, "notify.node_quota_cut"),
    (quotas::TEMPLATE_BACK, "notify.node_quota_back"),
    (torrents::TEMPLATE_WARNING, "notify.torrent_warning"),
    (torrents::TEMPLATE_RESTRICTED, "notify.torrent_restricted"),
    (torrents::TEMPLATE_LIFTED, "notify.torrent_lifted"),
];

fn old_params() -> serde_json::Value {
    json!({
        "title": "Игровые", "title_en": "Gaming",
        "used_bytes": 56u64 << 30, "limit_bytes": 50u64 << 30, "left_bytes": 1u64 << 30,
        "used": "56 ГБ", "limit": "50 ГБ", "period": "day", "when": "Сегодня", "per": "в сутки",
        "until": "16.12 в 00:00", "until_at": "2026-12-16T00:00:00Z"
    })
}

fn params(subscription: SubscriptionId) -> serde_json::Value {
    let mut params = old_params();
    params["subscription_id"] = json!(subscription);
    params
}

fn own(subscription: SubscriptionId) -> serde_json::Value {
    let mut params = params(subscription);
    params["text"] = json!(OWN);
    params["text_en"] = json!(OWN_EN);
    params
}

async fn common_texts(services: &Services, ru: &str, en: &str) {
    let (owner, _) = services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap();
    let texts = |text: &str| {
        ALL.iter()
            .map(|(_, key)| (key.to_string(), Some(text.to_string())))
            .collect()
    };
    services
        .bot_content_ops()
        .update_content(
            &ContentUpdate {
                texts: texts(ru),
                en: Some(TranslationUpdate {
                    texts: texts(en),
                    ..TranslationUpdate::default()
                }),
                ..ContentUpdate::default()
            },
            owner,
        )
        .await
        .unwrap();
}

async fn told(
    services: &Services,
    server: &MockServer,
    client: ClientId,
    template: &str,
    params: serde_json::Value,
) -> String {
    assert_eq!(
        notify(services, &handler_for(server), client, template, params).await,
        JobResult::Done
    );
    last_text(server).await
}

async fn locale(services: &Services, client: ClientId, locale: Locale) {
    let mut conn = services.store().conn().await.unwrap();
    conn.clients().set_locale(client, locale).await.unwrap();
}

#[tokio::test]
async fn название_и_номер_подписки_те_же_что_в_меню_бота() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    languages::english_on(&services, Locale::Ru).await;
    set_multi(&services, true).await;
    let standard = tariff_in(&db, "Обычный", "Стандарт").await;
    let fast = tariff_in(&db, "Быстрый", NAME).await;
    handle_update(&ctx, text_update(1, 781, "/start")).await;
    let client = client_of(&services, 781).await.unwrap().id;
    let first = give(&db, client, &standard, 91).await;
    let second = give(&db, client, &fast, 92).await;

    handle_update(&ctx, text_update(2, 781, "/start")).await;
    let menu = last_text(&server).await;
    assert!(menu.contains("1. Стандарт"), "{menu}");
    assert!(menu.contains(&format!("2. {NAME_HTML}")), "{menu}");

    let shown = told(
        &services,
        &server,
        client,
        limits::TEMPLATE_WARNING,
        own(second),
    )
    .await;
    assert_eq!(
        shown,
        format!("<b>{NAME_HTML}</b>, подписка №2: 56\u{a0}ГБ из 50\u{a0}ГБ")
    );
    let shown = told(&services, &server, client, quotas::TEMPLATE_CUT, own(first)).await;
    assert!(
        shown.starts_with("<b>Стандарт</b>, подписка №1: "),
        "{shown}"
    );

    common_texts(
        &services,
        "{tariff} №{sub_index}",
        "{tariff} no. {sub_index}",
    )
    .await;
    for (template, _) in ALL {
        let shown = told(&services, &server, client, template, params(second)).await;
        assert_eq!(shown, format!("{NAME_HTML} №2"), "{template}");
    }
    locale(&services, client, Locale::En).await;
    for (template, _) in ALL {
        let shown = told(&services, &server, client, template, params(second)).await;
        assert_eq!(shown, format!("{NAME_HTML} no. 2"), "{template}");
    }
    let shown = told(
        &services,
        &server,
        client,
        quotas::TEMPLATE_EARLY,
        own(second),
    )
    .await;
    assert_eq!(
        shown,
        format!("<b>{NAME_HTML}</b>, subscription #2: 56\u{a0}GB of 50\u{a0}GB")
    );
    locale(&services, client, Locale::Ru).await;

    let mut conn = services.store().conn().await.unwrap();
    conn.subscriptions()
        .end(first, chrono::Utc::now())
        .await
        .unwrap();
    conn.tariffs().soft_delete(fast.id).await.unwrap();
    drop(conn);
    let third = give(&db, client, &standard, 93).await;
    handle_update(&ctx, text_update(3, 781, "/start")).await;
    let menu = last_text(&server).await;
    assert!(menu.contains("1. Подписка"), "{menu}");
    assert!(menu.contains("2. Стандарт"), "{menu}");
    for (subscription, expected) in [
        (second, "Подписка №1".to_string()),
        (third, "Стандарт №2".to_string()),
    ] {
        let shown = told(
            &services,
            &server,
            client,
            limits::TEMPLATE_RESTRICTED,
            params(subscription),
        )
        .await;
        assert_eq!(shown, expected);
    }
    db.cleanup().await;
}

#[tokio::test]
async fn без_подписки_в_сообщении_нет_скобок_и_пустых_мест() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    languages::english_on(&services, Locale::Ru).await;
    set_multi(&services, true).await;
    let standard = tariff_in(&db, "Обычный", "Стандарт").await;
    handle_update(&ctx, text_update(1, 782, "/start")).await;
    let client = client_of(&services, 782).await.unwrap().id;
    common_texts(
        &services,
        "«{tariff}» №{sub_index}",
        "“{tariff}” no. {sub_index}",
    )
    .await;

    let gone = SubscriptionId(i64::MAX);
    for (params, ru, en) in [
        (old_params(), "«Подписка» №—", "“Subscription” no. —"),
        (params(gone), "«Подписка» №1", "“Subscription” no. 1"),
    ] {
        for (template, _) in ALL {
            locale(&services, client, Locale::Ru).await;
            let shown = told(&services, &server, client, template, params.clone()).await;
            assert_eq!(shown, ru, "{template}");
            locale(&services, client, Locale::En).await;
            let shown = told(&services, &server, client, template, params.clone()).await;
            assert_eq!(shown, en, "{template}");
        }
    }
    locale(&services, client, Locale::Ru).await;

    let first = give(&db, client, &standard, 94).await;
    let from_queue = |services, server| {
        told(
            services,
            server,
            client,
            limits::TEMPLATE_WARNING,
            old_params(),
        )
    };
    assert_eq!(from_queue(&services, &server).await, "«Стандарт» №1");
    let second = give(&db, client, &standard, 95).await;
    assert_eq!(from_queue(&services, &server).await, "«Подписка» №—");
    let mut sold = old_params();
    sold["buy"] = json!(second);
    let shown = told(&services, &server, client, quotas::TEMPLATE_CUT, sold).await;
    assert_eq!(shown, "«Стандарт» №2");

    let mut conn = services.store().conn().await.unwrap();
    for id in [first, second] {
        conn.subscriptions()
            .end(id, chrono::Utc::now())
            .await
            .unwrap();
    }
    drop(conn);
    let shown = told(
        &services,
        &server,
        client,
        limits::TEMPLATE_LIFTED,
        params(second),
    )
    .await;
    assert_eq!(shown, "«Стандарт» №1");
    db.cleanup().await;
}

#[tokio::test]
async fn у_пробной_подписки_название_варианта_как_в_меню() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let standard = tariff_in(&db, "Обычный", "Стандарт").await;
    handle_update(&ctx, text_update(1, 783, "/start")).await;
    let client = client_of(&services, 783).await.unwrap().id;
    let trial = give(&db, client, &standard, 96).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query("UPDATE subscriptions SET kind = 'trial', tariff_id = NULL WHERE id = $1")
            .bind(trial.0)
            .execute(conn.conn())
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO orders (client_id, subscription_id, kind, status, intent, quote, snapshot, currency, total_minor) \
             VALUES ($1, $2, 'trial', 'fulfilled', '{}', '{}', '{\"name\": \"🎁 Европа\"}', 'USD', 0)",
        )
        .bind(client.0)
        .bind(trial.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let one = |services, server| {
        told(
            services,
            server,
            client,
            limits::TEMPLATE_WARNING,
            own(trial),
        )
    };
    let shown = one(&services, &server).await;
    assert!(
        shown.starts_with("<b>Подписка</b>, подписка №1: "),
        "{shown}"
    );
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::TRIAL,
                &TrialSettings {
                    each_variant: true,
                    ..TrialSettings::default()
                },
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    let shown = one(&services, &server).await;
    assert!(
        shown.starts_with("<b>🎁 Европа</b>, подписка №1: "),
        "{shown}"
    );
    handle_update(&ctx, text_update(2, 783, "/start")).await;
    let menu = last_text(&server).await;
    assert!(menu.contains("🎁 Европа"), "{menu}");
    db.cleanup().await;
}

#[tokio::test]
async fn в_письме_название_и_номер_стоят_в_теме_и_тексте() {
    let Some((db, services, server, _ctx)) = setup().await else {
        return;
    };
    site_on(&services).await;
    languages::english_on(&services, Locale::Ru).await;
    set_multi(&services, true).await;
    let standard = tariff_in(&db, "Обычный", "Стандарт").await;
    let fast = tariff_in(&db, "Быстрый", NAME).await;
    let client = email_client(&services, "olga@example.com").await;
    give(&db, client, &standard, 97).await;
    let second = give(&db, client, &fast, 98).await;
    let (port, letters) = fake_smtp().await;
    mail_on(&services, port, json!({})).await;
    let (owner, _) = services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap();
    let send = async |template: &str, params| {
        assert_eq!(
            notify(&services, &handler_for(&server), client, template, params).await,
            JobResult::Done
        );
        let letter = letters.lock().unwrap().last().unwrap().clone();
        (subject_of(&letter), decoded(&letter))
    };
    for (template, _) in ALL {
        let (subject, letter) = send(template, params(second)).await;
        for part in ["тихий", "{tariff}", "{sub_index}"] {
            assert!(
                !subject.contains(part) && !letter.contains(part),
                "{letter}"
            );
        }
    }
    let (_, letter) = send(limits::TEMPLATE_WARNING, own(second)).await;
    assert!(
        letter.contains(&format!("<b>{NAME_HTML}</b>, подписка №2: ")),
        "{letter}"
    );
    assert!(
        letter.contains(&format!("{NAME}, подписка №2: ")),
        "{letter}"
    );

    let mut update = LettersUpdate::default();
    for (_, key) in ALL {
        update.letters.insert(
            key.trim_start_matches("notify.").into(),
            LangDrafts {
                ru: Some(DraftTexts {
                    subject: "{tariff} №{sub_index}".into(),
                    text: "Тариф «{tariff}», подписка №{sub_index}".into(),
                    button: String::new(),
                }),
                en: Some(DraftTexts {
                    subject: "{tariff} no. {sub_index}".into(),
                    text: "Plan “{tariff}”, subscription no. {sub_index}".into(),
                    button: String::new(),
                }),
            },
        );
    }
    services.letters().update(&update, owner).await.unwrap();
    for (template, _) in ALL {
        let (subject, letter) = send(template, params(second)).await;
        assert_eq!(subject, format!("{NAME} №2"), "{template}");
        assert!(
            letter.contains(&format!("Тариф «{NAME_HTML}», подписка №2")),
            "{letter}"
        );
        let (subject, _) = send(template, old_params()).await;
        assert_eq!(subject, "Подписка №—", "{template}");
    }
    locale(&services, client, Locale::En).await;
    for (template, _) in ALL {
        let (subject, letter) = send(template, params(second)).await;
        assert_eq!(subject, format!("{NAME} no. 2"), "{template}");
        assert!(
            letter.contains(&format!("Plan “{NAME_HTML}”, subscription no. 2")),
            "{letter}"
        );
    }
    db.cleanup().await;
}

#[tokio::test]
async fn длинное_название_не_выводит_сообщение_за_предел_telegram() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let name = format!("🚀 {}", "&".repeat(90));
    let tariff = tariff_in(&db, "Обычный", &name).await;
    handle_update(&ctx, text_update(1, 784, "/start")).await;
    let client = client_of(&services, 784).await.unwrap().id;
    let subscription = give(&db, client, &tariff, 99).await;
    let mut params = params(subscription);
    let text = "<b>{tariff}</b>\n".repeat(200);
    assert!(text.chars().count() <= limits::MESSAGE_MAX);
    params["text"] = json!(text.trim());
    let shown = told(&services, &server, client, limits::TEMPLATE_WARNING, params).await;
    assert!(visible_len(&shown) <= 4096, "{}", visible_len(&shown));
    assert!(shown.ends_with("</b>"), "{shown}");
    db.cleanup().await;
}

#[test]
fn тексты_по_умолчанию_не_называют_тариф_и_номер() {
    for (_, key) in ALL {
        for locale in [Locale::Ru, Locale::En] {
            let text = sn_domain::bot_content::default_text(key, locale).unwrap();
            assert!(
                !text.contains("{tariff}") && !text.contains("{sub_index}"),
                "{text}"
            );
        }
    }
}
