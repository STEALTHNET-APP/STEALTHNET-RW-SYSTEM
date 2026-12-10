use super::auto::{self, Localized, RuleDraft, Trigger};
use super::auto_promo::{self, RulePromo};
use super::auto_promo_tests::{
    exec, lapse, now_of, paid_order, plain_draft, queue, quiet, rule_draft, send, settle, states,
};
use super::tests::{
    FakeMail, FakeSender, admin, code, context_with, fast, fast_mail, json_of, mail_client, owner,
    spawn_engine, spawn_mail, tg_client,
};
use super::*;
use crate::catalog::promo::{self, PromoError, PromoKind, PromoRejection, Purpose};
use crate::registry::ModuleRegistry;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_domain::access::{AdminRole, ClientChannel, ClientPrincipal};
use sn_domain::ids::TariffId;
use sn_domain::money::{Currency, Money};
use sn_domain::pricing::AdjustmentKind;
use sn_domain::settings::keys;
use sn_store::Store;
use sn_store::testing::test_store;
use tower::ServiceExt;

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
struct Code {
    code: String,
    kind: String,
    percent: Option<i32>,
    amount_minor: Option<i64>,
    currency: Option<String>,
    until: DateTime<Utc>,
}

impl Code {
    fn value(&self) -> (&str, Option<i32>, Option<i64>, Option<&str>) {
        (
            &self.kind,
            self.percent,
            self.amount_minor,
            self.currency.as_deref(),
        )
    }

    fn until(&self, ctx: &ModuleContext, locale: sn_domain::client::Locale) -> String {
        sn_domain::promotion::until_text(
            self.until,
            ctx.core.core_settings().remna_offset(),
            locale,
            Utc::now(),
        )
    }
}

fn rub(units: i64) -> Money {
    Money::new(units * 100, Currency::Rub)
}

fn usd(cents: i64) -> Money {
    Money::new(cents, Currency::Usd)
}

fn sum(amount: Money) -> Option<RulePromo> {
    Some(RulePromo {
        amount: Some(amount),
        ..RulePromo::default()
    })
}

fn sum_draft(channel: Channel, amount: Money) -> RuleDraft {
    RuleDraft {
        text: "Скидка {discount}: {promo}".into(),
        promo: sum(amount),
        ..rule_draft(Trigger::Lapsed, 30, channel)
    }
}

async fn setting(store: &Store, key: &str, value: serde_json::Value) {
    let mut conn = store.conn().await.unwrap();
    conn.settings().set(key, &value, None).await.unwrap();
}

async fn currency(store: &Store, currency: Currency) {
    setting(store, keys::CURRENCY, serde_json::json!(currency)).await;
}

async fn codes(store: &Store, client: ClientId) -> Vec<Code> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_as(
        "SELECT code, kind, percent, amount_minor, currency, valid_until AS until \
         FROM promo_codes WHERE owner_client_id = $1 ORDER BY id",
    )
    .bind(client.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn only(store: &Store, client: ClientId) -> Code {
    let mut found = codes(store, client).await;
    assert_eq!(found.len(), 1, "у клиента {} коды {found:?}", client.0);
    found.remove(0)
}

async fn all_codes(store: &Store) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar("SELECT count(*) FROM promo_codes")
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn reserved(store: &Store, client: ClientId) -> (i16, Option<i64>, Option<String>) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_as(
        "SELECT percent, amount_minor, currency FROM auto_broadcast_codes WHERE client_id = $1",
    )
    .bind(client.0)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

async fn mine(ctx: &ModuleContext, client: ClientId) -> serde_json::Value {
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    let answer = registry
        .client_router(ctx.clone())
        .oneshot(
            Request::builder()
                .uri("/promo/mine")
                .extension(ClientPrincipal {
                    client_id: client,
                    channel: ClientChannel::Cabinet,
                    full_access: true,
                    session_id: Some(1),
                })
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    json_of(answer).await["found"].clone()
}

fn paying(currency: Currency) -> Purpose {
    Purpose::Checkout {
        tariff: TariffId(1),
        currency,
    }
}

async fn both_lanes(
    ctx: &ModuleContext,
    store: &Store,
    sender: &Arc<FakeSender>,
    mail: &Arc<FakeMail>,
) {
    let bot = spawn_engine(ctx, sender, fast());
    let letters = spawn_mail(ctx, mail, fast_mail());
    settle(store).await;
    bot.stop().await;
    letters.stop().await;
}

#[tokio::test]
async fn скидка_суммой_уходит_в_бот_и_на_почту_на_двух_языках() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(sender.clone()), Some(mail.clone()));
    currency(store, Currency::Rub).await;
    setting(
        store,
        keys::LANGUAGES,
        serde_json::json!({ "english": true, "default": "ru" }),
    )
    .await;
    let now = now_of(store).await;
    let russian = mail_client(store, Some(9001), Some("ru@example.com")).await;
    let english = mail_client(store, Some(9002), Some("en@example.com")).await;
    exec(
        store,
        "UPDATE clients SET locale = 'en' WHERE id = $1",
        english.0,
    )
    .await;
    lapse(store, russian, 30, now).await;
    lapse(store, english, 30, now).await;
    let mut draft = sum_draft(Channel::Both, rub(1_500));
    draft.en = Some(Localized {
        subject: Some("{discount} off".into()),
        text: "Come back".into(),
        buttons: Vec::new(),
    });
    create_rule(&ctx, &draft, None).await.unwrap();
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 2);
    assert_eq!(
        reserved(store, russian).await,
        (20, Some(150_000), Some("RUB".into()))
    );
    both_lanes(&ctx, store, &sender, &mail).await;

    let code = only(store, russian).await;
    assert!(code.code.starts_with("SALE-"), "{code:?}");
    assert_eq!(code.value(), ("fixed", None, Some(150_000), Some("RUB")));
    let until = code.until(&ctx, sn_domain::client::Locale::Ru);
    let sent = sender.sent();
    let shown = sent.iter().find(|s| s.chat == 9001).unwrap();
    assert_eq!(
        shown.html,
        format!("Скидка 1\u{a0}500\u{a0}₽: <code>{}</code>", code.code)
    );
    let mailed = mail.mailed();
    let letter = mailed.iter().find(|m| m.to == "ru@example.com").unwrap();
    assert_eq!(letter.subject, format!("Скидка 1\u{a0}500\u{a0}₽ {until}"));
    assert!(letter.html.contains(&code.code) && letter.text.contains(&code.code));
    assert!(letter.text.contains("1\u{a0}500\u{a0}₽"), "{}", letter.text);

    let own = only(store, english).await;
    assert_ne!(own.code, code.code);
    let until = own.until(&ctx, sn_domain::client::Locale::En);
    let shown = sent.iter().find(|s| s.chat == 9002).unwrap();
    assert_eq!(
        shown.html,
        format!(
            "Come back\n\nYour promo code: <code>{}</code> — ₽1,500 off, valid {until}.",
            own.code
        )
    );
    let letter = mailed.iter().find(|m| m.to == "en@example.com").unwrap();
    assert_eq!(letter.subject, "₽1,500 off");
    assert!(letter.text.contains("₽1,500 off, valid"), "{}", letter.text);

    let found = mine(&ctx, russian).await;
    assert_eq!(
        found,
        serde_json::json!({
            "code": code.code,
            "label": format!("Промокод {}, −1\u{a0}500\u{a0}₽", code.code),
            "discount": true,
            "type": "fixed",
            "amount": { "minor": 150_000, "currency": "RUB" },
        })
    );
    let taken = promo::check(&ctx, russian, &code.code, paying(Currency::Rub))
        .await
        .unwrap();
    assert_eq!(taken.kind, PromoKind::Fixed { amount: rub(1_500) });
    assert_eq!(
        taken.adjustment().unwrap().kind,
        AdjustmentKind::Capped {
            amount: rub(1_500),
            percent: 90
        }
    );
    let refused = promo::check(&ctx, english, &code.code, paying(Currency::Rub))
        .await
        .unwrap_err();
    assert!(
        matches!(refused, PromoError::Rejected(PromoRejection::Personal)),
        "{refused:?}"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn скидка_суммой_без_подстановки_встаёт_в_конец() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let client = tg_client(store, 9101).await;
    lapse(store, client, 30, now).await;
    let draft = RuleDraft {
        text: "Возвращайтесь".into(),
        ..sum_draft(Channel::Bot, usd(500))
    };
    create_rule(&ctx, &draft, None).await.unwrap();
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    let code = only(store, client).await;
    assert_eq!(code.value(), ("fixed", None, Some(500), Some("USD")));
    assert_eq!(
        sender.sent()[0].html,
        format!(
            "Возвращайтесь\n\nВаш промокод: <code>{}</code> — скидка $5, действует {}.",
            code.code,
            code.until(&ctx, sn_domain::client::Locale::Ru)
        )
    );
    db.cleanup().await;
}

#[tokio::test]
async fn сумма_скидки_сохраняется_и_проверяется() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    currency(store, Currency::Rub).await;
    let draft = sum_draft(Channel::Bot, rub(100));
    let rule = create_rule(&ctx, &draft, None).await.unwrap();
    assert_eq!(rule.promo, sum(rub(100)));
    let stored = serde_json::json!({
        "percent": 20, "amount": { "minor": 10_000, "currency": "RUB" }, "days": 7, "repeat_days": 90
    });
    assert_eq!(serde_json::to_value(&rule).unwrap()["promo"], stored);
    let items = auto::rules(&ctx).await.unwrap();
    assert_eq!(serde_json::to_value(&items).unwrap()[0]["promo"], stored);
    let noted: serde_json::Value = {
        let mut conn = store.conn().await.unwrap();
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'broadcast.auto_created'")
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(noted["promo_amount"], "100\u{a0}₽");
    assert!(noted["promo_percent"].is_null());

    let percents = RuleDraft {
        promo: Some(RulePromo {
            percent: 35,
            ..RulePromo::default()
        }),
        ..draft.clone()
    };
    let saved = update_rule(&ctx, rule.id, &percents, None).await.unwrap();
    assert_eq!(saved.promo, percents.promo);
    assert_eq!(
        serde_json::to_value(&saved).unwrap()["promo"],
        serde_json::json!({ "percent": 35, "days": 7, "repeat_days": 90 })
    );
    let left: i64 = {
        let mut conn = store.conn().await.unwrap();
        sqlx::query_scalar(
            "SELECT count(*) FROM auto_broadcast_promos WHERE amount_minor IS NOT NULL OR currency IS NOT NULL",
        )
        .fetch_one(conn.conn())
        .await
        .unwrap()
    };
    assert_eq!(left, 0);

    for amount in [
        rub(0),
        rub(-100),
        rub(1_000_001),
        Money::new(10_050, Currency::Rub),
        Money::new(i64::MAX, Currency::Rub),
    ] {
        let wrong = RuleDraft {
            promo: sum(amount),
            ..draft.clone()
        };
        let err = update_rule(&ctx, rule.id, &wrong, None).await.unwrap_err();
        assert!(err.to_string().contains("Промокод: "), "{err}");
        assert_eq!(code(err), "broadcast.invalid", "{amount:?}");
    }
    for amount in [rub(1), rub(1_000_000)] {
        let right = RuleDraft {
            promo: sum(amount),
            ..draft.clone()
        };
        let saved = update_rule(&ctx, rule.id, &right, None).await.unwrap();
        assert_eq!(saved.promo, sum(amount));
    }
    let foreign = RuleDraft {
        promo: sum(usd(500)),
        ..draft.clone()
    };
    let err = update_rule(&ctx, rule.id, &foreign, None)
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "Скидка в правиле — $5, а валюта сервиса теперь рубли. Укажите сумму заново"
    );
    assert_eq!(code(err), "broadcast.promo_currency");
    let options = {
        let mut conn = store.conn().await.unwrap();
        auto::options(&mut conn).await.unwrap()
    };
    assert_eq!(options.promo.currency, Currency::Rub);
    assert_eq!(options.promo.start, RulePromo::default());
    db.cleanup().await;
}

#[test]
fn прежний_вид_настроек_промокода_читается_и_пишется_так_же() {
    let old = r#"{"percent":30,"days":5,"repeat_days":60}"#;
    let promo: RulePromo = serde_json::from_str(old).unwrap();
    assert_eq!(promo.amount, None);
    assert_eq!(serde_json::to_string(&promo).unwrap(), old);
    let stored: RulePromo = serde_json::from_value(serde_json::json!({
        "rule_id": 7, "percent": 30, "days": 5, "repeat_days": 60,
        "amount_minor": null, "currency": null, "amount": null
    }))
    .unwrap();
    assert_eq!(stored, promo);
}

#[tokio::test]
async fn после_смены_валюты_правило_на_сумму_ждёт_и_пишет_почему() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    currency(store, Currency::Rub).await;
    let now = now_of(store).await;
    let first = tg_client(store, 9201).await;
    let second = tg_client(store, 9202).await;
    lapse(store, first, 30, now).await;
    lapse(store, second, 30, now).await;
    let draft = sum_draft(Channel::Bot, rub(100));
    let rule = create_rule(&ctx, &draft, None).await.unwrap();
    let parked = create_rule(
        &ctx,
        &RuleDraft {
            enabled: false,
            trigger: Trigger::NoSubscription,
            ..draft.clone()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 2);

    currency(store, Currency::Usd).await;
    let third = tg_client(store, 9203).await;
    lapse(store, third, 30, now).await;
    let gone = tg_client(store, 9204).await;
    lapse(store, gone, 90, now).await;
    let percent = create_rule(&ctx, &rule_draft(Trigger::Idle, 14, Channel::Bot), None)
        .await
        .unwrap();
    let idle = tg_client(store, 9205).await;
    quiet(store, idle, 14, now).await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 1);
    assert_eq!(
        auto::rule(&ctx, rule.id).await.unwrap().notice.as_deref(),
        Some(
            "Скидка в правиле — 100\u{a0}₽, а валюта сервиса теперь доллары. \
             Пока в правиле не укажут сумму заново, оно не срабатывает"
        )
    );
    assert_eq!(auto::rule(&ctx, percent.id).await.unwrap().notice, None);
    for attempt in [
        switch_rule(&ctx, parked.id, true, None).await,
        start_catch_up(&ctx, rule.id, 10, None).await,
        update_rule(&ctx, rule.id, &draft, None).await,
    ] {
        let err = attempt.unwrap_err();
        assert!(err.to_string().contains("Укажите сумму заново"), "{err}");
        assert_eq!(code(err), "broadcast.promo_currency");
    }
    let broadcast: i64 = {
        let mut conn = store.conn().await.unwrap();
        sqlx::query_scalar("SELECT id FROM broadcasts WHERE rule_id = $1")
            .bind(rule.id)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(
        auto_promo::offer(&ctx, Lane::Bot, broadcast, first)
            .await
            .unwrap(),
        auto_promo::Offer::Hold
    );
    let engine = spawn_engine(&ctx, &sender, fast());
    tokio::time::sleep(Duration::from_millis(500)).await;
    engine.stop().await;
    assert_eq!(sender.chats(), vec![9205], "ждёт только правило на сумму");
    assert_eq!(all_codes(store).await, 1);
    assert_eq!(only(store, idle).await.value().0, "percent");
    let pending: Vec<i64> = queue(store)
        .await
        .into_iter()
        .filter(|(_, _, state, _)| state == "pending")
        .map(|(client, ..)| client)
        .collect();
    assert_eq!(pending, vec![first.0, second.0]);

    currency(store, Currency::Rub).await;
    exec(
        store,
        "UPDATE broadcast_recipients SET not_before = NULL WHERE client_id = $1",
        first.0,
    )
    .await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 1);
    assert_eq!(auto::rule(&ctx, rule.id).await.unwrap().notice, None);
    send(&ctx, store, &sender).await;
    for client in [first, second, third] {
        assert_eq!(
            only(store, client).await.value(),
            ("fixed", None, Some(10_000), Some("RUB"))
        );
    }
    assert!(codes(store, gone).await.is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn после_смены_валюты_очередь_уходит_с_новой_суммой() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    currency(store, Currency::Rub).await;
    let now = now_of(store).await;
    let waiting = tg_client(store, 9301).await;
    lapse(store, waiting, 30, now).await;
    let rule = create_rule(&ctx, &sum_draft(Channel::Bot, rub(100)), None)
        .await
        .unwrap();
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 1);
    currency(store, Currency::Usd).await;
    let saved = update_rule(&ctx, rule.id, &sum_draft(Channel::Bot, usd(150)), None)
        .await
        .unwrap();
    assert_eq!(saved.promo, sum(usd(150)));
    let later = tg_client(store, 9302).await;
    lapse(store, later, 30, now).await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 1);
    send(&ctx, store, &sender).await;
    assert_eq!(sender.chats(), vec![9301, 9302]);
    for client in [waiting, later] {
        let code = only(store, client).await;
        assert_eq!(code.value(), ("fixed", None, Some(150), Some("USD")));
        assert_eq!(
            reserved(store, client).await,
            (20, Some(150), Some("USD".into()))
        );
        let shown = format!("Скидка $1.50: <code>{}</code>", code.code);
        assert!(sender.sent().iter().any(|s| s.html == shown), "{shown}");
        assert!(mine(&ctx, client).await["code"].is_string());
    }
    currency(store, Currency::Rub).await;
    assert!(mine(&ctx, waiting).await.is_null());
    let code = only(store, waiting).await;
    let refused = promo::check(&ctx, waiting, &code.code, paying(Currency::Rub))
        .await
        .unwrap_err();
    assert!(
        matches!(refused, PromoError::Rejected(PromoRejection::WrongCurrency)),
        "{refused:?}"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn выданный_в_прежней_валюте_код_второй_раз_не_отправляется() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(sender.clone()), Some(mail.clone()));
    currency(store, Currency::Rub).await;
    let now = now_of(store).await;
    let told = mail_client(store, Some(9401), Some("told@example.com")).await;
    lapse(store, told, 30, now).await;
    let mut draft = sum_draft(Channel::Both, rub(100));
    let rule = create_rule(&ctx, &draft, None).await.unwrap();
    auto::check(&ctx, now).await.unwrap();
    let broadcast: i64 = {
        let mut conn = store.conn().await.unwrap();
        sqlx::query_scalar("SELECT id FROM broadcasts WHERE rule_id = $1")
            .bind(rule.id)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    let offered = auto_promo::offer(&ctx, Lane::Bot, broadcast, told)
        .await
        .unwrap();
    assert!(matches!(offered, auto_promo::Offer::Code(_)));
    exec(
        store,
        "UPDATE broadcast_recipients SET state = 'sent', done_at = now() WHERE client_id = $1 AND channel = 'bot'",
        told.0,
    )
    .await;

    currency(store, Currency::Usd).await;
    let untold = mail_client(store, Some(9402), Some("untold@example.com")).await;
    lapse(store, untold, 30, now).await;
    draft.promo = Some(RulePromo {
        percent: 35,
        ..RulePromo::default()
    });
    update_rule(&ctx, rule.id, &draft, None).await.unwrap();
    auto::check(&ctx, now).await.unwrap();
    both_lanes(&ctx, store, &sender, &mail).await;
    assert_eq!(sender.chats(), vec![9402]);
    let letters: Vec<String> = mail.mailed().into_iter().map(|m| m.to).collect();
    assert_eq!(letters, vec!["untold@example.com".to_string()]);
    let reason = queue(store)
        .await
        .into_iter()
        .find(|(client, channel, ..)| *client == told.0 && channel == "email")
        .unwrap();
    assert_eq!(
        (reason.2.as_str(), reason.3.as_deref()),
        ("skipped", Some("Промокод выдан в прежней валюте сервиса"))
    );
    assert_eq!(codes(store, told).await.len(), 1);
    db.cleanup().await;
}

#[tokio::test]
async fn сумму_в_чужой_валюте_заменяет_процент_из_правила() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(sender.clone()), Some(mail.clone()));
    currency(store, Currency::Rub).await;
    let now = now_of(store).await;
    let client = mail_client(store, Some(9501), Some("client@example.com")).await;
    lapse(store, client, 30, now).await;
    let bought = mail_client(store, Some(9502), Some("bought@example.com")).await;
    lapse(store, bought, 30, now).await;
    let mut draft = sum_draft(Channel::Both, rub(100));
    let rule = create_rule(&ctx, &draft, None).await.unwrap();
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 2);
    paid_order(store, bought, now_of(store).await).await;
    currency(store, Currency::Usd).await;
    draft.promo = Some(RulePromo {
        percent: 35,
        ..RulePromo::default()
    });
    update_rule(&ctx, rule.id, &draft, None).await.unwrap();
    both_lanes(&ctx, store, &sender, &mail).await;
    let code = only(store, client).await;
    assert_eq!(code.value(), ("percent", Some(35), None, None));
    assert_eq!(reserved(store, client).await, (35, None, None));
    assert_eq!(
        sender.sent()[0].html,
        format!("Скидка 35%: <code>{}</code>", code.code)
    );
    let letters = mail.mailed();
    assert_eq!(letters.len(), 1);
    assert!(letters[0].subject.starts_with("Скидка 35% "));
    assert!(codes(store, bought).await.is_empty());
    auto::check(&ctx, now).await.unwrap();
    assert_eq!(
        states(store).await,
        vec![
            (client.0, "sent".to_string()),
            (bought.0, "dropped".to_string())
        ]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn проверка_на_себе_показывает_сумму() {
    let Some(db) = test_store().await else {
        return;
    };
    owner(&db).await;
    let store = &db.store;
    let sender = FakeSender::new();
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(sender.clone()), Some(mail.clone()));
    currency(store, Currency::Rub).await;
    let me = tg_client(store, 9601).await;
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.admin_router(ctx.clone());
    let call = async |uri: &str, body: serde_json::Value| {
        router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/broadcast{uri}"))
                    .extension(admin(AdminRole::Admin))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
    };
    let promo = serde_json::json!({
        "percent": 20, "amount": { "minor": 10_000, "currency": "RUB" }, "days": 5
    });
    for (text, locale) in [
        ("Скидка **{discount}**: {promo}", "ru"),
        ("Come back", "en"),
    ] {
        let answer = call(
            "/test",
            serde_json::json!({
                "client_id": me.0, "text": text, "promo": promo, "locale": locale
            }),
        )
        .await;
        assert_eq!(answer.status(), StatusCode::OK, "{text}");
    }
    let texts: Vec<String> = sender.sent().into_iter().map(|s| s.html).collect();
    assert!(
        texts[0].contains("100\u{a0}₽") && texts[0].contains("<code>SALE-ПРИМЕР</code>"),
        "{}",
        texts[0]
    );
    assert!(
        texts[1].starts_with("Come back\n\nYour promo code: <code>SALE-EXAMPLE</code> — ₽100 off"),
        "{}",
        texts[1]
    );
    let letter = json_of(
        call(
            "/letter",
            serde_json::json!({
                "subject": "Скидка {discount}", "text": "Держите {promo}", "promo": promo
            }),
        )
        .await,
    )
    .await
    .to_string();
    assert!(
        letter.replace('\u{a0}', " ").contains("Скидка 100 ₽") && letter.contains("SALE-ПРИМЕР"),
        "{letter}"
    );
    let wrong = call(
        "/test",
        serde_json::json!({
            "client_id": me.0, "text": "Привет", "promo": { "amount": { "minor": 0, "currency": "RUB" } }
        }),
    )
    .await;
    assert_eq!(wrong.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(all_codes(store).await, 0);
    assert!(states(store).await.is_empty());
    let plain = create_rule(&ctx, &plain_draft(Trigger::Lapsed, 30), None)
        .await
        .unwrap();
    assert_eq!(plain.promo, None);
    db.cleanup().await;
}
