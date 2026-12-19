use crate::notify::{render, templates};
use chrono::FixedOffset;
use serde_json::{Value, json};
use sn_domain::bot_content::{Content, ContentConfig};
use sn_domain::client::Locale;

fn show(c: &Content, template: &str, p: &Value) -> String {
    render(c, template, p, FixedOffset::east_opt(0).unwrap())
        .unwrap()
        .text
}

fn params() -> Value {
    json!({
        "order_kind":"renewal", "tariff":"A < B & C",
        "expire_at":"2027-02-18T14:00:00Z", "date":"2027-01-19T14:00:00Z",
        "amount":{"minor":27900,"currency":"RUB"},
        "balance":{"minor":52100,"currency":"RUB"},
        "missing":{"minor":4900,"currency":"RUB"}
    })
}

#[test]
fn уведомления_автопродления_подставляют_суммы_и_экранируют_тариф() {
    let mut cfg = ContentConfig::default();
    for key in [
        "notify.autorenew_upcoming",
        "notify.autorenew_failed",
        "notify.autorenew_success",
        "notify.autorenew_success_card",
    ] {
        cfg.texts.insert(
            key.into(),
            format!(
                "{key} {{tariff}} {{amount}} {{balance}} {}",
                if key == "notify.autorenew_failed" {
                    "{missing}"
                } else {
                    "{date}"
                }
            ),
        );
    }
    cfg.texts.insert(
        "notify.subscription_renewed".into(),
        "Вручную {date}".into(),
    );
    let c = Content::new(cfg);
    let mut p = params();
    let check = |event: &str, p: &Value, expected: &str| {
        let text = show(&c, event, p).replace('\u{a0}', " ");
        assert_eq!(text, expected);
    };
    check(
        templates::AUTORENEW_UPCOMING,
        &p,
        "notify.autorenew_upcoming A &lt; B &amp; C 279 ₽ 521 ₽ 19 января 2027",
    );
    check(
        templates::AUTORENEW_REMINDER,
        &p,
        "notify.autorenew_failed A &lt; B &amp; C 279 ₽ 521 ₽ 49 ₽",
    );
    p.as_object_mut().unwrap().remove("date");
    check(templates::ORDER_FULFILLED, &p, "Вручную 18 февраля 2027");
    p["autorenew"] = json!(true);
    p["from_balance"] = json!(true);
    check(
        templates::ORDER_FULFILLED,
        &p,
        "notify.autorenew_success A &lt; B &amp; C 279 ₽ 521 ₽ 18 февраля 2027",
    );
    p["from_balance"] = json!(false);
    check(
        templates::ORDER_FULFILLED,
        &p,
        "notify.autorenew_success_card A &lt; B &amp; C 279 ₽ 521 ₽ 18 февраля 2027",
    );
    p["amount"] = Value::Null;
    check(templates::ORDER_FULFILLED, &p, "Вручную 18 февраля 2027");
}

#[test]
fn карта_и_баланс_имеют_разные_тексты_на_обоих_языках() {
    let mut p = params();
    p["autorenew"] = json!(true);
    for (locale, card, bal) in [
        (Locale::Ru, "карты", "баланса"),
        (Locale::En, "card", "balance"),
    ] {
        let mut config = ContentConfig::default();
        let texts = if locale == Locale::Ru {
            &mut config.texts
        } else {
            &mut config.en.texts
        };
        for key in ["notify.autorenew_success", "notify.autorenew_success_card"] {
            texts.insert(
                key.into(),
                sn_domain::bot_content::default_text(key, locale)
                    .unwrap()
                    .into(),
            );
        }
        let c = Content::new(config).in_locale(locale);
        p["from_balance"] = json!(true);
        let debit = show(&c, templates::ORDER_FULFILLED, &p);
        p["from_balance"] = json!(false);
        let saved = show(&c, templates::ORDER_FULFILLED, &p);
        assert!(debit.contains(bal) && !debit.contains(card), "{debit}");
        assert!(saved.contains(card) && !saved.contains(bal), "{saved}");
        assert!(!saved.contains('{') && !debit.contains('{'));
    }
}

#[test]
fn общий_текст_наследуется_по_языку_и_способу_оплаты() {
    let mut p = params();
    p["autorenew"] = json!(true);
    let mut config = ContentConfig::default();
    config.texts.insert(
        "notify.subscription_renewed".into(),
        "Продлили до {date}".into(),
    );
    config.en.texts.insert(
        "notify.subscription_renewed".into(),
        "Active until {date}".into(),
    );
    for locale in [Locale::Ru, Locale::En] {
        for c in [Content::default(), Content::new(config.clone())] {
            let c = c.in_locale(locale);
            let manual = show(&c, templates::ORDER_FULFILLED, &params());
            for debit in [false, true] {
                p["from_balance"] = json!(debit);
                assert_eq!(show(&c, templates::ORDER_FULFILLED, &p), manual);
            }
        }
    }
    config.en.texts.insert(
        "notify.autorenew_success_card".into(),
        "Charged {amount}".into(),
    );
    p["amount"]["currency"] = json!("USD");
    p["from_balance"] = json!(false);
    let ru = Content::new(config);
    let en = ru.clone().in_locale(Locale::En);
    let card = show(&en, templates::ORDER_FULFILLED, &p);
    assert!(
        card.starts_with("Charged ") && card.contains('$') && !card.contains('₽'),
        "{card}"
    );
    assert!(show(&ru, templates::ORDER_FULFILLED, &p).starts_with("Продлили"));
    p["from_balance"] = json!(true);
    assert!(show(&en, templates::ORDER_FULFILLED, &p).starts_with("Active until"));
}

#[test]
fn предупреждение_при_выключенном_балансе_ведёт_в_подписки() {
    let mut p = params();
    p["balance_off"] = json!(true);
    for locale in [Locale::Ru, Locale::En] {
        let c = Content::default().in_locale(locale);
        let r = render(
            &c,
            templates::AUTORENEW_UPCOMING,
            &p,
            FixedOffset::east_opt(0).unwrap(),
        )
        .unwrap();
        assert!(!r.text.contains("баланс") && !r.text.contains("balance"));
        assert_eq!(
            r.keyboard.inline_keyboard[0][0].text,
            c.template("notify.btn.subscription")
        );
    }
}

#[tokio::test]
async fn свой_текст_можно_сохранить_и_вернуть_к_общему_не_меняя_другие() {
    use super::setup;
    use sn_services::bot_content::ContentUpdate;

    let Some((db, services, _server, _ctx)) = setup().await else {
        return;
    };
    let (admin, _) = services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap();
    let common = "notify.subscription_renewed";
    let card = "notify.autorenew_success_card";
    let debit = "notify.autorenew_success";
    let ops = services.bot_content_ops();
    ops.update_content(
        &ContentUpdate {
            texts: [
                (common.into(), Some("До {date}".into())),
                (card.into(), Some("Карта {amount}".into())),
            ]
            .into(),
            ..Default::default()
        },
        admin,
    )
    .await
    .unwrap();
    let live = services.bot_content();
    assert_eq!(live.content.template(debit), "До {date}");
    assert_eq!(live.content.template(card), "Карта {amount}");
    ops.update_content(
        &ContentUpdate {
            texts: [
                (debit.into(), Some("{tariff} {amount} {balance}".into())),
                (card.into(), None),
            ]
            .into(),
            ..Default::default()
        },
        admin,
    )
    .await
    .unwrap();
    let live = services.bot_content();
    assert_eq!(live.content.template(common), "До {date}");
    assert_eq!(live.content.template(card), "До {date}");
    assert_eq!(live.content.template(debit), "{tariff} {amount} {balance}");
    db.cleanup().await;
}

#[tokio::test]
async fn до_списания_бот_предупреждает_только_о_действующем_автопродлении() {
    use super::*;
    use sn_domain::settings::keys;
    use sn_domain::subscription::{AutoRenewState, SubscriptionStatus};
    use sn_services::bot_content::ContentUpdate;
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let (admin, _) = services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap();
    services
        .bot_content_ops()
        .update_content(
            &ContentUpdate {
                texts: [(
                    "notify.autorenew_upcoming".into(),
                    Some("Проверка {tariff} | {amount} | {balance} | {date}".into()),
                )]
                .into(),
                ..Default::default()
            },
            admin,
        )
        .await
        .unwrap();
    reference::put_setting(
        &services,
        keys::AUTORENEW,
        json!({"charge_days_before":1,"notice_hours_before":24}),
    )
    .await;
    services.set_remna(Some(Arc::new(sn_remnawave::fake::FakeRemnawave::new())));
    let tariff = single_subscription::tariff_in(&db, "Обычные", "Тест & VPN").await;
    handle_update(&ctx, text_update(1, 8241, "/start")).await;
    let client = client_of(&services, 8241).await.unwrap().id;
    let end = services.now() + chrono::Duration::hours(47);
    let sub =
        reference::subscription(&db, &tariff, client, 8241, SubscriptionStatus::Active, end).await;
    let mut conn = db.store.conn().await.unwrap();
    conn.subscriptions()
        .set_autorenew(
            sub,
            AutoRenewState {
                enabled: true,
                period_id: Some(tariff.periods[0].id),
                pinned: false,
            },
        )
        .await
        .unwrap();
    services.autorenew().run_due(services.now()).await.unwrap();
    let jobs = conn
        .jobs()
        .claim(100, std::time::Duration::from_secs(30))
        .await
        .unwrap();
    let reminders: Vec<_> = jobs
        .iter()
        .map(|job| job.typed().unwrap())
        .filter(|job| {
            matches!(
                job,
                JobPayload::Notify { template, client_id, .. }
                    if template == templates::AUTORENEW_UPCOMING && *client_id == client
            )
        })
        .collect();
    assert_eq!(reminders.len(), 1);
    let handler = client_letters::handler_for(&server);
    assert_eq!(
        handler.handle(&services, &reminders[0], 1).await,
        JobResult::Done
    );
    let message = last_text(&server).await;
    assert!(
        message.starts_with("Проверка Тест &amp; VPN | ") && !message.contains('{'),
        "{message}"
    );
    conn.subscriptions()
        .set_autorenew(sub, AutoRenewState::default())
        .await
        .unwrap();
    drop(conn);
    let count = server.received_requests().await.unwrap().len();
    assert_eq!(
        handler.handle(&services, &reminders[0], 2).await,
        JobResult::Done
    );
    assert_eq!(server.received_requests().await.unwrap().len(), count);
    db.cleanup().await;
}

#[test]
fn старые_задания_без_тарифа_и_тексты_по_умолчанию_как_раньше() {
    let old = json!({
        "subscription_id": 7,
        "expire_at": "2027-02-18T14:00:00Z",
        "amount": {"minor": 69900, "currency": "RUB"},
        "balance": {"minor": 30000, "currency": "RUB"},
        "missing": {"minor": 39900, "currency": "RUB"},
        "balance_off": false
    });
    let standard = Content::default();
    assert_eq!(
        show(&standard, templates::AUTORENEW_REMINDER, &old).replace('\u{a0}', " "),
        "Не получилось продлить подписку: не хватает 399 ₽. Пополните баланс — продлим автоматически."
    );
    let renewed =
        json!({"order_kind": "renewal", "tariff": "Стандарт", "expire_at": "2027-02-18T14:00:00Z"});
    let before = show(&standard, templates::ORDER_FULFILLED, &renewed);
    let mut charged = renewed.clone();
    charged["autorenew"] = json!(true);
    charged["from_balance"] = json!(true);
    charged["amount"] = json!({"minor": 69900, "currency": "RUB"});
    charged["balance"] = json!({"minor": 100, "currency": "RUB"});
    assert_eq!(
        show(&standard, templates::ORDER_FULFILLED, &charged),
        before
    );
    let mut cfg = ContentConfig::default();
    cfg.texts.insert(
        "notify.autorenew_failed".into(),
        "{tariff}: не хватает {missing}".into(),
    );
    let own = Content::new(cfg);
    assert_eq!(
        show(&own, templates::AUTORENEW_REMINDER, &old).replace('\u{a0}', " "),
        "Подписка: не хватает 399 ₽"
    );
}

#[test]
fn напоминание_говорит_до_какого_часа_пополнить_чтобы_остаток_не_сгорел() {
    let base = json!({
        "subscription_id": 7,
        "expire_at": "2027-02-18T14:00:00Z",
        "amount": {"minor": 29900, "currency": "RUB"},
        "balance": {"minor": 10000, "currency": "RUB"},
        "missing": {"minor": 19900, "currency": "RUB"},
        "balance_off": false
    });
    let mut burning = base.clone();
    burning["burn_at"] = json!("2027-02-18T15:00:00Z");
    burning["leftover_bytes"] = json!(60u64 << 30);
    let standard = Content::default();
    let plain = show(&standard, templates::AUTORENEW_REMINDER, &base).replace('\u{a0}', " ");
    assert_eq!(
        show(&standard, templates::AUTORENEW_REMINDER, &burning).replace('\u{a0}', " "),
        format!(
            "{plain}\n\nПополните баланс до 18 февраля 2027 в 15:00 (UTC), иначе остаток трафика 60 ГБ сгорит."
        )
    );
    let mut spent = burning.clone();
    spent["leftover_bytes"] = json!(0);
    assert_eq!(
        show(&standard, templates::AUTORENEW_REMINDER, &spent).replace('\u{a0}', " "),
        plain
    );
    let mut manual = burning.clone();
    manual["balance_off"] = json!(true);
    let manual_text =
        show(&standard, templates::AUTORENEW_REMINDER, &manual).replace('\u{a0}', " ");
    assert!(
        manual_text.ends_with("\n\nОплатите продление до 18 февраля 2027 в 15:00 (UTC), иначе остаток трафика 60 ГБ сгорит."),
        "{manual_text}"
    );
    let en = sn_services::bot_content::BotContent::default().in_locale(Locale::En);
    let english = sn_domain::lang::sync_scope(Locale::En, || {
        show(&en.content, templates::AUTORENEW_REMINDER, &burning).replace('\u{a0}', " ")
    });
    assert!(
        english.ends_with("\n\nTop up by February 18, 2027 at 15:00 (UTC), or your 60 GB of unused traffic will expire."),
        "{english}"
    );
    let mut cfg = ContentConfig::default();
    cfg.texts.insert(
        "notify.autorenew_burn".into(),
        "Успейте до {date}: {traffic}".into(),
    );
    let own = Content::new(cfg);
    assert!(
        show(&own, templates::AUTORENEW_REMINDER, &burning)
            .replace('\u{a0}', " ")
            .ends_with("\n\nУспейте до 18 февраля 2027 в 15:00 (UTC): 60 ГБ")
    );
    let utc = FixedOffset::east_opt(0).unwrap();
    let (letter, values) =
        crate::notify::letter_of(templates::AUTORENEW_REMINDER, &burning, utc).unwrap();
    assert_eq!(letter, sn_domain::mail_letters::LetterId::RenewalShort);
    let spaced = |value: Option<&str>| value.map(|v| v.replace('\u{a0}', " "));
    assert_eq!(
        spaced(values.get("until")).as_deref(),
        Some("18 февраля 2027 в 15:00 (UTC)")
    );
    assert_eq!(spaced(values.get("traffic")).as_deref(), Some("60 ГБ"));
    let (letter, values) =
        crate::notify::letter_of(templates::AUTORENEW_REMINDER, &manual, utc).unwrap();
    assert_eq!(letter, sn_domain::mail_letters::LetterId::RenewalManual);
    assert_eq!(spaced(values.get("traffic")).as_deref(), Some("60 ГБ"));
    let (_, values) = crate::notify::letter_of(templates::AUTORENEW_REMINDER, &base, utc).unwrap();
    assert_eq!(values.get("until"), None);
    assert_eq!(values.get("traffic"), None);
}
