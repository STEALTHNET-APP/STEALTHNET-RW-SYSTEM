use super::*;
use sn_domain::bot_content::ContentConfig;
use sn_domain::client::{Languages, Locale};
use sn_services::bot_content::ContentUpdate;
use std::collections::BTreeMap;

fn english_user(id: i64) -> serde_json::Value {
    serde_json::json!({
        "id": id, "is_bot": false, "first_name": "Ann", "username": "ann_w", "language_code": "en-GB"
    })
}

pub(super) fn english_text(update_id: i64, from: i64, text: &str) -> Update {
    serde_json::from_value(serde_json::json!({
        "update_id": update_id,
        "message": {
            "message_id": update_id, "from": english_user(from),
            "chat": {"id": from, "type": "private"}, "date": 1, "text": text
        }
    }))
    .unwrap()
}

pub(super) fn english_callback(update_id: i64, from: i64, data: &str) -> Update {
    serde_json::from_value(serde_json::json!({
        "update_id": update_id,
        "callback_query": {
            "id": format!("cb{update_id}"), "from": english_user(from), "data": data,
            "message": {"message_id": 55, "chat": {"id": from, "type": "private"}, "date": 1}
        }
    }))
    .unwrap()
}

async fn owner(services: &Services) -> sn_domain::ids::AdminId {
    services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap()
        .0
}

pub(super) async fn english_on(services: &Services, default: Locale) {
    let admin = owner(services).await;
    services
        .settings_ops()
        .update_languages(
            &Languages {
                english: true,
                default,
            },
            admin,
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn без_английского_клиент_из_англоязычного_telegram_видит_русский() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, english_text(1, 951, "/start")).await;
    assert!(last_text(&server).await.contains("Подписки пока нет"));
    assert!(!last_buttons(&server).await.contains(&"lang".to_string()));
    assert_eq!(client_of(&services, 951).await.unwrap().locale, Locale::Ru);
    handle_update(&ctx, english_text(2, 951, "/language")).await;
    assert!(last_text(&server).await.contains("Подписки пока нет"));
    db.cleanup().await;
}

#[tokio::test]
async fn с_английским_новый_клиент_получает_язык_из_telegram_и_может_сменить_его() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    english_on(&services, Locale::Ru).await;
    handle_update(&ctx, english_text(1, 952, "/start")).await;
    assert_eq!(client_of(&services, 952).await.unwrap().locale, Locale::En);
    let menu = last_text(&server).await;
    assert!(menu.contains("No subscription yet."), "{menu}");
    let labels = last_labels(&server).await;
    assert!(
        labels.contains(&"Buy a subscription".to_string()),
        "{labels:?}"
    );
    assert!(labels.contains(&"Language".to_string()), "{labels:?}");
    assert!(last_buttons(&server).await.contains(&"lang".to_string()));

    handle_update(&ctx, english_callback(2, 952, "lang")).await;
    assert_eq!(last_text(&server).await, "Choose your language:");
    let labels = last_labels(&server).await;
    assert!(labels.contains(&"Русский".to_string()), "{labels:?}");
    assert!(labels.contains(&"✓ English".to_string()), "{labels:?}");

    handle_update(&ctx, english_callback(3, 952, "lang:ru")).await;
    assert_eq!(client_of(&services, 952).await.unwrap().locale, Locale::Ru);
    assert!(last_text(&server).await.contains("Подписки пока нет"));
    assert!(last_labels(&server).await.contains(&"Язык".to_string()));

    handle_update(&ctx, english_text(4, 952, "/start")).await;
    assert!(last_text(&server).await.contains("Подписки пока нет"));

    handle_update(&ctx, english_text(5, 952, "/language")).await;
    assert_eq!(last_text(&server).await, "Выберите язык:");
    handle_update(&ctx, english_callback(6, 952, "lang:en")).await;
    assert_eq!(client_of(&services, 952).await.unwrap().locale, Locale::En);
    assert!(last_text(&server).await.contains("No subscription yet."));
    db.cleanup().await;
}

#[tokio::test]
async fn английский_текст_оператора_важнее_стандартного_а_без_него_стандартный() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    english_on(&services, Locale::Ru).await;
    let admin = owner(&services).await;
    services
        .bot_content_ops()
        .update_content(
            &ContentUpdate {
                texts: BTreeMap::from([(
                    "menu.greeting".to_string(),
                    Some("Привет, {name}!".to_string()),
                )]),
                ..ContentUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
    handle_update(&ctx, english_text(1, 953, "/start")).await;
    let menu = last_text(&server).await;
    assert!(!menu.contains("Привет"), "{menu}");
    assert!(menu.contains("No subscription yet."), "{menu}");

    services
        .bot_content_ops()
        .update_content(
            &ContentUpdate {
                en: Some(sn_services::bot_content::TranslationUpdate {
                    texts: BTreeMap::from([(
                        "menu.greeting".to_string(),
                        Some("Hi, {name}!".to_string()),
                    )]),
                    buttons: BTreeMap::from([(
                        "menu.btn.buy".to_string(),
                        Some("Get VPN".to_string()),
                    )]),
                }),
                ..ContentUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
    handle_update(&ctx, english_text(2, 953, "/start")).await;
    assert!(last_text(&server).await.contains("Hi, Ann!"));
    assert!(last_labels(&server).await.contains(&"Get VPN".to_string()));
    let stored: ContentConfig = services.bot_content().content.config().clone();
    assert_eq!(stored.en.texts["menu.greeting"], "Hi, {name}!");
    assert_eq!(stored.texts["menu.greeting"], "Привет, {name}!");
    db.cleanup().await;
}

#[tokio::test]
async fn отказ_антибота_и_кнопка_меню_по_английски() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    english_on(&services, Locale::Ru).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set(
                sn_domain::settings::keys::TRIAL,
                &serde_json::to_value(sn_domain::settings::TrialSettings::single(
                    true,
                    3,
                    vec![sn_domain::ids::SquadId(uuid::Uuid::from_u128(1))],
                    sn_domain::traffic::TrafficPolicy::UNLIMITED,
                    1,
                ))
                .unwrap(),
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    services.set_remna(Some(Arc::new(sn_remnawave::fake::FakeRemnawave::new())));
    antibot_mode(&services, "block").await;
    handle_update(&ctx, english_text(1, 957, "/start")).await;
    let client = client_of(&services, 957).await.unwrap();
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
    handle_update(&ctx, english_callback(2, 957, "trial")).await;
    let text = last_text(&server).await;
    assert!(
        text.contains("The free trial isn't available for this account"),
        "{text}"
    );
    assert_eq!(last_labels(&server).await, ["Main menu"]);
    db.cleanup().await;
}

#[tokio::test]
async fn после_выключения_английского_клиент_снова_видит_русский() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    english_on(&services, Locale::En).await;
    handle_update(&ctx, english_text(1, 954, "/start")).await;
    assert!(last_text(&server).await.contains("No subscription yet."));
    let admin = owner(&services).await;
    services
        .settings_ops()
        .update_languages(&Languages::default(), admin)
        .await
        .unwrap();
    handle_update(&ctx, english_text(2, 954, "/start")).await;
    assert!(last_text(&server).await.contains("Подписки пока нет"));
    assert_eq!(client_of(&services, 954).await.unwrap().locale, Locale::En);
    db.cleanup().await;
}

#[test]
fn свой_текст_правила_трафика_заменяет_общий_на_языке_клиента() {
    use sn_domain::traffic::GIB;
    let offset = chrono::FixedOffset::east_opt(3 * 3600).unwrap();
    let render = |locale: Locale, template: &str, own: serde_json::Value| {
        let content = sn_services::bot_content::BotContent::default().in_locale(locale);
        let mut params = serde_json::json!({
            "used": "52 ГБ", "limit": "50 ГБ", "used_bytes": 52 * GIB, "limit_bytes": 50 * GIB,
            "period": "week", "when": "На этой неделе", "per": "в неделю",
            "until": "21.12 в 00:00", "until_at": "2026-12-20T21:00:00Z"
        });
        for (key, value) in own.as_object().unwrap() {
            params[key] = value.clone();
        }
        let shown = sn_domain::lang::sync_scope(locale, || {
            crate::notify::render(&content.content, template, &params, offset)
        })
        .unwrap();
        assert!(!shown.keyboard.inline_keyboard.is_empty());
        shown.text
    };
    let own = serde_json::json!({
        "text": "{when} <b>{used}</b> из {limit} {per}. Нужно больше? Возьмите «Семейный» &amp; не думайте о лимите.",
        "text_en": "{when} <b>{used}</b> of {limit} {per}."
    });
    assert_eq!(
        render(Locale::Ru, "traffic_warning", own.clone()),
        "На этой неделе <b>52\u{a0}ГБ</b> из 50\u{a0}ГБ в неделю. Нужно больше? Возьмите «Семейный» &amp; не думайте о лимите."
    );
    assert_eq!(
        render(Locale::En, "traffic_warning", own),
        "This week <b>52\u{a0}GB</b> of 50\u{a0}GB per week."
    );
    let russian_only = serde_json::json!({ "text": "Пауза до {until}" });
    assert_eq!(
        render(Locale::Ru, "traffic_restricted", russian_only.clone()),
        "Пауза до 21.12 в 00:00"
    );
    assert_eq!(
        render(Locale::En, "traffic_restricted", russian_only),
        "Пауза до 21\u{a0}December, 00:00"
    );
    for empty in [serde_json::json!({}), serde_json::json!({ "text": " " })] {
        assert!(
            render(Locale::Ru, "traffic_warning", empty)
                .starts_with("На этой неделе через VPN прошло 52\u{a0}ГБ")
        );
    }
}

#[test]
fn уведомления_и_их_параметры_по_английски() {
    use sn_domain::money::{Currency, Money};
    use sn_domain::traffic::GIB;
    let content = sn_services::bot_content::BotContent::default().in_locale(Locale::En);
    let offset = chrono::FixedOffset::east_opt(0).unwrap();
    let render = |template: &str, params: serde_json::Value| {
        sn_domain::lang::sync_scope(Locale::En, || {
            crate::notify::render(&content.content, template, &params, offset)
        })
        .unwrap()
        .text
    };
    assert_eq!(
        render(
            "payment_paid",
            serde_json::json!({ "amount": Money::new(1500, Currency::Usd) })
        ),
        "Payment of $15.00 received. The subscription will update within a minute."
    );
    let restricted = render(
        "traffic_restricted",
        serde_json::json!({
            "used": "52 ГБ", "limit": "50 ГБ", "used_bytes": 52 * GIB, "limit_bytes": 50 * GIB,
            "period": "day", "when": "Сегодня", "per": "в сутки",
            "until": "19.11 в 00:00", "until_at": "2026-11-19T00:00:00Z"
        }),
    );
    assert_eq!(
        restricted,
        "Today you've used 52\u{a0}GB with a limit of 50\u{a0}GB per day. Access is restricted until 19\u{a0}November, 00:00 and comes back on its own."
    );
    assert_eq!(
        render(
            "payment.credited",
            serde_json::json!({ "text": "Оплата пришла с излишком", "text_en": "You paid more than needed" })
        ),
        "You paid more than needed"
    );
    let gift = render(
        "gift.redeemed",
        serde_json::json!({ "code": "ABCD-EFGH-JKLM", "tariff": "Стандарт", "term": "1 месяц", "days": 30 }),
    );
    assert!(gift.contains("“Стандарт” for 1\u{a0}month"), "{gift}");
    let won = render(
        "contest_won",
        serde_json::json!({
            "title": "Зимний", "prize": "+30 дней к подписке",
            "prize_data": { "kind": "days", "days": 30 }, "note": "Дни уже добавлены к подписке."
        }),
    );
    assert!(
        won.contains("Prize: +30\u{a0}days of subscription."),
        "{won}"
    );
    assert!(
        won.contains("The days are already added to your subscription."),
        "{won}"
    );
    let placed = render(
        "contest_won",
        serde_json::json!({
            "title": "Зимний", "prize": "Мерч", "place": 2, "tiered": true,
            "prize_data": { "kind": "custom", "title": "Мерч" },
            "note": sn_modules::catalog::prize::CUSTOM_NOTE
        }),
    );
    assert_eq!(
        placed,
        "You took 2nd place in the “Зимний” giveaway!\nPrize: Мерч. To get your prize, write to support."
    );
    let russian = sn_services::bot_content::BotContent::default();
    let plain = crate::notify::render(
        &russian.content,
        "traffic_warning",
        &serde_json::json!({
            "used": "52\u{a0}ГБ", "limit": "50\u{a0}ГБ", "used_bytes": 52 * GIB, "limit_bytes": 50 * GIB,
            "period": "day", "when": "Сегодня", "per": "в сутки"
        }),
        offset,
    )
    .unwrap()
    .text;
    assert!(
        plain.starts_with("Сегодня через VPN прошло 52\u{a0}ГБ"),
        "{plain}"
    );
    let torrents = |template: &str| {
        let params = serde_json::json!({
            "until": "11.12 в 12:30", "until_at": "2026-12-11T12:30:00Z", "also_mail": true
        });
        let (english, russian) = (
            render(template, params.clone()),
            crate::notify::render(&russian.content, template, &params, offset)
                .unwrap()
                .text,
        );
        (english, russian)
    };
    let (english, russian) = torrents("torrent_restricted");
    assert!(!english.contains("11.12 в"), "{english}");
    assert!(russian.contains("11.12 в"), "{russian}");
    for template in ["torrent_warning", "torrent_lifted"] {
        let (english, russian) = torrents(template);
        assert!(
            !english.chars().any(|c| ('а'..='я').contains(&c)),
            "{english}"
        );
        assert!(russian.to_lowercase().contains("торрент"), "{russian}");
    }
    let (english, russian) = torrents("sharing_suspended");
    assert!(
        english.contains("11\u{a0}December, 12:30") && english.contains("contact support"),
        "{english}"
    );
    assert!(
        russian.contains("11.12 в") && russian.contains("напишите в поддержку"),
        "{russian}"
    );
    for (template, word) in [
        ("sharing_warning", "пользуется кто-то ещё"),
        ("sharing_resumed", "снова открыт"),
    ] {
        let (english, russian) = torrents(template);
        assert!(
            !english.chars().any(|c| ('а'..='я').contains(&c)),
            "{english}"
        );
        assert!(russian.contains(word), "{russian}");
    }
}

#[tokio::test]
async fn конкурс_в_боте_по_английски_с_условиями_и_призом() {
    use chrono::{Duration, Utc};
    use sn_domain::module::ModuleId;
    use sn_modules::catalog::contests::{self, ConditionsDraft, ContestDraft};
    use sn_modules::catalog::prize::PrizeDraft;
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    english_on(&services, Locale::Ru).await;
    services
        .modules()
        .set_enabled(services.store(), ModuleId::Contests, true, None)
        .await
        .unwrap();
    let created = contests::create(
        &services.module_context(),
        &ContestDraft {
            title: "Зимний розыгрыш".into(),
            description: None,
            prize: PrizeDraft::Days { days: 7 }.into(),
            winners: 2,
            starts_at: None,
            ends_at: Utc::now() + Duration::days(3),
            conditions: ConditionsDraft {
                subscription: true,
                ..ConditionsDraft::default()
            },
            messages: None,
        },
        None,
    )
    .await
    .unwrap();
    handle_update(&ctx, english_text(1, 955, "/start")).await;
    assert!(
        last_labels(&server)
            .await
            .contains(&"Giveaways".to_string())
    );
    handle_update(
        &ctx,
        english_callback(2, 955, &format!("ct:{}", created.id)),
    )
    .await;
    let card = last_text(&server).await;
    assert!(card.contains("<b>Зимний розыгрыш</b>"), "{card}");
    assert!(
        card.contains("Prize: +7\u{a0}days of subscription. Winners: 2."),
        "{card}"
    );
    assert!(card.contains("An active subscription"), "{card}");
    assert!(card.contains("Results on "), "{card}");
    assert!(!card.contains("Итоги"), "{card}");
    assert!(last_labels(&server).await.contains(&"Join".to_string()));
    let tiered = contests::create(
        &services.module_context(),
        &ContestDraft {
            title: "По местам".into(),
            description: None,
            prize: contests::PrizeConfigDraft::Tiered(vec![
                contests::PrizeTierDraft {
                    from_place: 1,
                    to_place: 1,
                    prize: PrizeDraft::Days { days: 30 },
                },
                contests::PrizeTierDraft {
                    from_place: 2,
                    to_place: 3,
                    prize: PrizeDraft::Days { days: 7 },
                },
            ]),
            winners: 0,
            starts_at: None,
            ends_at: Utc::now() + Duration::days(3),
            conditions: ConditionsDraft::default(),
            messages: None,
        },
        None,
    )
    .await
    .unwrap();
    handle_update(&ctx, english_callback(3, 955, &format!("ct:{}", tiered.id))).await;
    let card = last_text(&server).await;
    assert!(
        card.contains(
            "Prizes:\n1st\u{a0}place — +30\u{a0}days of subscription\n2nd–3rd\u{a0}place — +7\u{a0}days of subscription\nWinners: 3."
        ),
        "{card}"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn страницы_документов_ведут_на_сайт_панели_и_названия_по_языку() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let mut conn = services.store().conn().await.unwrap();
    conn.settings()
        .set(
            sn_services::bot_content::DOCUMENTS_KEY,
            &serde_json::json!([
                {"title": "Оферта", "title_en": "Offer", "url": "https://example.com/offer"},
                {"id": "p1page0001", "title": "Политика", "title_en": "Privacy policy", "url": "", "path": "/privacy-policy"}
            ]),
            None,
        )
        .await
        .unwrap();
    conn.settings()
        .set(
            sn_services::bot_content::CONSENT_KEY,
            &serde_json::json!(false),
            None,
        )
        .await
        .unwrap();
    drop(conn);
    services.reload().await.unwrap();
    handle_update(&ctx, text_update(1, 961, "/start")).await;
    handle_update(&ctx, callback_update(2, 961, "docs")).await;
    let text = last_text(&server).await;
    assert!(
        text.contains("<a href=\"https://example.com/offer\">Оферта</a>"),
        "{text}"
    );
    assert!(
        !text.contains("Политика"),
        "без адреса панели страницу не на что вести: {text}"
    );

    let mut conn = services.store().conn().await.unwrap();
    conn.settings()
        .set(
            sn_domain::settings::keys::PUBLIC_URL,
            &serde_json::json!("https://vpn.example.com/"),
            None,
        )
        .await
        .unwrap();
    drop(conn);
    services.reload().await.unwrap();
    handle_update(&ctx, callback_update(3, 961, "docs")).await;
    let text = last_text(&server).await;
    assert!(
        text.contains("<a href=\"https://vpn.example.com/privacy-policy\">Политика</a>"),
        "{text}"
    );

    english_on(&services, Locale::En).await;
    handle_update(&ctx, english_text(4, 962, "/start")).await;
    handle_update(&ctx, english_callback(5, 962, "docs")).await;
    let text = last_text(&server).await;
    assert!(
        text.contains("<a href=\"https://example.com/offer\">Offer</a>"),
        "{text}"
    );
    assert!(
        text.contains("<a href=\"https://vpn.example.com/privacy-policy\">Privacy policy</a>"),
        "{text}"
    );
    db.cleanup().await;
}
