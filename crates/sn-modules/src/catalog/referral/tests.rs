use super::*;
use crate::catalog::testing::{TestCore, client, context, order, paid_payment, pooled, usd};
use sn_domain::ids::{PeriodId, TariffId};
use sn_domain::ledger::NewLedgerEntry;
use sn_domain::money::PayCurrency;
use sn_domain::order::{OrderKind, PurchaseIntent};
use sn_domain::paging::PageRequest;
use sn_domain::pricing::{Quote, QuoteLine, QuoteLineKind};
use sn_store::Store;
use sn_store::testing::test_store;

fn quote(total: Money) -> Quote {
    Quote {
        currency: total.currency,
        lines: vec![QuoteLine {
            kind: QuoteLineKind::Period {
                tariff_id: TariffId(1),
                period_id: PeriodId(1),
                days: 30,
                months: 1,
            },
            label: "Стандарт · 30 дней".into(),
            amount: total,
            stars: None,
        }],
        subtotal: total,
        discount: Money::zero(total.currency),
        total,
        stars: None,
        days: 30,
        extra_devices: 0,
    }
}

async fn pay(
    store: &Store,
    payer: ClientId,
    provider: &str,
    amount: Amount,
) -> (PaymentId, DomainEvent) {
    let total = amount.as_money().unwrap_or(usd(0));
    let created = order(
        store,
        payer,
        OrderKind::New,
        PurchaseIntent::Subscription {
            tariff_id: TariffId(1),
            period_id: PeriodId(1),
            extra_devices: 0,
            target: None,
        },
        quote(total),
    )
    .await;
    let payment = paid_payment(store, created.id, payer, provider, amount).await;
    let event = DomainEvent::PaymentPaid {
        payment_id: payment.id,
        order_id: created.id,
        client_id: payer,
        order_kind: OrderKind::New,
        amount,
        provider: payment.provider.clone(),
        item: None,
    };
    (payment.id, event)
}

async fn referral_balance(store: &Store, client_id: ClientId) -> Money {
    let mut conn = store.conn().await.unwrap();
    conn.ledger()
        .balance(client_id, Wallet::Referral, Currency::Usd)
        .await
        .unwrap()
}

async fn invite(ctx: &ModuleContext, referrer: ClientId, invited: ClientId) {
    let code = {
        let mut conn = ctx.store.conn().await.unwrap();
        ensure_code(&mut conn, referrer).await.unwrap()
    };
    ReferralModule
        .on_event(
            ctx,
            &DomainEvent::ClientRegistered {
                client_id: invited,
                source: sn_domain::client::RegistrationSource::Bot,
                start_param: Some(format!("s_tiktok__ref_{}", code.to_lowercase())),
            },
        )
        .await
        .unwrap();
}

#[test]
fn реквизиты_проверяются_по_выбранной_проверке() {
    assert!(luhn("4111111111111111"));
    assert!(!luhn("4111111111111112"));
    assert_eq!(
        DetailsCheck::Card
            .normalize("4111 1111-1111 1111")
            .as_deref(),
        Some("4111111111111111")
    );
    assert_eq!(DetailsCheck::Card.normalize("4111 1111 1111 1112"), None);
    assert_eq!(DetailsCheck::Card.normalize("4111 1111"), None);
    assert_eq!(
        DetailsCheck::Phone
            .normalize("  +7 900  123-45-67,\nТ-Банк ")
            .as_deref(),
        Some("+7 900 123-45-67, Т-Банк")
    );
    assert_eq!(DetailsCheck::Phone.normalize("Т-Банк"), None);
    assert_eq!(DetailsCheck::Phone.normalize("+7 900 12"), None);
    assert_eq!(
        DetailsCheck::Trc20
            .normalize(" TJRyWwFs9wTFGZg3JbrVriFbNfCug5tDeC ")
            .as_deref(),
        Some("TJRyWwFs9wTFGZg3JbrVriFbNfCug5tDeC")
    );
    assert_eq!(DetailsCheck::Trc20.normalize("0x1234"), None);
    assert_eq!(
        DetailsCheck::Trc20.normalize("TJRyWwFs9wTFGZg3JbrVriFbNfCug5tDe0"),
        None
    );
    assert_eq!(
        DetailsCheck::Text
            .normalize("  me@example.com \n PayPal ")
            .as_deref(),
        Some("me@example.com PayPal")
    );
    assert_eq!(DetailsCheck::Text.normalize("   "), None);
    assert_eq!(
        DetailsCheck::Text.normalize(&"я".repeat(DETAILS_MAX)),
        Some("я".repeat(DETAILS_MAX))
    );
    assert_eq!(
        DetailsCheck::Text.normalize(&"я".repeat(DETAILS_MAX + 1)),
        None
    );
    for check in DetailsCheck::ALL {
        assert_eq!(DetailsCheck::parse(check.as_str()), Some(check));
    }
    assert_eq!(DetailsCheck::parse("iban"), None);
}

#[test]
fn настройки_рефералов_по_умолчанию_и_с_проверкой() {
    let defaults = ReferralSettings::parse(&ModuleConfig::default(), Currency::Usd).unwrap();
    assert_eq!(defaults.levels, [30, 10, 10]);
    assert_eq!(defaults.withdraw_min, None);
    assert!(defaults.withdrawals);
    let custom = ModuleConfig::from_value(&serde_json::json!({
        "level1_percent": "20", "level2_percent": 0, "level3_percent": "", "withdraw_min": "10.50",
        "withdrawals": false
    }));
    let parsed = ReferralSettings::parse(&custom, Currency::Usd).unwrap();
    assert_eq!(parsed.levels, [20, 0, 10]);
    assert_eq!(parsed.withdraw_min, Some(usd(1050)));
    assert!(!parsed.withdrawals);
    let greedy = ModuleConfig::from_value(&serde_json::json!({"level1_percent": 90}));
    assert!(ReferralModule.validate_config(&greedy).is_err());
    let broken = ModuleConfig::from_value(&serde_json::json!({"level2_percent": "много"}));
    assert!(ReferralSettings::parse(&broken, Currency::Usd).is_err());
}

#[test]
fn код_и_ссылка_приглашения() {
    let code = generate_code();
    assert_eq!(code.len(), 8);
    assert!(code.bytes().all(|b| CODE_ALPHABET.contains(&b)));
    assert_eq!(
        invite_link("@stealth_bot", "AB12CD34"),
        "https://t.me/stealth_bot?start=ref_AB12CD34"
    );
}

#[test]
fn начисление_только_с_внешних_оплат_в_валюте() {
    assert!(earns_referral(
        &ProviderId::from("cryptopay"),
        Amount::new(699, PayCurrency::Usd)
    ));
    assert!(!earns_referral(
        &ProviderId::from(providers::BALANCE),
        Amount::new(699, PayCurrency::Usd)
    ));
    assert!(!earns_referral(
        &ProviderId::from(providers::STARS),
        Amount::new(350, PayCurrency::Xtr)
    ));
    assert!(!earns_referral(
        &ProviderId::from(providers::MANUAL),
        Amount::new(699, PayCurrency::Usd)
    ));
}

#[test]
fn сторно_пропорционально_возврату() {
    assert_eq!(reversal_for(210, 699, 699, Currency::Usd), 210);
    assert_eq!(reversal_for(210, 699, 300, Currency::Usd), 90);
    assert_eq!(reversal_for(210, 699, 0, Currency::Usd), 0);
    assert_eq!(reversal_for(15_000, 49_900, 10_000, Currency::Rub), 3_000);
    assert_eq!(reversal_for(15_000, 49_900, 99_999, Currency::Rub), 15_000);
}

#[tokio::test]
async fn приглашение_по_ссылке_и_три_уровня_начислений() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let grand = client(&db.store).await;
    let parent = client(&db.store).await;
    let child = client(&db.store).await;
    let buyer = client(&db.store).await;
    invite(&ctx, grand, parent).await;
    invite(&ctx, parent, child).await;
    invite(&ctx, child, buyer).await;
    invite(&ctx, buyer, buyer).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        assert_eq!(
            store::referrer_of(&mut conn, buyer).await.unwrap(),
            Some(child)
        );
        assert_eq!(store::invited_count(&mut conn, child).await.unwrap(), 1);
    }
    let (payment, event) = pay(
        &db.store,
        buyer,
        "cryptopay",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    assert_eq!(referral_balance(&db.store, child).await, usd(300));
    assert_eq!(referral_balance(&db.store, parent).await, usd(100));
    assert_eq!(referral_balance(&db.store, grand).await, usd(100));
    assert_eq!(referral_balance(&db.store, buyer).await, usd(0));
    let mut conn = db.store.conn().await.unwrap();
    let main = conn
        .ledger()
        .balance(child, Wallet::Main, Currency::Usd)
        .await
        .unwrap();
    assert_eq!(main, usd(0));
    assert_eq!(
        store::credits_for_payment(&mut conn, payment)
            .await
            .unwrap()
            .len(),
        3
    );
    drop(conn);
    assert_eq!(
        core.notifications()
            .iter()
            .filter(|(_, n)| n.template == TEMPLATE_CREDIT)
            .count(),
        3
    );
    let (_, balance_paid) = pay(
        &db.store,
        buyer,
        providers::BALANCE,
        Amount::new(500, PayCurrency::Usd),
    )
    .await;
    ReferralModule.on_event(&ctx, &balance_paid).await.unwrap();
    let (_, stars_paid) = pay(
        &db.store,
        buyer,
        providers::STARS,
        Amount::new(350, PayCurrency::Xtr),
    )
    .await;
    ReferralModule.on_event(&ctx, &stars_paid).await.unwrap();
    assert_eq!(referral_balance(&db.store, child).await, usd(300));
    let overview = overview(&ctx, child).await.unwrap();
    assert_eq!(overview.invited, 1);
    assert_eq!(overview.earned, usd(300));
    assert_eq!(overview.balance, usd(300));
    db.cleanup().await;
}

#[tokio::test]
async fn ссылка_приглашения_из_старой_панели_находит_пригласившего() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        store::insert_code(&mut conn, referrer, "REF1A2B3C")
            .await
            .unwrap()
            .unwrap();
    }
    for (param, expected) in [
        ("ref_REF-1A2B3C", Some(referrer)),
        ("ref_REF-1A2B3C_c_vk_winter", Some(referrer)),
        ("ref_REF-1A2B3D", None),
    ] {
        let invited = client(&db.store).await;
        ReferralModule
            .on_event(
                &ctx,
                &DomainEvent::ClientRegistered {
                    client_id: invited,
                    source: sn_domain::client::RegistrationSource::Bot,
                    start_param: Some(param.into()),
                },
            )
            .await
            .unwrap();
        let mut conn = db.store.conn().await.unwrap();
        assert_eq!(
            store::referrer_of(&mut conn, invited).await.unwrap(),
            expected,
            "{param}"
        );
    }
    db.cleanup().await;
}

async fn antibot_on(store: &Store, mode: &str) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO module_states (module, enabled, config) VALUES ('antibot', true, $1) \
         ON CONFLICT (module) DO UPDATE SET enabled = true, config = EXCLUDED.config",
    )
    .bind(serde_json::json!({ "mode": mode }))
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn seen_at(store: &Store, client_id: ClientId, ip: &str) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO client_sessions (client_id, token_hash, channel, ip, expires_at) \
         VALUES ($1, $2, 'cabinet', $3, now() + interval '1 day')",
    )
    .bind(client_id.0)
    .bind(format!("s-{}-{ip}", client_id.0).into_bytes())
    .bind(ip)
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn written_to(store: &Store, client_id: ClientId, email: &str) {
    let mut conn = store.conn().await.unwrap();
    conn.clients()
        .add_identity(
            client_id,
            &sn_domain::client::NewIdentity::new(
                sn_domain::client::IdentityKind::Email,
                email,
                true,
            )
            .unwrap(),
        )
        .await
        .unwrap();
}

async fn credits_of(store: &Store, payment: PaymentId) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar("SELECT count(*) FROM referral_credits WHERE payment_id = $1")
        .bind(payment.0)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn процент_за_самоприглашение_и_за_семью_с_общим_адресом() {
    let Some(db) = test_store().await else {
        return;
    };
    const HOME: &str = "203.0.113.40";
    const AWAY: &str = "198.51.100.5";
    let mut number = 0;
    for mode in ["mark", "confirm", "block"] {
        antibot_on(&db.store, mode).await;
        for (name, ip, hwid, same_mailbox, earned) in [
            ("ничего общего", AWAY, Some("phone-2"), false, 300),
            ("адрес", HOME, Some("phone-2"), false, 300),
            ("адрес, устройство неизвестно", HOME, None, false, 0),
            ("устройство", AWAY, Some("phone-1"), false, 0),
            ("ящик", AWAY, Some("phone-2"), true, 0),
            ("адрес и устройство", HOME, Some("phone-1"), false, 0),
            ("адрес и ящик", HOME, Some("phone-2"), true, 0),
            ("устройство и ящик", AWAY, Some("phone-1"), true, 0),
            ("адрес, устройство и ящик", HOME, Some("phone-1"), true, 0),
        ] {
            number += 1;
            let name = format!("{mode}: {name}");
            let core = TestCore::new(&db.store);
            let ctx = context(&db.store, &core, Currency::Usd);
            let grand = client(&db.store).await;
            let parent = client(&db.store).await;
            let buyer = client(&db.store).await;
            invite(&ctx, grand, parent).await;
            invite(&ctx, parent, buyer).await;
            seen_at(&db.store, parent, HOME).await;
            seen_at(&db.store, buyer, ip).await;
            written_to(&db.store, parent, &format!("some.one{number}@gmail.com")).await;
            let email = if same_mailbox {
                format!("someone{number}+vpn@gmail.com")
            } else {
                format!("another{number}@gmail.com")
            };
            written_to(&db.store, buyer, &email).await;
            {
                let mut devices = core.devices.lock().unwrap();
                devices.push((parent, "phone-1".into()));
                if let Some(hwid) = hwid {
                    devices.push((buyer, hwid.into()));
                }
            }
            let mut paid = 0;
            for minor in [1000, 2000] {
                let (payment, event) = pay(
                    &db.store,
                    buyer,
                    "cryptopay",
                    Amount::new(minor, PayCurrency::Usd),
                )
                .await;
                let mut tasks = Vec::new();
                for _ in 0..6 {
                    let ctx = ctx.clone();
                    let event = event.clone();
                    tasks.push(tokio::spawn(async move {
                        ReferralModule.on_event(&ctx, &event).await
                    }));
                }
                for task in tasks {
                    task.await.unwrap().unwrap();
                }
                ReferralModule.on_event(&ctx, &event).await.unwrap();
                paid += minor;
                assert_eq!(
                    referral_balance(&db.store, parent).await,
                    usd(earned * paid / 1000),
                    "{name}, оплачено {paid}"
                );
                assert_eq!(
                    referral_balance(&db.store, grand).await,
                    usd(paid / 10),
                    "{name}, оплачено {paid}"
                );
                assert_eq!(
                    credits_of(&db.store, payment).await,
                    if earned == 0 { 1 } else { 2 },
                    "{name}, оплачено {paid}"
                );
            }
        }
    }
    db.cleanup().await;
}

#[tokio::test]
async fn без_ответа_remnawave_общий_адрес_бонуса_не_даёт_и_второй_раз_не_начисляется() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    antibot_on(&db.store, "confirm").await;
    let parent = client(&db.store).await;
    let buyer = client(&db.store).await;
    invite(&ctx, parent, buyer).await;
    seen_at(&db.store, parent, "203.0.113.40").await;
    seen_at(&db.store, buyer, "203.0.113.40").await;
    {
        let mut devices = core.devices.lock().unwrap();
        devices.push((parent, "phone-1".into()));
        devices.push((buyer, "phone-2".into()));
    }
    core.devices_down
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let (first, event) = pay(
        &db.store,
        buyer,
        "cryptopay",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    assert_eq!(referral_balance(&db.store, parent).await, usd(0));
    core.devices_down
        .store(false, std::sync::atomic::Ordering::Relaxed);
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    assert_eq!(
        referral_balance(&db.store, parent).await,
        usd(0),
        "решение по оплате не пересматривается"
    );
    assert_eq!(credits_of(&db.store, first).await, 0);
    let (_, event) = pay(
        &db.store,
        buyer,
        "cryptopay",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    assert_eq!(referral_balance(&db.store, parent).await, usd(300));
    db.cleanup().await;
}

#[tokio::test]
async fn возврат_оплаты_сторнирует_начисление_в_пределах_остатка() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    let buyer = client(&db.store).await;
    invite(&ctx, referrer, buyer).await;
    let (payment, event) = pay(
        &db.store,
        buyer,
        "cryptopay",
        Amount::new(2000, PayCurrency::Usd),
    )
    .await;
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    assert_eq!(referral_balance(&db.store, referrer).await, usd(600));
    request_withdrawal(
        &ctx,
        referrer,
        &WithdrawalRequest {
            amount: "5.00".into(),
            method: "card".into(),
            details: "4111 1111 1111 1111".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(referral_balance(&db.store, referrer).await, usd(100));
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.payments()
            .transition(payment, PaymentStatus::Refunded, None, None)
            .await
            .unwrap();
    }
    let refunded = DomainEvent::PaymentRefunded {
        payment_id: payment,
        order_id: sn_domain::ids::OrderId(0),
        client_id: buyer,
        amount: Amount::new(2000, PayCurrency::Usd),
    };
    ReferralModule.on_event(&ctx, &refunded).await.unwrap();
    ReferralModule.on_event(&ctx, &refunded).await.unwrap();
    assert_eq!(referral_balance(&db.store, referrer).await, usd(0));
    {
        let mut conn = db.store.conn().await.unwrap();
        let credit = &store::credits_for_payment(&mut conn, payment)
            .await
            .unwrap()[0];
        assert_eq!(
            (credit.reversal_target_minor, credit.reversed_minor),
            (600, 100)
        );
    }
    {
        let mut tx = db.store.begin().await.unwrap();
        tx.ledger()
            .append(&NewLedgerEntry {
                client_id: referrer,
                wallet: Wallet::Referral,
                amount: usd(700),
                kind: LedgerKind::Contest,
                order_id: None,
                payment_id: None,
                admin_id: None,
                comment: Some("приз".into()),
                idempotency_key: Some("test:contest".into()),
            })
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let report = settle(&ctx, 50).await.unwrap();
    assert_eq!(report.credits, 1);
    assert_eq!(referral_balance(&db.store, referrer).await, usd(200));
    assert_eq!(settle(&ctx, 50).await.unwrap(), SettleReport::default());
    db.cleanup().await;
}

#[tokio::test]
async fn вывод_только_из_реферального_кошелька_с_возвратом_при_отказе() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    let buyer = client(&db.store).await;
    {
        let mut tx = db.store.begin().await.unwrap();
        tx.ledger()
            .append(&NewLedgerEntry {
                client_id: referrer,
                wallet: Wallet::Main,
                amount: usd(10_000),
                kind: LedgerKind::TopUp,
                order_id: None,
                payment_id: None,
                admin_id: None,
                comment: None,
                idempotency_key: Some("test:topup".into()),
            })
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let ask = |amount: &str| WithdrawalRequest {
        amount: amount.into(),
        method: "usdt_trc20".into(),
        details: "TJRyWwFs9wTFGZg3JbrVriFbNfCug5tDeC".into(),
        ..Default::default()
    };
    assert!(matches!(
        request_withdrawal(&ctx, referrer, &ask("1.00")).await,
        Err(ReferralError::Rejected(ReferralRejection::NotEnough { .. }))
    ));
    invite(&ctx, referrer, buyer).await;
    let (_, event) = pay(
        &db.store,
        buyer,
        "heleket",
        Amount::new(5000, PayCurrency::Usd),
    )
    .await;
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    assert_eq!(referral_balance(&db.store, referrer).await, usd(1500));
    assert!(matches!(
        request_withdrawal(&ctx, referrer, &ask("abc")).await,
        Err(ReferralError::Rejected(ReferralRejection::BadAmount))
    ));
    assert!(matches!(
        request_withdrawal(
            &ctx,
            referrer,
            &WithdrawalRequest {
                details: "не адрес".into(),
                ..ask("1.00")
            }
        )
        .await,
        Err(ReferralError::Rejected(ReferralRejection::BadDetails))
    ));
    let first = request_withdrawal(&ctx, referrer, &ask("10.00"))
        .await
        .unwrap();
    assert_eq!(first.status, WithdrawalStatus::Pending);
    assert_eq!(referral_balance(&db.store, referrer).await, usd(500));
    assert!(matches!(
        decide(
            &ctx,
            first.id,
            &Decision::Rejected {
                comment: " ".into()
            },
            None
        )
        .await,
        Err(ReferralError::Rejected(ReferralRejection::NeedComment))
    ));
    let rejected = decide(
        &ctx,
        first.id,
        &Decision::Rejected {
            comment: "Неверный адрес".into(),
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(rejected.status, WithdrawalStatus::Rejected);
    assert_eq!(referral_balance(&db.store, referrer).await, usd(1500));
    assert!(matches!(
        decide(&ctx, first.id, &Decision::Paid { comment: None }, None).await,
        Err(ReferralError::Rejected(ReferralRejection::AlreadyDecided))
    ));
    let second = request_withdrawal(&ctx, referrer, &ask("15.00"))
        .await
        .unwrap();
    let paid = decide(&ctx, second.id, &Decision::Paid { comment: None }, None)
        .await
        .unwrap();
    assert_eq!(paid.status, WithdrawalStatus::Paid);
    assert_eq!(referral_balance(&db.store, referrer).await, usd(0));
    let mut conn = db.store.conn().await.unwrap();
    assert_eq!(
        conn.ledger()
            .balance(referrer, Wallet::Main, Currency::Usd)
            .await
            .unwrap(),
        usd(10_000)
    );
    drop(conn);
    let templates: Vec<String> = core
        .notifications()
        .into_iter()
        .map(|(_, n)| n.template)
        .collect();
    assert!(templates.contains(&TEMPLATE_WITHDRAWAL_REJECTED.to_string()));
    assert!(templates.contains(&TEMPLATE_WITHDRAWAL_PAID.to_string()));
    db.cleanup().await;
}

#[tokio::test]
async fn клиент_отменяет_свою_заявку_и_деньги_возвращаются() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    let stranger = client(&db.store).await;
    let buyer = client(&db.store).await;
    invite(&ctx, referrer, buyer).await;
    let (_, event) = pay(
        &db.store,
        buyer,
        "cryptopay",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    let request = request_withdrawal(
        &ctx,
        referrer,
        &WithdrawalRequest {
            amount: "3".into(),
            method: "sbp".into(),
            details: "+7 900 123-45-67, Т-Банк".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(referral_balance(&db.store, referrer).await, usd(0));
    assert!(matches!(
        cancel_withdrawal(&ctx, stranger, request.id).await,
        Err(ReferralError::Module(ModuleError::NotFound(_)))
    ));
    let canceled = cancel_withdrawal(&ctx, referrer, request.id).await.unwrap();
    assert_eq!(canceled.status, WithdrawalStatus::Canceled);
    assert_eq!(referral_balance(&db.store, referrer).await, usd(300));
    assert_eq!(settle(&ctx, 10).await.unwrap(), SettleReport::default());
    db.cleanup().await;
}

#[tokio::test]
async fn пропущенная_оплата_начисляется_задачей_один_раз() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    let buyer = client(&db.store).await;
    invite(&ctx, referrer, buyer).await;
    let (_, event) = pay(
        &db.store,
        buyer,
        "platega",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
    let report = settle(&ctx, 50).await.unwrap();
    assert_eq!(report.payments, 1);
    assert_eq!(referral_balance(&db.store, referrer).await, usd(300));
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    assert_eq!(settle(&ctx, 50).await.unwrap().payments, 0);
    assert_eq!(referral_balance(&db.store, referrer).await, usd(300));
    db.cleanup().await;
}

#[tokio::test]
async fn покупка_без_регистрации_начисляется_после_входа_и_один_раз() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    let guest = client(&db.store).await;
    let (code, purchase) = {
        let mut conn = db.store.conn().await.unwrap();
        let code = ensure_code(&mut conn, referrer).await.unwrap();
        let purchase = conn
            .guest_purchases()
            .create(guest, &[7; 32], chrono::Utc::now())
            .await
            .unwrap();
        (code, purchase)
    };
    let (_, event) = pay(
        &db.store,
        guest,
        "platega",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    assert_eq!(settle(&ctx, 50).await.unwrap().payments, 0);
    assert_eq!(referral_balance(&db.store, referrer).await, usd(0));
    db.store
        .conn()
        .await
        .unwrap()
        .guest_purchases()
        .entered(purchase.id, chrono::Utc::now())
        .await
        .unwrap();
    for _ in 0..2 {
        guest_entered(&ctx, guest, &code).await.unwrap();
        ReferralModule.on_event(&ctx, &event).await.unwrap();
    }
    assert_eq!(settle(&ctx, 50).await.unwrap().payments, 0);
    assert_eq!(referral_balance(&db.store, referrer).await, usd(300));
    db.cleanup().await;
}

#[tokio::test]
async fn оплата_перенесённая_из_другого_бота_не_начисляется_задачей() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    let buyer = client(&db.store).await;
    invite(&ctx, referrer, buyer).await;
    let imported = order(
        &db.store,
        buyer,
        OrderKind::TopUp,
        PurchaseIntent::Imported {
            source: "bedolaga".into(),
            old_id: "21".into(),
            label: None,
        },
        quote(usd(1000)),
    )
    .await;
    let old = paid_payment(
        &db.store,
        imported.id,
        buyer,
        "yookassa",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
    let report = settle(&ctx, 50).await.unwrap();
    assert_eq!(report.payments, 0, "старый бот уже начислил за эту оплату");
    assert_eq!(credits_of(&db.store, old.id).await, 0);
    assert_eq!(referral_balance(&db.store, referrer).await, usd(0));

    let (fresh, _) = pay(
        &db.store,
        buyer,
        "platega",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
    assert_eq!(settle(&ctx, 50).await.unwrap().payments, 1);
    assert_eq!(credits_of(&db.store, fresh).await, 1);
    assert_eq!(credits_of(&db.store, old.id).await, 0);
    assert_eq!(referral_balance(&db.store, referrer).await, usd(300));
    db.cleanup().await;
}

#[tokio::test]
async fn перенесённые_начисления_входят_в_заработанное_и_сводку() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    let buyer = client(&db.store).await;
    let former = client(&db.store).await;
    invite(&ctx, referrer, buyer).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query(
            "INSERT INTO legacy_referral_credits \
             (source, old_id, referrer_id, referral_id, level, amount_minor, currency, earned_at) VALUES \
             ('bedolaga', '1', $1, $2, 1, 500, 'USD', now() - interval '40 days'), \
             ('bedolaga', '2', $3, NULL, 2, 700, 'USD', now() - interval '40 days'), \
             ('bedolaga', '3', $1, $2, 1, 900, 'RUB', now() - interval '40 days')",
        )
        .bind(referrer.0)
        .bind(buyer.0)
        .bind(former.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    pay(
        &db.store,
        buyer,
        "platega",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
    assert_eq!(settle(&ctx, 50).await.unwrap().payments, 1);

    let mut conn = db.store.conn().await.unwrap();
    assert_eq!(
        store::earned(&mut conn, referrer, Currency::Usd)
            .await
            .unwrap(),
        usd(800)
    );
    assert_eq!(
        store::earned(&mut conn, former, Currency::Usd)
            .await
            .unwrap(),
        usd(700)
    );
    let totals = store::totals(&mut conn, Currency::Usd).await.unwrap();
    assert_eq!((totals.earned, totals.imported), (usd(1500), usd(1200)));
    let page = store::referrers(
        &mut conn,
        Currency::Usd,
        false,
        chrono::FixedOffset::east_opt(0).unwrap(),
        PageRequest::new(None, None),
    )
    .await
    .unwrap();
    let earned: Vec<(ClientId, Money)> =
        page.items.iter().map(|r| (r.client_id, r.earned)).collect();
    assert_eq!(earned, vec![(referrer, usd(800)), (former, usd(700))]);
    assert_eq!(
        referral_balance(&db.store, referrer).await,
        usd(300),
        "перенесённое не зачисляется в реферальный кошелёк"
    );
    drop(conn);
    db.cleanup().await;
}

async fn refund(store: &Store, payment: PaymentId, buyer: ClientId, amount: i64) -> DomainEvent {
    let mut conn = store.conn().await.unwrap();
    conn.payments()
        .transition(payment, PaymentStatus::Refunded, None, None)
        .await
        .unwrap();
    DomainEvent::PaymentRefunded {
        payment_id: payment,
        order_id: sn_domain::ids::OrderId(0),
        client_id: buyer,
        amount: Amount::new(amount, PayCurrency::Usd),
    }
}

async fn move_referral(store: &Store, client_id: ClientId, minor: i64, key: &str) {
    let mut tx = store.begin().await.unwrap();
    tx.ledger()
        .append(&NewLedgerEntry {
            client_id,
            wallet: Wallet::Referral,
            amount: usd(minor),
            kind: LedgerKind::Contest,
            order_id: None,
            payment_id: None,
            admin_id: None,
            comment: None,
            idempotency_key: Some(key.into()),
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn the_credit(store: &Store, payment: PaymentId) -> store::Credit {
    let mut conn = store.conn().await.unwrap();
    store::credits_for_payment(&mut conn, payment)
        .await
        .unwrap()
        .remove(0)
}

async fn settle_at_once(ctx: &ModuleContext, id: i64, times: usize) -> Vec<bool> {
    let mut handles = Vec::new();
    for _ in 0..times {
        let ctx = ctx.clone();
        handles.push(tokio::spawn(async move { settle_credit(&ctx, id).await }));
    }
    let mut done = Vec::new();
    for handle in handles {
        done.push(handle.await.unwrap().unwrap());
    }
    done
}

#[tokio::test]
async fn начисление_и_сторно_обходятся_одним_соединением() {
    let Some(db) = test_store().await else {
        return;
    };
    let setup_core = TestCore::new(&db.store);
    let setup = context(&db.store, &setup_core, Currency::Usd);
    let referrer = client(&db.store).await;
    let buyer = client(&db.store).await;
    invite(&setup, referrer, buyer).await;
    let (payment, paid) = pay(
        &db.store,
        buyer,
        "cryptopay",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
    let single = pooled(&db, 1, Duration::from_secs(2)).await;
    let core = TestCore::new(&single);
    let ctx = context(&single, &core, Currency::Usd);
    ReferralModule.on_event(&ctx, &paid).await.unwrap();
    assert_eq!(referral_balance(&db.store, referrer).await, usd(300));
    let refunded = refund(&db.store, payment, buyer, 1000).await;
    ReferralModule.on_event(&ctx, &refunded).await.unwrap();
    assert_eq!(referral_balance(&db.store, referrer).await, usd(0));
    assert_eq!(settle(&ctx, 50).await.unwrap(), SettleReport::default());
    let credit = the_credit(&db.store, payment).await;
    assert_eq!(
        (credit.reversal_target_minor, credit.reversed_minor),
        (300, 300)
    );
    single.close().await;
    db.cleanup().await;
}

#[tokio::test]
async fn одновременная_обработка_начисления_зачисляет_и_сторнирует_один_раз() {
    let Some(db) = test_store().await else {
        return;
    };
    let wide = pooled(&db, 8, Duration::from_secs(8)).await;
    let core = TestCore::new(&wide);
    let ctx = context(&wide, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    let buyer = client(&db.store).await;
    invite(&ctx, referrer, buyer).await;
    let (payment, _) = pay(
        &db.store,
        buyer,
        "cryptopay",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
    {
        let mut conn = db.store.conn().await.unwrap();
        assert!(store::mark_processed(&mut conn, payment).await.unwrap());
        assert!(
            store::insert_credit(
                &mut conn,
                &store::NewCredit {
                    payment_id: payment,
                    level: 1,
                    referrer_id: referrer,
                    referral_id: buyer,
                    base: usd(1000),
                    percent: 30,
                    amount: usd(300),
                },
            )
            .await
            .unwrap()
        );
    }
    let id = the_credit(&db.store, payment).await.id;
    let credited = settle_at_once(&ctx, id, 8).await;
    assert!(credited.iter().all(|done| *done), "{credited:?}");
    assert_eq!(referral_balance(&db.store, referrer).await, usd(300));
    assert!(the_credit(&db.store, payment).await.credited_at.is_some());
    assert_eq!(
        core.notifications()
            .iter()
            .filter(|(_, n)| n.template == TEMPLATE_CREDIT)
            .count(),
        1
    );
    move_referral(&db.store, referrer, -200, "test:spent").await;
    {
        let mut conn = db.store.conn().await.unwrap();
        store::set_reversal_target(&mut conn, id, 300)
            .await
            .unwrap();
    }
    let partial = settle_at_once(&ctx, id, 8).await;
    assert!(partial.iter().all(|done| !*done), "{partial:?}");
    assert_eq!(referral_balance(&db.store, referrer).await, usd(0));
    assert_eq!(the_credit(&db.store, payment).await.reversed_minor, 100);
    move_referral(&db.store, referrer, 500, "test:prize").await;
    let full = settle_at_once(&ctx, id, 8).await;
    assert!(full.iter().all(|done| *done), "{full:?}");
    assert_eq!(referral_balance(&db.store, referrer).await, usd(300));
    assert_eq!(the_credit(&db.store, payment).await.reversed_minor, 300);
    assert_eq!(settle_at_once(&ctx, id, 4).await, vec![true; 4]);
    assert_eq!(referral_balance(&db.store, referrer).await, usd(300));
    wide.close().await;
    db.cleanup().await;
}

#[tokio::test]
async fn сторно_после_сбоя_берёт_сумму_из_журнала_баланса() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    let buyer = client(&db.store).await;
    invite(&ctx, referrer, buyer).await;
    let (payment, paid) = pay(
        &db.store,
        buyer,
        "cryptopay",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
    ReferralModule.on_event(&ctx, &paid).await.unwrap();
    let id = the_credit(&db.store, payment).await.id;
    {
        let mut conn = db.store.conn().await.unwrap();
        store::set_reversal_target(&mut conn, id, 300)
            .await
            .unwrap();
    }
    ctx.core
        .change_balance(BalanceChange {
            client_id: referrer,
            wallet: Wallet::Referral,
            amount: usd(-120),
            kind: LedgerKind::ReferralReversal,
            comment: None,
            idempotency_key: format!("referral_reversal:{payment}:1:0"),
            order_id: None,
            payment_id: Some(payment),
        })
        .await
        .unwrap();
    assert_eq!(referral_balance(&db.store, referrer).await, usd(180));
    assert!(!settle_credit(&ctx, id).await.unwrap());
    assert_eq!(
        the_credit(&db.store, payment).await.reversed_minor,
        120,
        "учтено ровно то, что уже списано под этим ключом"
    );
    assert_eq!(referral_balance(&db.store, referrer).await, usd(180));
    assert!(settle_credit(&ctx, id).await.unwrap());
    assert_eq!(the_credit(&db.store, payment).await.reversed_minor, 300);
    assert_eq!(referral_balance(&db.store, referrer).await, usd(0));
    db.cleanup().await;
}

fn admin_as(
    admin_id: AdminId,
    role: sn_domain::access::AdminRole,
) -> sn_domain::access::AdminPrincipal {
    sn_domain::access::AdminPrincipal {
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

async fn owner(store: &Store) -> AdminId {
    let mut conn = store.conn().await.unwrap();
    conn.admins()
        .create(&sn_store::NewAdmin {
            email: "owner@example.com".into(),
            password_hash: "x".into(),
            role: sn_domain::access::AdminRole::Owner,
            must_change_password: false,
        })
        .await
        .unwrap()
        .id
}

async fn named(store: &Store, telegram: &str, first: &str, last: &str) -> ClientId {
    let id = client(store).await;
    let mut conn = store.conn().await.unwrap();
    conn.clients()
        .add_identity(
            id,
            &sn_domain::client::NewIdentity {
                kind: sn_domain::client::IdentityKind::Telegram,
                value: telegram.into(),
                verified: true,
                meta: serde_json::json!({"first_name": first, "last_name": last, "username": "anna"}),
            },
        )
        .await
        .unwrap();
    id
}

async fn get_json(
    router: &axum::Router,
    path: &str,
    principal: &sn_domain::access::AdminPrincipal,
) -> (axum::http::StatusCode, serde_json::Value) {
    use tower::ServiceExt;
    let response = router
        .clone()
        .oneshot(
            axum::http::Request::get(path)
                .extension(principal.clone())
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

#[tokio::test]
async fn админка_видит_очередь_историю_сводку_и_рефереров() {
    use axum::http::StatusCode;
    use sn_domain::access::AdminRole;
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let registry =
        std::sync::Arc::new(crate::registry::ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.admin_router(ctx.clone());
    let owner_id = owner(&db.store).await;
    let boss = admin_as(owner_id, AdminRole::Owner);
    let anna = named(&db.store, "1001", "Анна", "Ким").await;
    let boris = client(&db.store).await;
    let partner = client(&db.store).await;
    let first_buyer = client(&db.store).await;
    let quiet_buyer = client(&db.store).await;
    let second_buyer = client(&db.store).await;
    invite(&ctx, anna, first_buyer).await;
    invite(&ctx, anna, quiet_buyer).await;
    invite(&ctx, boris, second_buyer).await;
    for (buyer, minor) in [(first_buyer, 5000), (second_buyer, 1000)] {
        let (_, event) = pay(
            &db.store,
            buyer,
            "heleket",
            Amount::new(minor, PayCurrency::Usd),
        )
        .await;
        ReferralModule.on_event(&ctx, &event).await.unwrap();
    }
    {
        let mut conn = db.store.conn().await.unwrap();
        ensure_code(&mut conn, partner).await.unwrap();
        store::replace_percent(&mut conn, partner, Some(50))
            .await
            .unwrap();
    }
    let ask = |amount: &str| WithdrawalRequest {
        amount: amount.into(),
        method: "usdt_trc20".into(),
        details: "TJRyWwFs9wTFGZg3JbrVriFbNfCug5tDeC".into(),
        ..Default::default()
    };
    let paid = request_withdrawal(&ctx, anna, &ask("5.00")).await.unwrap();
    let waiting = request_withdrawal(&ctx, anna, &ask("4.00")).await.unwrap();
    let later = request_withdrawal(&ctx, boris, &ask("2.00")).await.unwrap();
    decide(
        &ctx,
        paid.id,
        &Decision::Paid {
            comment: Some("Перевод 12:40".into()),
        },
        Some(owner_id),
    )
    .await
    .unwrap();

    let (status, queue) = get_json(&router, "/referral/withdrawals?status=pending", &boss).await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<i64> = queue["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["id"].as_i64().unwrap())
        .collect();
    assert_eq!(
        ids,
        vec![waiting.id, later.id],
        "очередь — от старых к новым"
    );
    assert_eq!(queue["items"][0]["client"]["name"], "Анна Ким");
    assert_eq!(queue["items"][0]["client"]["telegram_username"], "anna");
    assert_eq!(queue["items"][0]["amount"]["minor"], 400);
    assert_eq!(
        queue["items"][0]["details"],
        "TJRyWwFs9wTFGZg3JbrVriFbNfCug5tDeC"
    );
    assert_eq!(queue["items"][0]["method"], "usdt_trc20");
    assert_eq!(queue["items"][0]["method_title"], "USDT (TRC20)");
    assert_eq!(queue["items"][1]["client"]["name"], serde_json::Value::Null);

    let (_, first_page) = get_json(
        &router,
        "/referral/withdrawals?status=pending&limit=1",
        &boss,
    )
    .await;
    assert_eq!(first_page["items"][0]["id"], waiting.id);
    let (_, second_page) = get_json(
        &router,
        &format!(
            "/referral/withdrawals?status=pending&limit=1&after={}",
            first_page["next"]
        ),
        &boss,
    )
    .await;
    assert_eq!(second_page["items"][0]["id"], later.id);
    assert_eq!(second_page["next"], serde_json::Value::Null);

    let (_, history) = get_json(&router, "/referral/withdrawals?status=decided", &boss).await;
    assert_eq!(history["items"].as_array().unwrap().len(), 1);
    assert_eq!(history["items"][0]["id"], paid.id);
    assert_eq!(history["items"][0]["status"], "paid");
    assert_eq!(history["items"][0]["comment"], "Перевод 12:40");
    assert_eq!(history["items"][0]["decided_by"], "owner@example.com");
    let (bad, _) = get_json(&router, "/referral/withdrawals?status=soon", &boss).await;
    assert_eq!(bad, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, summary) = get_json(&router, "/referral/summary", &boss).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(summary["levels"], serde_json::json!([30, 10, 10]));
    assert_eq!(summary["withdrawals_enabled"], true);
    assert_eq!(summary["payout_methods"][2]["id"], "usdt_trc20");
    assert_eq!(summary["payout_methods"][2]["title"], "USDT (TRC20)");
    assert_eq!(summary["invited"], 3);
    assert_eq!(summary["referrers"], 2);
    assert_eq!(summary["earned"]["minor"], 1800);
    assert_eq!(summary["paid_out"]["minor"], 500);
    assert_eq!(summary["pending_count"], 2);
    assert_eq!(summary["pending"]["minor"], 600);
    assert_eq!(summary["holders"], 2);
    assert_eq!(summary["balance"]["minor"], 700);

    let (_, top) = get_json(&router, "/referral/referrers?limit=2", &boss).await;
    assert_eq!(top["items"][0]["client_id"], anna.0);
    assert_eq!(top["items"][0]["client"]["name"], "Анна Ким");
    assert_eq!(top["items"][0]["invited"], 2);
    assert_eq!(top["items"][0]["earned"]["minor"], 1500);
    assert_eq!(top["items"][0]["paid_out"]["minor"], 500);
    assert_eq!(top["items"][0]["balance"]["minor"], 600);
    assert_eq!(top["items"][1]["client_id"], boris.0);
    assert_eq!(top["items"][1]["balance"]["minor"], 100);
    assert_eq!(top["next"], 2);
    let (_, rest) = get_json(&router, "/referral/referrers?limit=2&after=2", &boss).await;
    assert_eq!(rest["items"].as_array().unwrap().len(), 1);
    assert_eq!(rest["items"][0]["client_id"], partner.0);
    assert_eq!(rest["items"][0]["personal_percent"], 50);
    assert_eq!(rest["items"][0]["invited"], 0);
    assert_eq!(rest["next"], serde_json::Value::Null);

    let helper = admin_as(owner_id, AdminRole::Support);
    for path in [
        "/referral/summary",
        "/referral/referrers",
        "/referral/withdrawals",
    ] {
        let (status, _) = get_json(&router, path, &helper).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    db.cleanup().await;
}

async fn put_percent(
    router: &axum::Router,
    client: ClientId,
    principal: &sn_domain::access::AdminPrincipal,
    percent: u8,
) -> axum::http::StatusCode {
    use tower::ServiceExt;
    router
        .clone()
        .oneshot(
            axum::http::Request::put(format!("/referral/clients/{}/percent", client.0))
                .header("content-type", "application/json")
                .extension(principal.clone())
                .body(axum::body::Body::from(
                    serde_json::json!({ "percent": percent }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn личный_процент_реферала_меняется_только_с_правом_денег() {
    use axum::http::StatusCode;
    use sn_domain::access::{AdminRole, Permission};
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let registry =
        std::sync::Arc::new(crate::registry::ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.admin_router(ctx.clone());
    let owner_id = owner(&db.store).await;
    let partner = client(&db.store).await;
    let marketing = sn_domain::access::AdminPrincipal {
        permissions: vec![Permission::Marketing],
        api_key: Some(1),
        ..admin_as(owner_id, AdminRole::Owner)
    };
    assert_eq!(
        put_percent(&router, partner, &marketing, 100).await,
        StatusCode::FORBIDDEN
    );
    let percent = {
        let mut conn = db.store.conn().await.unwrap();
        store::personal_percent(&mut conn, partner).await.unwrap()
    };
    assert_eq!(percent, None);
    let money = sn_domain::access::AdminPrincipal {
        permissions: vec![Permission::Money],
        ..marketing.clone()
    };
    assert_eq!(
        put_percent(&router, partner, &money, 40).await,
        StatusCode::OK
    );
    let percent = {
        let mut conn = db.store.conn().await.unwrap();
        store::personal_percent(&mut conn, partner).await.unwrap()
    };
    assert_eq!(percent, Some(40));
    db.cleanup().await;
}

#[test]
fn без_настроек_три_встроенных_способа_вывода() {
    let defaults = ReferralSettings::parse(&ModuleConfig::default(), Currency::Rub).unwrap();
    let ids: Vec<&str> = defaults
        .payout_methods
        .iter()
        .map(|m| m.id.as_str())
        .collect();
    assert_eq!(ids, ["sbp", "card", "usdt_trc20"]);
    assert!(
        defaults
            .payout_methods
            .iter()
            .all(|m| m.enabled && m.min.is_none())
    );
    assert_eq!(
        defaults
            .payout_methods
            .iter()
            .map(|m| m.check)
            .collect::<Vec<_>>(),
        [DetailsCheck::Phone, DetailsCheck::Card, DetailsCheck::Trc20]
    );
    let field = ReferralModule
        .settings_schema()
        .into_iter()
        .find(|f| f.key == PAYOUT_METHODS_KEY)
        .unwrap();
    assert_eq!(field.kind, sn_domain::settings::FieldKind::List);
    let stored: serde_json::Value = serde_json::from_str(field.default.unwrap()).unwrap();
    let from_default = ReferralSettings::parse(
        &ModuleConfig::from_value(&serde_json::json!({ "payout_methods": stored })),
        Currency::Rub,
    )
    .unwrap();
    assert_eq!(from_default.payout_methods, defaults.payout_methods);
    let with_min = ReferralSettings::parse(
        &ModuleConfig::from_value(&serde_json::json!({ "withdraw_min": "500" })),
        Currency::Rub,
    )
    .unwrap();
    let options = with_min.payout_options();
    assert_eq!(options.len(), 3);
    assert!(
        options
            .iter()
            .all(|o| o.min == Some(Money::new(50_000, Currency::Rub)))
    );
    assert_eq!(options[0].title, "СБП");
    assert_eq!(
        options[0].hint,
        "Номер телефона и банк, например: +7 900 123-45-67, Т-Банк"
    );
    assert_eq!(payout_title("card", None), "Банковская карта");
    assert_eq!(payout_title("card", Some("  ")), "Банковская карта");
    assert_eq!(payout_title("card", Some(" Карта МИР ")), "Карта МИР");
    assert_eq!(payout_title("bank_old", None), "bank_old");
}

fn payout_item(patch: serde_json::Value) -> serde_json::Value {
    let mut item =
        serde_json::json!({ "id": "paypal", "title": "PayPal", "hint": "", "check": "text" });
    for (key, value) in patch.as_object().unwrap() {
        item[key.as_str()] = value.clone();
    }
    item
}

#[test]
fn способы_вывода_из_настроек_и_ошибки_при_сохранении() {
    let custom = ModuleConfig::from_value(&serde_json::json!({
        "withdraw_min": "2",
        "payout_methods": [
            { "id": "paypal", "title": " PayPal ", "hint": " Почта PayPal ", "check": "text", "min": "5.5", "enabled": true },
            { "id": "card", "title": "Карта", "hint": "", "check": "card", "min": null, "enabled": false },
            { "id": "sbp_2", "title": "СБП", "check": "phone", "min": "" },
            { "id": "usdt_trc20", "title": "USDT", "check": "trc20", "min": 10 }
        ]
    }));
    let parsed = ReferralSettings::parse(&custom, Currency::Usd).unwrap();
    assert_eq!(
        parsed.payout_methods[0],
        PayoutMethod {
            id: "paypal".into(),
            title: "PayPal".into(),
            hint: "Почта PayPal".into(),
            check: DetailsCheck::Text,
            min: Some(usd(550)),
            enabled: true,
        }
    );
    assert!(!parsed.payout_methods[1].enabled);
    assert_eq!(parsed.payout_methods[2].min, None);
    assert!(parsed.payout_methods[2].enabled);
    assert_eq!(parsed.payout_methods[3].min, Some(usd(1000)));
    assert_eq!(parsed.payout_methods[3].hint, "");
    let options = parsed.payout_options();
    assert_eq!(
        options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(),
        ["paypal", "sbp_2", "usdt_trc20"]
    );
    assert_eq!(
        options.iter().map(|o| o.min).collect::<Vec<_>>(),
        [Some(usd(550)), Some(usd(200)), Some(usd(1000))]
    );
    assert!(parsed.payout_method("card").is_none());
    assert!(parsed.payout_method("sbp").is_none());
    assert_eq!(
        parsed.payout_method("sbp_2").map(|m| parsed.minimum_for(m)),
        Some(Some(usd(200)))
    );

    let eleven: Vec<serde_json::Value> = (0..11)
        .map(|i| payout_item(serde_json::json!({ "id": format!("m{i}") })))
        .collect();
    for (methods, needle) in [
        (serde_json::json!("sbp,card"), "ожидается список"),
        (serde_json::json!([42]), "указан неверно"),
        (
            serde_json::json!([payout_item(serde_json::json!({ "id": "PayPal" }))]),
            "код",
        ),
        (
            serde_json::json!([payout_item(serde_json::json!({ "id": "" }))]),
            "код",
        ),
        (
            serde_json::json!([payout_item(serde_json::json!({ "id": "a".repeat(21) }))]),
            "код",
        ),
        (
            serde_json::json!([payout_item(serde_json::json!({ "id": "пейпал" }))]),
            "код",
        ),
        (
            serde_json::json!([payout_item(serde_json::json!({ "title": " " }))]),
            "название",
        ),
        (
            serde_json::json!([payout_item(serde_json::json!({ "title": "я".repeat(41) }))]),
            "название",
        ),
        (
            serde_json::json!([payout_item(serde_json::json!({ "hint": "я".repeat(121) }))]),
            "подсказка",
        ),
        (
            serde_json::json!([payout_item(serde_json::json!({ "check": "iban" }))]),
            "проверка реквизитов",
        ),
        (
            serde_json::json!([payout_item(serde_json::json!({ "check": null }))]),
            "проверка реквизитов",
        ),
        (
            serde_json::json!([payout_item(serde_json::json!({ "min": "пять" }))]),
            "минимум",
        ),
        (
            serde_json::json!([payout_item(serde_json::json!({ "min": "-5" }))]),
            "минимум",
        ),
        (
            serde_json::json!([payout_item(serde_json::json!({ "enabled": "да" }))]),
            "включён",
        ),
        (
            serde_json::json!([
                payout_item(serde_json::json!({})),
                payout_item(serde_json::json!({ "title": "Ещё PayPal" }))
            ]),
            "коды должны быть разными",
        ),
        (serde_json::json!(eleven), "не больше 10"),
        (
            serde_json::json!([payout_item(serde_json::json!({ "enabled": false }))]),
            "включите хотя бы один способ",
        ),
        (serde_json::json!([]), "включите хотя бы один способ"),
    ] {
        let config = ModuleConfig::from_value(&serde_json::json!({ "payout_methods": methods }));
        let err = ReferralSettings::parse(&config, Currency::Usd).unwrap_err();
        assert!(err.contains(needle), "{needle}: {err}");
        assert!(ReferralModule.validate_config(&config).is_err(), "{needle}");
    }
    for methods in [
        serde_json::json!([]),
        serde_json::json!([payout_item(serde_json::json!({ "enabled": false }))]),
    ] {
        let off = ModuleConfig::from_value(
            &serde_json::json!({ "withdrawals": false, "payout_methods": methods }),
        );
        let parsed = ReferralSettings::parse(&off, Currency::Usd).unwrap();
        assert!(parsed.payout_options().is_empty());
        assert!(ReferralModule.validate_config(&off).is_ok());
    }
    let broken = ModuleConfig::from_value(
        &serde_json::json!({ "level1_percent": 25, "payout_methods": "card" }),
    );
    let lenient = ReferralSettings::lenient(&broken, Currency::Usd);
    assert_eq!(lenient.levels, [25, 10, 10]);
    assert_eq!(lenient.payout_methods, PayoutMethod::builtin());
}

async fn configure(store: &Store, config: serde_json::Value) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO module_states (module, enabled, config) VALUES ('referral', true, $1) \
         ON CONFLICT (module) DO UPDATE SET enabled = true, config = EXCLUDED.config",
    )
    .bind(config)
    .execute(conn.conn())
    .await
    .unwrap();
}

fn paypal_config() -> serde_json::Value {
    serde_json::json!({
        "withdraw_min": "2",
        "payout_methods": [
            { "id": "paypal", "title": "PayPal", "hint": "Почта PayPal", "check": "text", "min": "5", "enabled": true },
            { "id": "usdt_trc20", "title": "USDT", "hint": "Адрес TRC20", "check": "trc20", "enabled": true },
            { "id": "sbp", "title": "СБП", "hint": "", "check": "phone", "enabled": false }
        ]
    })
}

fn ask_with(method: &str, amount: &str, details: &str) -> WithdrawalRequest {
    WithdrawalRequest {
        amount: amount.into(),
        method: method.into(),
        details: details.into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn заявка_своим_способом_с_его_минимумом() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    configure(&db.store, paypal_config()).await;
    let referrer = client(&db.store).await;
    move_referral(&db.store, referrer, 2000, "test:prize").await;
    let wallet = "TJRyWwFs9wTFGZg3JbrVriFbNfCug5tDeC";
    assert!(matches!(
        request_withdrawal(&ctx, referrer, &ask_with("paypal", "4.99", "me@example.com")).await,
        Err(ReferralError::Rejected(ReferralRejection::BelowMinimum { min })) if min == usd(500)
    ));
    assert!(matches!(
        request_withdrawal(&ctx, referrer, &ask_with("usdt_trc20", "1.99", wallet)).await,
        Err(ReferralError::Rejected(ReferralRejection::BelowMinimum { min })) if min == usd(200)
    ));
    for method in ["sbp", "card", "PAYPAL", ""] {
        assert!(
            matches!(
                request_withdrawal(&ctx, referrer, &ask_with(method, "6", "+7 900 123-45-67"))
                    .await,
                Err(ReferralError::Rejected(
                    ReferralRejection::MethodUnavailable
                ))
            ),
            "{method}"
        );
    }
    assert!(matches!(
        request_withdrawal(
            &ctx,
            referrer,
            &ask_with("usdt_trc20", "3", "me@example.com")
        )
        .await,
        Err(ReferralError::Rejected(ReferralRejection::BadDetails))
    ));
    assert_eq!(referral_balance(&db.store, referrer).await, usd(2000));
    let paypal = request_withdrawal(
        &ctx,
        referrer,
        &ask_with("paypal", "5", "  me@example.com  "),
    )
    .await
    .unwrap();
    assert_eq!(paypal.method, "paypal");
    assert_eq!(paypal.method_title, "PayPal");
    assert_eq!(paypal.details, "me@example.com");
    assert_eq!(paypal.amount, usd(500));
    assert_eq!(paypal.status, WithdrawalStatus::Pending);
    let usdt = request_withdrawal(&ctx, referrer, &ask_with("usdt_trc20", "2", wallet))
        .await
        .unwrap();
    assert_eq!(usdt.method_title, "USDT");
    assert_eq!(referral_balance(&db.store, referrer).await, usd(1300));
    configure(
        &db.store,
        serde_json::json!({ "payout_methods": [
            { "id": "paypal", "title": "PayPal (новый)", "check": "text" }
        ] }),
    )
    .await;
    let mut conn = db.store.conn().await.unwrap();
    let mine = store::client_withdrawals(&mut conn, referrer, 10)
        .await
        .unwrap();
    assert_eq!(
        mine.iter()
            .map(|w| (w.method.as_str(), w.method_title.as_str()))
            .collect::<Vec<_>>(),
        [("usdt_trc20", "USDT"), ("paypal", "PayPal")],
        "название способа берётся на момент заявки"
    );
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn старые_заявки_показываются_по_встроенным_кодам() {
    let Some(db) = test_store().await else {
        return;
    };
    let referrer = client(&db.store).await;
    let mut conn = db.store.conn().await.unwrap();
    for (method, details) in [
        ("sbp", "+7 900 123-45-67, Т-Банк"),
        ("card", "4111111111111111"),
        ("usdt_trc20", "TJRyWwFs9wTFGZg3JbrVriFbNfCug5tDeC"),
        ("bank_old", "счёт 40817810"),
    ] {
        sqlx::query(
            "INSERT INTO referral_withdrawals (client_id, amount_minor, currency, method, details, status) \
             VALUES ($1, 100, 'USD', $2, $3, 'pending')",
        )
        .bind(referrer.0)
        .bind(method)
        .bind(details)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let found = store::client_withdrawals(&mut conn, referrer, 10)
        .await
        .unwrap();
    assert_eq!(
        found
            .iter()
            .map(|w| (w.method.as_str(), w.method_title.as_str()))
            .collect::<Vec<_>>(),
        [
            ("bank_old", "bank_old"),
            ("usdt_trc20", "USDT (TRC20)"),
            ("card", "Банковская карта"),
            ("sbp", "СБП"),
        ]
    );
    let json = serde_json::to_value(&found[2]).unwrap();
    assert_eq!(json["method"], "card");
    assert_eq!(json["method_title"], "Банковская карта");
    drop(conn);
    db.cleanup().await;
}

async fn client_call(
    router: &axum::Router,
    request: axum::http::request::Builder,
    body: Option<serde_json::Value>,
    principal: &sn_domain::access::ClientPrincipal,
) -> (axum::http::StatusCode, serde_json::Value) {
    use tower::ServiceExt;
    let request = request
        .header("content-type", "application/json")
        .extension(principal.clone())
        .body(match body {
            Some(body) => axum::body::Body::from(body.to_string()),
            None => axum::body::Body::empty(),
        })
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

#[tokio::test]
async fn клиентский_api_отдаёт_способы_вывода_и_название_в_заявках() {
    use axum::http::{Request, StatusCode};
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let registry =
        std::sync::Arc::new(crate::registry::ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.client_router(ctx.clone());
    let referrer = client(&db.store).await;
    move_referral(&db.store, referrer, 1000, "test:prize").await;
    let principal = sn_domain::access::ClientPrincipal {
        client_id: referrer,
        channel: sn_domain::access::ClientChannel::Cabinet,
        full_access: true,
        session_id: Some(1),
    };

    let (status, me) = client_call(&router, Request::get("/referral/me"), None, &principal).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["withdrawals_enabled"], true);
    assert_eq!(
        me["payout_methods"],
        serde_json::json!([
            { "id": "sbp", "title": "СБП", "hint": "Номер телефона и банк, например: +7 900 123-45-67, Т-Банк", "min": null },
            { "id": "card", "title": "Банковская карта", "hint": "Номер карты, 16 цифр", "min": null },
            { "id": "usdt_trc20", "title": "USDT (TRC20)", "hint": "Адрес кошелька TRC20, начинается с T", "min": null }
        ])
    );

    configure(&db.store, paypal_config()).await;
    let (_, me) = client_call(&router, Request::get("/referral/me"), None, &principal).await;
    assert_eq!(
        me["withdraw_min"],
        serde_json::json!({ "minor": 200, "currency": "USD" })
    );
    assert_eq!(
        me["payout_methods"],
        serde_json::json!([
            { "id": "paypal", "title": "PayPal", "hint": "Почта PayPal", "min": { "minor": 500, "currency": "USD" } },
            { "id": "usdt_trc20", "title": "USDT", "hint": "Адрес TRC20", "min": { "minor": 200, "currency": "USD" } }
        ])
    );
    let (status, created) = client_call(
        &router,
        Request::post("/referral/withdrawals"),
        Some(serde_json::json!({ "amount": "6", "method": "paypal", "details": "me@example.com" })),
        &principal,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["method"], "paypal");
    assert_eq!(created["method_title"], "PayPal");
    assert_eq!(created["details"], "me@example.com");
    let (status, refused) = client_call(
        &router,
        Request::post("/referral/withdrawals"),
        Some(serde_json::json!({ "amount": "3", "method": "sbp", "details": "+7 900 123-45-67" })),
        &principal,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused["error"]["code"], "referral.method_unavailable");
    let (status, low) = client_call(
        &router,
        Request::post("/referral/withdrawals"),
        Some(serde_json::json!({ "amount": "3", "method": "paypal", "details": "me@example.com" })),
        &principal,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(low["error"]["code"], "referral.below_minimum");
    assert_eq!(low["error"]["message"], "Минимальная сумма вывода — $5.00");
    let (_, me) = client_call(&router, Request::get("/referral/me"), None, &principal).await;
    assert_eq!(me["withdrawals"][0]["method"], "paypal");
    assert_eq!(me["withdrawals"][0]["method_title"], "PayPal");
    assert_eq!(me["balance"]["minor"], 400);

    configure(
        &db.store,
        serde_json::json!({ "withdrawals": false, "payout_methods": [] }),
    )
    .await;
    let (_, me) = client_call(&router, Request::get("/referral/me"), None, &principal).await;
    assert_eq!(me["withdrawals_enabled"], false);
    assert_eq!(me["payout_methods"], serde_json::json!([]));
    db.cleanup().await;
}

fn transfer_ask(amount: Option<&str>, request_id: Uuid) -> TransferRequest {
    TransferRequest {
        amount: amount.map(str::to_string),
        request_id,
    }
}

async fn wallets(store: &Store, client_id: ClientId) -> (i64, i64) {
    let mut conn = store.conn().await.unwrap();
    let main = conn
        .ledger()
        .balance(client_id, Wallet::Main, Currency::Usd)
        .await
        .unwrap();
    let referral = conn
        .ledger()
        .balance(client_id, Wallet::Referral, Currency::Usd)
        .await
        .unwrap();
    (main.minor, referral.minor)
}

async fn transfer_rows(
    store: &Store,
    client_id: ClientId,
) -> Vec<(String, String, i64, Option<String>)> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_as(
        "SELECT wallet, kind, delta_minor, comment FROM balance_entries \
         WHERE client_id = $1 AND kind IN ('referral_transfer_out', 'referral_transfer_in') ORDER BY id",
    )
    .bind(client_id.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn transfer_events(store: &Store, client_id: ClientId) -> Vec<serde_json::Value> {
    let mut conn = store.conn().await.unwrap();
    let rows: Vec<sqlx::types::Json<serde_json::Value>> = sqlx::query_scalar(
        "SELECT payload FROM domain_events WHERE client_id = $1 AND kind = 'balance_changed' \
         AND payload ->> 'kind' IN ('referral_transfer_out', 'referral_transfer_in') ORDER BY id",
    )
    .bind(client_id.0)
    .fetch_all(conn.conn())
    .await
    .unwrap();
    rows.into_iter().map(|row| row.0).collect()
}

#[tokio::test]
async fn перевод_переносит_деньги_на_основной_баланс_один_раз() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    move_referral(&db.store, referrer, 1000, "test:transfer:prize").await;
    let first = Uuid::new_v4();

    let done = transfer_to_balance(&ctx, referrer, &transfer_ask(Some(" 4 "), first))
        .await
        .unwrap();
    assert_eq!(done.transfer.amount, usd(400));
    assert_eq!((done.balance, done.referral_balance), (usd(400), usd(600)));
    assert!(!done.repeated);
    assert_eq!(wallets(&db.store, referrer).await, (400, 600));

    let again = transfer_to_balance(&ctx, referrer, &transfer_ask(Some("5"), first))
        .await
        .unwrap();
    assert!(again.repeated);
    assert_eq!(again.transfer, done.transfer);
    assert_eq!(
        (again.balance, again.referral_balance),
        (usd(400), usd(600))
    );
    assert_eq!(wallets(&db.store, referrer).await, (400, 600));

    let id = done.transfer.id;
    assert_eq!(
        transfer_rows(&db.store, referrer).await,
        vec![
            (
                "referral".to_string(),
                "referral_transfer_out".to_string(),
                -400,
                Some(format!("Перевод на основной баланс №{id}")),
            ),
            (
                "main".to_string(),
                "referral_transfer_in".to_string(),
                400,
                Some(format!("Перевод с реферального баланса №{id}")),
            ),
        ]
    );
    let events = transfer_events(&db.store, referrer).await;
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[0]["wallet"], "referral");
    assert_eq!(events[0]["delta"]["minor"], -400);
    assert_eq!(events[1]["wallet"], "main");
    assert_eq!(events[1]["kind"], "referral_transfer_in");
    assert_eq!(events[1]["delta"]["minor"], 400);

    let second = transfer_to_balance(&ctx, referrer, &transfer_ask(Some("1.5"), Uuid::new_v4()))
        .await
        .unwrap();
    assert_eq!(second.transfer.amount, usd(150));
    assert_eq!(wallets(&db.store, referrer).await, (550, 450));
    let overview = overview(&ctx, referrer).await.unwrap();
    assert_eq!(overview.transferred, usd(550));
    assert_eq!(overview.balance, usd(450));
    assert_eq!(
        overview
            .transfers
            .iter()
            .map(|t| t.amount.minor)
            .collect::<Vec<_>>(),
        [150, 400]
    );
    assert!(core.notifications().is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn без_суммы_переводится_весь_свободный_остаток() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    assert!(matches!(
        transfer_to_balance(&ctx, referrer, &transfer_ask(None, Uuid::new_v4())).await,
        Err(ReferralError::Rejected(
            ReferralRejection::NothingToTransfer
        ))
    ));
    move_referral(&db.store, referrer, 700, "test:transfer:all").await;
    let done = transfer_to_balance(&ctx, referrer, &transfer_ask(Some("  "), Uuid::new_v4()))
        .await
        .unwrap();
    assert_eq!(done.transfer.amount, usd(700));
    assert_eq!(wallets(&db.store, referrer).await, (700, 0));
    assert!(matches!(
        transfer_to_balance(&ctx, referrer, &transfer_ask(None, Uuid::new_v4())).await,
        Err(ReferralError::Rejected(
            ReferralRejection::NothingToTransfer
        ))
    ));
    match transfer_to_balance(&ctx, referrer, &transfer_ask(Some("1"), Uuid::new_v4())).await {
        Err(ReferralError::Rejected(ReferralRejection::NotEnough { balance })) => {
            assert_eq!(balance, usd(0));
        }
        other => panic!("{other:?}"),
    }
    db.cleanup().await;
}

#[tokio::test]
async fn деньги_из_заявок_на_вывод_не_переводятся() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    move_referral(&db.store, referrer, 1000, "test:transfer:held").await;
    let request = request_withdrawal(
        &ctx,
        referrer,
        &WithdrawalRequest {
            amount: "6".into(),
            method: "sbp".into(),
            details: "+7 900 123-45-67, Т-Банк".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(request.status, WithdrawalStatus::Pending);
    match transfer_to_balance(&ctx, referrer, &transfer_ask(Some("5"), Uuid::new_v4())).await {
        Err(ReferralError::Rejected(ReferralRejection::NotEnough { balance })) => {
            assert_eq!(balance, usd(400));
            assert_eq!(
                ReferralRejection::NotEnough { balance }.message(),
                "На реферальном балансе $4.00, этого не хватает"
            );
        }
        other => panic!("{other:?}"),
    }
    let stale = {
        let mut conn = db.store.conn().await.unwrap();
        let method = PayoutMethod::builtin().remove(0);
        let target = PayoutTarget {
            details: "+7 900 123-45-67".into(),
            bank: None,
            recipient: None,
        };
        store::insert_withdrawal(&mut conn, referrer, usd(100), &method, &target)
            .await
            .unwrap()
    };
    assert_eq!(stale.status, WithdrawalStatus::Holding);
    match transfer_to_balance(&ctx, referrer, &transfer_ask(Some("4"), Uuid::new_v4())).await {
        Err(ReferralError::Rejected(ReferralRejection::NotEnough { balance })) => {
            assert_eq!(balance, usd(300));
        }
        other => panic!("{other:?}"),
    }
    let done = transfer_to_balance(&ctx, referrer, &transfer_ask(None, Uuid::new_v4()))
        .await
        .unwrap();
    assert_eq!(done.transfer.amount, usd(300));
    assert_eq!(wallets(&db.store, referrer).await, (300, 100));
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query(
            "UPDATE referral_withdrawals SET created_at = now() - interval '5 minutes' WHERE id = $1",
        )
        .bind(stale.id)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let report = settle(&ctx, 10).await.unwrap();
    assert_eq!(report.holds, 1);
    let mut conn = db.store.conn().await.unwrap();
    assert_eq!(
        store::withdrawal(&mut conn, stale.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WithdrawalStatus::Pending
    );
    drop(conn);
    assert_eq!(wallets(&db.store, referrer).await, (300, 0));
    db.cleanup().await;
}

#[tokio::test]
async fn неверная_сумма_и_заблокированный_клиент_не_переводят() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    move_referral(&db.store, referrer, 500, "test:transfer:bad").await;
    for raw in ["0", "-1", "abc", "1.001", "1e2", "0.00"] {
        assert!(
            matches!(
                transfer_to_balance(&ctx, referrer, &transfer_ask(Some(raw), Uuid::new_v4())).await,
                Err(ReferralError::Rejected(ReferralRejection::BadAmount))
            ),
            "{raw}"
        );
    }
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query("UPDATE clients SET status = 'blocked' WHERE id = $1")
            .bind(referrer.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    assert!(matches!(
        transfer_to_balance(&ctx, referrer, &transfer_ask(Some("1"), Uuid::new_v4())).await,
        Err(ReferralError::Rejected(ReferralRejection::Blocked))
    ));
    assert_eq!(wallets(&db.store, referrer).await, (0, 500));
    assert!(transfer_rows(&db.store, referrer).await.is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn одновременные_переводы_не_уводят_баланс_в_минус_и_не_повторяются() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let store = pooled(&db, 12, std::time::Duration::from_secs(10)).await;
    let ctx = context(&store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    move_referral(&db.store, referrer, 1000, "test:transfer:race").await;
    let mut handles = Vec::new();
    for _ in 0..5 {
        let ctx = ctx.clone();
        handles.push(tokio::spawn(async move {
            transfer_to_balance(&ctx, referrer, &transfer_ask(Some("3"), Uuid::new_v4())).await
        }));
    }
    let mut moved = 0;
    let mut refused = 0;
    for handle in handles {
        match handle.await.unwrap() {
            Ok(done) => {
                assert!(!done.repeated);
                moved += 1;
            }
            Err(ReferralError::Rejected(ReferralRejection::NotEnough { .. })) => refused += 1,
            Err(err) => panic!("{err:?}"),
        }
    }
    assert_eq!((moved, refused), (3, 2));
    assert_eq!(wallets(&db.store, referrer).await, (900, 100));

    let same = Uuid::new_v4();
    let mut handles = Vec::new();
    for _ in 0..4 {
        let ctx = ctx.clone();
        handles.push(tokio::spawn(async move {
            transfer_to_balance(&ctx, referrer, &transfer_ask(Some("1"), same)).await
        }));
    }
    let mut ids = Vec::new();
    for handle in handles {
        let done = handle.await.unwrap().unwrap();
        ids.push(done.transfer.id);
    }
    ids.dedup();
    assert_eq!(ids.len(), 1, "{ids:?}");
    assert_eq!(wallets(&db.store, referrer).await, (1000, 0));
    assert_eq!(transfer_rows(&db.store, referrer).await.len(), 8);
    store.close().await;
    db.cleanup().await;
}

#[tokio::test]
async fn переводы_видны_в_итогах_и_не_уменьшают_заработанное() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    let buyer = client(&db.store).await;
    invite(&ctx, referrer, buyer).await;
    let (payment, event) = pay(
        &db.store,
        buyer,
        "heleket",
        Amount::new(5000, PayCurrency::Usd),
    )
    .await;
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    assert_eq!(referral_balance(&db.store, referrer).await, usd(1500));
    transfer_to_balance(&ctx, referrer, &transfer_ask(Some("5"), Uuid::new_v4()))
        .await
        .unwrap();
    {
        let mut conn = db.store.conn().await.unwrap();
        let totals = store::totals(&mut conn, Currency::Usd).await.unwrap();
        assert_eq!(totals.earned, usd(1500));
        assert_eq!(totals.transferred, usd(500));
        assert_eq!(totals.balance, usd(1000));
        let page = store::referrers(
            &mut conn,
            Currency::Usd,
            false,
            chrono::FixedOffset::east_opt(0).unwrap(),
            PageRequest::new(Some(10), None),
        )
        .await
        .unwrap();
        let row = page.items.iter().find(|r| r.client_id == referrer).unwrap();
        assert_eq!(
            (row.earned, row.transferred, row.balance),
            (usd(1500), usd(500), usd(1000))
        );
        let card = conn
            .referrals()
            .totals(referrer, Currency::Usd)
            .await
            .unwrap();
        assert_eq!((card.earned, card.transferred), (usd(1500), usd(500)));
        assert_eq!(
            store::earned(&mut conn, referrer, Currency::Usd)
                .await
                .unwrap(),
            usd(1500)
        );
    }
    let refunded = refund(&db.store, payment, buyer, 5000).await;
    ReferralModule.on_event(&ctx, &refunded).await.unwrap();
    assert_eq!(wallets(&db.store, referrer).await, (500, 0));
    let credit = the_credit(&db.store, payment).await;
    assert_eq!(
        (credit.reversal_target_minor, credit.reversed_minor),
        (1500, 1000)
    );
    db.cleanup().await;
}

#[tokio::test]
async fn подробности_для_экрана_считают_людей_и_доход_по_уровням() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let top = client(&db.store).await;
    let empty = details(&ctx, top).await.unwrap();
    assert_eq!((empty.buyers, empty.withdrawn), (0, usd(0)));
    assert!(
        empty
            .levels
            .iter()
            .all(|l| l.invited == 0 && l.earned == usd(0))
    );

    let friend = client(&db.store).await;
    let idle = client(&db.store).await;
    let second = client(&db.store).await;
    let third = client(&db.store).await;
    for (referrer, invited) in [
        (top, friend),
        (top, idle),
        (friend, second),
        (second, third),
    ] {
        invite(&ctx, referrer, invited).await;
    }
    for payer in [friend, second, third] {
        let (_, event) = pay(
            &db.store,
            payer,
            "heleket",
            Amount::new(5000, PayCurrency::Usd),
        )
        .await;
        ReferralModule.on_event(&ctx, &event).await.unwrap();
    }
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.referrals().set(top, friend, None).await.unwrap();
        for (old, level, minor) in [("1", 1, 100_i64), ("2", 2, 20), ("5", 5, 3)] {
            sqlx::query(
                "INSERT INTO legacy_referral_credits \
                 (source, old_id, referrer_id, referral_id, level, amount_minor, currency, earned_at) \
                 VALUES ('bedolaga', $1, $2, $3, $4, $5, 'USD', now())",
            )
            .bind(old)
            .bind(top.0)
            .bind(friend.0)
            .bind(level)
            .bind(minor)
            .execute(conn.conn())
            .await
            .unwrap();
        }
    }
    let shown = details(&ctx, top).await.unwrap();
    assert_eq!(shown.buyers, 1);
    let levels: Vec<(i64, i64)> = shown
        .levels
        .iter()
        .map(|l| (l.invited, l.earned.minor))
        .collect();
    assert_eq!(levels, [(2, 1600), (1, 520), (1, 503)]);
    let overview = overview(&ctx, top).await.unwrap();
    assert_eq!(
        overview.earned.minor,
        levels.iter().map(|(_, minor)| minor).sum::<i64>()
    );
    db.cleanup().await;
}

#[tokio::test]
async fn наименьшая_сумма_вывода_берётся_по_всем_способам() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let conditions = conditions(&ctx).await.unwrap();
    assert_eq!(conditions.levels, DEFAULT_LEVELS);
    assert!(conditions.withdrawals && conditions.gift.is_none());
    assert_eq!(conditions.minimum, None);
    let method = |min: Option<i64>| PayoutOption {
        id: "card".into(),
        title: "Карта".into(),
        hint: String::new(),
        min: min.map(usd),
        recipient: false,
    };
    for (mins, least) in [
        (vec![], None),
        (vec![Some(500), Some(200)], Some(usd(200))),
        (vec![Some(500), None], None),
        (vec![Some(500), Some(0)], None),
    ] {
        let methods: Vec<PayoutOption> = mins.into_iter().map(method).collect();
        assert_eq!(smallest(&methods), least);
    }
    db.cleanup().await;
}

#[tokio::test]
async fn клиентский_api_переводит_на_основной_баланс() {
    use axum::http::{Request, StatusCode};
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let registry =
        std::sync::Arc::new(crate::registry::ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.client_router(ctx.clone());
    let referrer = client(&db.store).await;
    move_referral(&db.store, referrer, 1000, "test:transfer:api").await;
    let principal = sn_domain::access::ClientPrincipal {
        client_id: referrer,
        channel: sn_domain::access::ClientChannel::Miniapp,
        full_access: true,
        session_id: Some(1),
    };
    let request_id = Uuid::new_v4().to_string();
    let body = serde_json::json!({ "amount": "2.5", "request_id": request_id });

    let (status, done) = client_call(
        &router,
        Request::post("/referral/transfers"),
        Some(body.clone()),
        &principal,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(
        done["transfer"]["amount"],
        serde_json::json!({ "minor": 250, "currency": "USD" })
    );
    assert_eq!(done["balance"]["minor"], 250);
    assert_eq!(done["referral_balance"]["minor"], 750);
    assert_eq!(done["repeated"], false);

    let (status, again) = client_call(
        &router,
        Request::post("/referral/transfers"),
        Some(body),
        &principal,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["repeated"], true);
    assert_eq!(again["transfer"]["id"], done["transfer"]["id"]);

    let (status, low) = client_call(
        &router,
        Request::post("/referral/transfers"),
        Some(serde_json::json!({ "amount": "100", "request_id": Uuid::new_v4() })),
        &principal,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(low["error"]["code"], "referral.not_enough");

    let limited = sn_domain::access::ClientPrincipal {
        full_access: false,
        ..principal.clone()
    };
    let (status, _) = client_call(
        &router,
        Request::post("/referral/transfers"),
        Some(serde_json::json!({ "amount": "1", "request_id": Uuid::new_v4() })),
        &limited,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (_, me) = client_call(&router, Request::get("/referral/me"), None, &principal).await;
    assert_eq!(me["transferred"]["minor"], 250);
    assert_eq!(me["transfers"][0]["amount"]["minor"], 250);
    assert_eq!(me["balance"]["minor"], 750);

    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query("UPDATE clients SET status = 'blocked' WHERE id = $1")
            .bind(referrer.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let (status, blocked) = client_call(
        &router,
        Request::post("/referral/transfers"),
        Some(serde_json::json!({ "amount": "1", "request_id": Uuid::new_v4() })),
        &principal,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(blocked["error"]["code"], "referral.blocked");
    assert_eq!(wallets(&db.store, referrer).await, (250, 750));
    db.cleanup().await;
}

async fn saved_percent(
    router: &axum::Router,
    client: ClientId,
    principal: &sn_domain::access::AdminPrincipal,
    percent: Option<u8>,
) -> serde_json::Value {
    use tower::ServiceExt;
    let response = router
        .clone()
        .oneshot(
            axum::http::Request::put(format!("/referral/clients/{}/percent", client.0))
                .header("content-type", "application/json")
                .extension(principal.clone())
                .body(axum::body::Body::from(
                    serde_json::json!({ "percent": percent }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn личный_процент_до_первого_приглашения_действует_с_первой_оплаты() {
    use sn_domain::access::AdminRole;
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let registry =
        std::sync::Arc::new(crate::registry::ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.admin_router(ctx.clone());
    let admin = admin_as(owner(&db.store).await, AdminRole::Owner);
    let partner = client(&db.store).await;
    let friend = client(&db.store).await;

    let saved = saved_percent(&router, partner, &admin, Some(45)).await;
    assert_eq!(saved["personal_percent"], 45);
    assert_eq!(saved["referrer"]["client_id"], partner.0);
    assert_eq!(saved["referrer"]["invited"], 0);
    assert_eq!(saved["referrer"]["personal_percent"], 45);
    saved_percent(&router, partner, &admin, Some(45)).await;

    invite(&ctx, partner, friend).await;
    let (_, event) = pay(
        &db.store,
        friend,
        "cryptopay",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    assert_eq!(referral_balance(&db.store, partner).await, usd(450));

    let saved = saved_percent(&router, partner, &admin, None).await;
    assert_eq!(saved["personal_percent"], serde_json::Value::Null);
    assert_eq!(saved["referrer"]["invited"], 1);
    let (_, event) = pay(
        &db.store,
        friend,
        "cryptopay",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    assert_eq!(referral_balance(&db.store, partner).await, usd(750));

    let lonely = client(&db.store).await;
    saved_percent(&router, lonely, &admin, Some(0)).await;
    let saved = saved_percent(&router, lonely, &admin, None).await;
    assert_eq!(saved["referrer"], serde_json::Value::Null);

    let mut conn = db.store.conn().await.unwrap();
    let journal: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'client.referral_percent' \
         AND entity_kind = 'client' AND entity_id = $1 ORDER BY id",
    )
    .bind(partner.0)
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(
        journal,
        [
            serde_json::json!({ "from": null, "to": 45 }),
            serde_json::json!({ "from": 45, "to": null }),
        ]
    );
    drop(conn);
    db.cleanup().await;
}

#[test]
fn банк_и_имя_получателя_приводятся_к_одному_виду() {
    assert_eq!(
        clean_bank("  Банк \n Пример ").as_deref(),
        Some("Банк Пример")
    );
    assert_eq!(clean_recipient("Иван  П.").as_deref(), Some("Иван П."));
    for bad in ["", "   ", "я", "12345", "4111 1111 1111 1111 Иван"] {
        assert_eq!(clean_bank(bad), None, "{bad}");
        assert_eq!(clean_recipient(bad), None, "{bad}");
    }
    assert_eq!(
        clean_bank(&"я".repeat(BANK_MAX)),
        Some("я".repeat(BANK_MAX))
    );
    assert_eq!(clean_bank(&"я".repeat(BANK_MAX + 1)), None);
    assert_eq!(clean_recipient(&"я".repeat(RECIPIENT_MAX + 1)), None);
}

#[tokio::test]
async fn банк_и_имя_спрашиваются_только_у_карты_и_только_по_настройке() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let buyer = client(&db.store).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.ledger()
            .append(&NewLedgerEntry {
                client_id: buyer,
                wallet: Wallet::Referral,
                amount: usd(5000),
                kind: LedgerKind::Contest,
                order_id: None,
                payment_id: None,
                admin_id: None,
                comment: None,
                idempotency_key: None,
            })
            .await
            .unwrap();
    }
    let card = |bank: Option<&str>, recipient: Option<&str>| WithdrawalRequest {
        bank: bank.map(Into::into),
        recipient: recipient.map(Into::into),
        ..ask_with("card", "5", "4111 1111 1111 1111")
    };

    let before = request_withdrawal(&ctx, buyer, &card(Some("Банк Пример"), Some("Иван П.")))
        .await
        .unwrap();
    assert_eq!((&before.bank, &before.recipient), (&None, &None));
    assert_eq!(before.card_tail(), None);
    let shown = serde_json::to_value(&before).unwrap();
    assert!(shown.get("bank").is_none() && shown.get("recipient").is_none());
    let options = serde_json::to_value(payout_options(&ctx).await.unwrap()).unwrap();
    assert!(options[1].get("recipient").is_none(), "{options}");

    configure(&db.store, serde_json::json!({ "card_recipient": true })).await;
    let options = payout_options(&ctx).await.unwrap();
    assert_eq!(
        options
            .iter()
            .map(|m| (m.id.as_str(), m.recipient))
            .collect::<Vec<_>>(),
        [("sbp", false), ("card", true), ("usdt_trc20", false)]
    );
    for (request, code) in [
        (card(None, Some("Иван П.")), "referral.need_bank"),
        (card(Some("  "), Some("Иван П.")), "referral.need_bank"),
        (card(Some("Банк Пример"), None), "referral.need_recipient"),
        (
            card(Some("Банк Пример"), Some("7")),
            "referral.need_recipient",
        ),
    ] {
        match request_withdrawal(&ctx, buyer, &request).await {
            Err(ReferralError::Rejected(rejection)) => assert_eq!(rejection.code(), code),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(referral_balance(&db.store, buyer).await, usd(4500));

    let full = request_withdrawal(&ctx, buyer, &card(Some(" Банк  Пример "), Some("Иван  П.")))
        .await
        .unwrap();
    assert_eq!(full.bank.as_deref(), Some("Банк Пример"));
    assert_eq!(full.recipient.as_deref(), Some("Иван П."));
    assert_eq!(full.card_tail(), Some("1111"));
    let phone = request_withdrawal(&ctx, buyer, &ask_with("sbp", "5", "+7 900 123-45-67"))
        .await
        .unwrap();
    assert_eq!((&phone.bank, &phone.recipient), (&None, &None));

    let mut conn = db.store.conn().await.unwrap();
    let queue = store::list_withdrawals(
        &mut conn,
        WithdrawalFilter::All,
        PageRequest::new(Some(10), None),
    )
    .await
    .unwrap();
    let seen: Vec<_> = queue
        .items
        .iter()
        .map(|w| {
            (
                w.withdrawal.id,
                w.withdrawal.bank.as_deref(),
                w.withdrawal.recipient.as_deref(),
            )
        })
        .collect();
    assert!(seen.contains(&(before.id, None, None)), "{seen:?}");
    assert!(
        seen.contains(&(full.id, Some("Банк Пример"), Some("Иван П."))),
        "{seen:?}"
    );
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn в_сообщениях_о_выводе_видны_копейки() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Rub);
    let mut config = paypal_config();
    config["withdraw_min"] = "1".into();
    configure(&db.store, config).await;
    {
        let mut tx = db.store.begin().await.unwrap();
        tx.settings()
            .set(
                sn_domain::settings::keys::CURRENCY,
                &serde_json::json!("RUB"),
                None,
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let referrer = client(&db.store).await;
    {
        let mut tx = db.store.begin().await.unwrap();
        tx.ledger()
            .append(&NewLedgerEntry {
                client_id: referrer,
                wallet: Wallet::Referral,
                amount: Money::new(31_550, Currency::Rub),
                kind: LedgerKind::Contest,
                order_id: None,
                payment_id: None,
                admin_id: None,
                comment: None,
                idempotency_key: Some("test:kopecks".into()),
            })
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let wallet = "TJRyWwFs9wTFGZg3JbrVriFbNfCug5tDeC";
    for (amount, shown) in [("115.50", "115,50\u{a0}₽"), ("200", "200\u{a0}₽")] {
        let request = request_withdrawal(&ctx, referrer, &ask_with("usdt_trc20", amount, wallet))
            .await
            .unwrap();
        decide(&ctx, request.id, &Decision::Paid { comment: None }, None)
            .await
            .unwrap();
        let (_, told) = core.notifications().pop().unwrap();
        assert_eq!(told.template, TEMPLATE_WITHDRAWAL_PAID);
        assert_eq!(told.params["amount"], shown);
    }
    let short = ReferralRejection::NotEnough {
        balance: Money::new(5_005, Currency::Rub),
    };
    assert!(
        short.message().contains("50,05\u{a0}₽"),
        "{}",
        short.message()
    );
    db.cleanup().await;
}

#[tokio::test]
async fn решение_по_заявке_удалённого_клиента_стирает_реквизиты() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    configure(&db.store, serde_json::json!({ "card_recipient": true })).await;
    let ask = WithdrawalRequest {
        bank: Some("Банк Пример".into()),
        recipient: Some("Иван П.".into()),
        ..ask_with("card", "5", "4111 1111 1111 1111")
    };
    let paid = Decision::Paid { comment: None };
    let refused = Decision::Rejected {
        comment: "Нет доступа".into(),
    };
    for (deleted, decision) in [(true, &paid), (true, &refused), (false, &paid)] {
        let owner = client(&db.store).await;
        move_referral(&db.store, owner, 1000, &format!("test:forget:{}", owner.0)).await;
        let request = request_withdrawal(&ctx, owner, &ask).await.unwrap();
        let other = request_withdrawal(&ctx, owner, &ask).await.unwrap();
        if deleted {
            let mut conn = db.store.conn().await.unwrap();
            sqlx::query("UPDATE clients SET deleted_at = now() WHERE id = $1")
                .bind(owner.0)
                .execute(conn.conn())
                .await
                .unwrap();
        }
        let done = decide(&ctx, request.id, decision, None).await.unwrap();
        assert_eq!(done.amount, usd(500));
        let mut conn = db.store.conn().await.unwrap();
        let kept = store::withdrawal(&mut conn, request.id)
            .await
            .unwrap()
            .unwrap();
        let waits = store::withdrawal(&mut conn, other.id)
            .await
            .unwrap()
            .unwrap();
        let shown = |w: &Withdrawal| (w.bank.clone(), w.recipient.clone(), w.details.clone());
        let full = (
            Some("Банк Пример".to_string()),
            Some("Иван П.".to_string()),
            waits.details.clone(),
        );
        assert_eq!(shown(&waits), full);
        assert!(waits.details.ends_with("1111"), "{}", waits.details);
        if deleted {
            assert_eq!(shown(&kept), (None, None, "—".to_string()));
        } else {
            assert_eq!(shown(&kept), full);
        }
    }
    db.cleanup().await;
}

fn told(core: &TestCore, template: &str) -> Vec<(ClientId, serde_json::Value)> {
    core.notifications()
        .into_iter()
        .filter(|(_, n)| n.template == template)
        .map(|(who, n)| (who, n.params))
        .collect()
}

async fn arrives(ctx: &ModuleContext, invited: ClientId, param: Option<String>) {
    ReferralModule
        .on_event(
            ctx,
            &DomainEvent::ClientRegistered {
                client_id: invited,
                source: sn_domain::client::RegistrationSource::Web,
                start_param: param,
            },
        )
        .await
        .unwrap();
}

async fn code_of(store: &Store, referrer: ClientId) -> String {
    let mut conn = store.conn().await.unwrap();
    ensure_code(&mut conn, referrer).await.unwrap()
}

async fn personal(store: &Store, client_id: ClientId, percent: i32) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query("UPDATE referral_codes SET percent = $2 WHERE client_id = $1")
        .bind(client_id.0)
        .bind(percent)
        .execute(conn.conn())
        .await
        .unwrap();
}

#[tokio::test]
async fn о_новом_реферале_пишут_только_после_включения_и_один_раз() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let referrer = client(&db.store).await;
    let code = code_of(&db.store, referrer).await;

    invite(&ctx, referrer, client(&db.store).await).await;
    assert_eq!(told(&core, TEMPLATE_JOINED), []);

    configure(&db.store, serde_json::json!({ "notify_joined": true })).await;
    let friend = client(&db.store).await;
    let expected = |id: ClientId, percent: i32| {
        (
            referrer,
            serde_json::json!({ "referral_id": id.0, "level": 1, "percent": percent }),
        )
    };
    invite(&ctx, referrer, friend).await;
    invite(&ctx, referrer, friend).await;
    assert_eq!(told(&core, TEMPLATE_JOINED), [expected(friend, 30)]);

    let other = client(&db.store).await;
    invite(&ctx, other, friend).await;
    invite(&ctx, referrer, referrer).await;
    arrives(&ctx, client(&db.store).await, None).await;
    arrives(&ctx, client(&db.store).await, Some("s_vk".into())).await;
    arrives(&ctx, client(&db.store).await, Some("ref_NOPE1234".into())).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        let by_hand = client(&db.store).await;
        store::link(&mut conn, by_hand, referrer).await.unwrap();
        drop(conn);
        arrives(&ctx, by_hand, Some(format!("ref_{code}"))).await;
    }
    assert_eq!(told(&core, TEMPLATE_JOINED).len(), 1);

    personal(&db.store, referrer, 45).await;
    let second = client(&db.store).await;
    invite(&ctx, referrer, second).await;
    assert_eq!(told(&core, TEMPLATE_JOINED)[1], expected(second, 45));

    personal(&db.store, referrer, 0).await;
    let third = client(&db.store).await;
    invite(&ctx, referrer, third).await;
    assert_eq!(
        told(&core, TEMPLATE_JOINED)[2].1["percent"],
        serde_json::Value::Null
    );
    db.cleanup().await;
}

#[tokio::test]
async fn о_новом_реферале_не_пишут_заблокированному_удалённому_и_при_подозрении() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    configure(&db.store, serde_json::json!({ "notify_joined": true })).await;
    for change in ["status = 'blocked'", "deleted_at = now()"] {
        let referrer = client(&db.store).await;
        let code = code_of(&db.store, referrer).await;
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query(&format!("UPDATE clients SET {change} WHERE id = $1"))
            .bind(referrer.0)
            .execute(conn.conn())
            .await
            .unwrap();
        drop(conn);
        arrives(&ctx, client(&db.store).await, Some(format!("ref_{code}"))).await;
        assert_eq!(told(&core, TEMPLATE_JOINED), [], "{change}");
    }

    for (n, mode) in ["mark", "confirm", "block"].into_iter().enumerate() {
        antibot_on(&db.store, mode).await;
        let referrer = client(&db.store).await;
        written_to(&db.store, referrer, &format!("one.more{n}@gmail.com")).await;
        let before = told(&core, TEMPLATE_JOINED).len();

        let twin = client(&db.store).await;
        written_to(&db.store, twin, &format!("onemore{n}+x@gmail.com")).await;
        invite(&ctx, referrer, twin).await;
        assert_eq!(told(&core, TEMPLATE_JOINED).len(), before, "{mode}");
        let mut conn = db.store.conn().await.unwrap();
        let marks: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM antibot_marks WHERE client_id = $1) \
             + (SELECT count(*) FROM antibot_events WHERE client_id = $1)",
        )
        .bind(twin.0)
        .fetch_one(conn.conn())
        .await
        .unwrap();
        drop(conn);
        assert_eq!(marks, 0, "{mode}: сообщение само отметок не ставит");

        let friend = client(&db.store).await;
        written_to(&db.store, friend, &format!("friend{n}@gmail.com")).await;
        invite(&ctx, referrer, friend).await;
        assert_eq!(told(&core, TEMPLATE_JOINED).len(), before + 1, "{mode}");
    }
    db.cleanup().await;
}

#[tokio::test]
async fn в_режиме_подарка_сообщение_о_регистрации_без_процента() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    configure(&db.store, serde_json::json!({ "notify_joined": true })).await;
    {
        let draft: terms::TermsDraft = serde_json::from_value(serde_json::json!({
            "model": "gift", "gift": { "kind": "days", "days": 7 }
        }))
        .unwrap();
        let mut tx = db.store.begin().await.unwrap();
        terms::save(&mut tx, &draft, None).await.unwrap();
        tx.commit().await.unwrap();
    }
    let referrer = client(&db.store).await;
    let friend = client(&db.store).await;
    invite(&ctx, referrer, friend).await;
    assert_eq!(
        told(&core, TEMPLATE_JOINED),
        [(
            referrer,
            serde_json::json!({ "referral_id": friend.0, "level": 1, "percent": null })
        )]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn в_сообщении_о_начислении_есть_друг_покупка_и_процент() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let grand = client(&db.store).await;
    let parent = client(&db.store).await;
    let child = client(&db.store).await;
    let buyer = client(&db.store).await;
    invite(&ctx, grand, parent).await;
    invite(&ctx, parent, child).await;
    invite(&ctx, child, buyer).await;
    personal(&db.store, child, 45).await;
    let amount = |minor: i64| Amount::new(minor, PayCurrency::Usd);
    let (first, event) = pay(&db.store, buyer, "cryptopay", amount(1999)).await;
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    ReferralModule.on_event(&ctx, &event).await.unwrap();
    let mut credits = told(&core, TEMPLATE_CREDIT);
    credits.sort_by_key(|(_, params)| params["level"].as_i64());
    let params = |sum: &str, level: i64, payment: &str, percent: i64| {
        serde_json::json!({
            "amount": sum, "level": level, "referral_id": buyer.0,
            "payment": payment, "percent": percent
        })
    };
    assert_eq!(
        credits,
        [
            (child, params("$9.00", 1, "$19.99", 45)),
            (parent, params("$2.00", 2, "$19.99", 10)),
            (grand, params("$2.00", 3, "$19.99", 10)),
        ]
    );
    let back = refund(&db.store, first, buyer, 1999).await;
    ReferralModule.on_event(&ctx, &back).await.unwrap();
    assert_eq!(told(&core, TEMPLATE_CREDIT).len(), 3);

    let (_, again) = pay(&db.store, buyer, "cryptopay", amount(500)).await;
    ReferralModule.on_event(&ctx, &again).await.unwrap();
    let credits = told(&core, TEMPLATE_CREDIT);
    assert_eq!(credits.len(), 6);
    assert!(
        credits[3..]
            .iter()
            .any(|(who, p)| *who == child && *p == params("$2.25", 1, "$5.00", 45)),
        "{credits:?}"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn страница_рефералов_показывает_тексты_и_переключатель() {
    use sn_domain::access::AdminRole;
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let owner = owner(&db.store).await;
    let registry =
        std::sync::Arc::new(crate::registry::ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.admin_router(ctx);
    let path = "/referral/notices";
    let (status, _) = get_json(&router, path, &admin_as(owner, AdminRole::ReadOnly)).await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN);
    let principal = admin_as(owner, AdminRole::Owner);
    let (status, body) = get_json(&router, path, &principal).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["joined_on"], false);
    assert_eq!(body["joined"]["title"], "Новый реферал");
    assert_eq!(
        body["levels"][0]["text"],
        "Начислено {amount} за оплату приглашённого друга."
    );
    assert_eq!(body["levels"][1]["key"], "notify.referral_level2");
    assert_eq!(body["levels"][1]["own"], false);
    assert!(body["joined"].get("text_en").is_none(), "{body}");

    configure(&db.store, serde_json::json!({ "notify_joined": true })).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.settings()
            .set(
                sn_domain::settings::keys::BOT_CONTENT,
                &serde_json::json!({ "texts": {
                    "notify.referral_credit": "<b>Бонус</b> {amount}",
                    "notify.referral_level2": "Второй круг: {amount}"
                } }),
                None,
            )
            .await
            .unwrap();
    }
    let (_, body) = get_json(&router, path, &principal).await;
    assert_eq!(body["joined_on"], true);
    assert_eq!(body["levels"][0]["text"], "Бонус {amount}");
    assert_eq!(body["levels"][0]["own"], false);
    assert_eq!(body["levels"][1]["text"], "Второй круг: {amount}");
    assert_eq!(body["levels"][1]["own"], true);
    assert_eq!(body["common"]["text"], "Бонус {amount}");
    db.cleanup().await;
}
