use super::model::{Legacy, Source};
use super::tests::{
    Env, bedolaga_archive, env, import, import_legacy, owner, scalar, stealthnet_dump,
};
use super::*;
use sn_domain::ids::ClientId;
use sn_domain::money::{Amount, Currency, Money, PayCurrency};
use sn_domain::order::{NewOrder, OrderKind, PurchaseIntent};
use sn_domain::paging::PageRequest;
use sn_domain::payment::{NewPayment, PaymentStatus, ProviderId};
use sn_domain::pricing::Quote;
use sn_store::Db;

const SHOP: &[u8] = include_bytes!("fixtures/telegram_shop.sql");
const CHILL_PG: &[u8] = include_bytes!("fixtures/chill_pg.sql");
const REMNASHOP: &[u8] = include_bytes!("testdata/remnashop_db_backup_2026-11-18_09-30-00.sql");
const MINISHOP: &[u8] = include_bytes!("testdata/minishop-20261118-09-40.zip");

const WOULD_EARN: &str = "SELECT count(*) FROM payments p WHERE p.provider_payload ? 'imported' \
     AND p.status IN ('paid', 'partially_refunded', 'refunded') \
     AND p.provider NOT IN ('balance', 'manual', 'stars') AND p.currency IN ('USD', 'RUB') \
     AND EXISTS (SELECT 1 FROM referral_links l WHERE l.client_id = p.client_id)";

fn bedolaga_referrals() -> Vec<u8> {
    bedolaga_copy(true)
}

fn bedolaga_copy(earnings: bool) -> Vec<u8> {
    let mut data = serde_json::json!({
        "metadata": {"timestamp": "2026-11-28T21:00:00+00:00", "version": "orm-1.0"},
        "data": {
            "users": [
                {"id": 1, "telegram_id": 4101, "username": "anna", "first_name": "Анна", "status": "active", "language": "ru",
                 "balance_kopeks": 150000, "referral_code": "refANNA1", "referred_by_id": null,
                 "created_at": "2026-05-01T10:00:00+00:00"},
                {"id": 2, "telegram_id": 4102, "username": "lena", "first_name": "Лена", "status": "active", "language": "ru",
                 "balance_kopeks": 87000, "referred_by_id": 1, "created_at": "2026-08-03T10:00:00+00:00"},
                {"id": 3, "telegram_id": 4103, "username": "oleg", "first_name": "Олег", "status": "active", "language": "ru",
                 "balance_kopeks": 0, "referred_by_id": 2, "created_at": "2026-09-10T10:00:00+00:00"},
                {"id": 9, "telegram_id": 4109, "status": "deleted", "balance_kopeks": 0}
            ],
            "subscriptions": [],
            "transactions": [
                {"id": 21, "user_id": 2, "type": "deposit", "amount_kopeks": 300000, "payment_method": "yookassa",
                 "external_id": "yk-21", "is_completed": true,
                 "created_at": "2026-11-27T10:00:00+00:00", "completed_at": "2026-11-27T10:01:00+00:00"},
                {"id": 22, "user_id": 1, "type": "referral_reward", "amount_kopeks": 90000, "is_completed": true,
                 "created_at": "2026-11-27T10:01:00+00:00"},
                {"id": 23, "user_id": 3, "type": "deposit", "amount_kopeks": 290000, "payment_method": "cryptobot",
                 "is_completed": true, "created_at": "2026-11-28T09:00:00+00:00", "completed_at": "2026-11-28T09:00:30+00:00"},
                {"id": 24, "user_id": 2, "type": "referral_reward", "amount_kopeks": 87000, "is_completed": true,
                 "created_at": "2026-11-28T09:00:30+00:00"},
                {"id": 25, "user_id": 1, "type": "referral_reward", "amount_kopeks": 29000, "is_completed": true,
                 "created_at": "2026-11-28T09:00:30+00:00"}
            ],
            "referral_earnings": [
                {"id": 101, "user_id": 1, "referral_id": 2, "amount_kopeks": 90000, "reason": "referral_commission_topup",
                 "referral_transaction_id": 21, "created_at": "2026-11-27T10:01:00+00:00"},
                {"id": 102, "user_id": 2, "referral_id": 3, "amount_kopeks": 87000, "reason": "referral_commission_topup",
                 "reward_type": "money", "level": 1, "referral_transaction_id": 23, "created_at": "2026-11-28T09:00:30+00:00"},
                {"id": 103, "user_id": 1, "referral_id": 3, "amount_kopeks": 29000, "reason": "referral_commission_topup",
                 "reward_type": "money", "level": 2, "referral_transaction_id": 23, "created_at": "2026-11-28T09:00:30+00:00"},
                {"id": 104, "user_id": 1, "referral_id": 2, "amount_kopeks": 0, "reason": "referral_registration_pending",
                 "created_at": "2026-08-03T10:00:00+00:00"},
                {"id": 105, "user_id": 2, "referral_id": 1, "amount_kopeks": 0, "reason": "referral_days_bonus",
                 "reward_type": "days", "days_granted": 7, "created_at": "2026-08-03T10:00:00+00:00"},
                {"id": 106, "user_id": 1, "referral_id": 2, "amount_kopeks": 0, "reason": "referral_days_reward",
                 "reward_type": "days", "days_granted": 10, "created_at": "2026-08-03T10:00:00+00:00"},
                {"id": 107, "user_id": 9, "referral_id": 2, "amount_kopeks": 15000, "reason": "referral_commission_topup",
                 "created_at": "2026-10-01T10:00:00+00:00"}
            ]
        },
        "associations": {}
    });
    if !earnings && let Some(tables) = data["data"].as_object_mut() {
        tables.remove("referral_earnings");
    }
    bedolaga_archive(&data)
}

async fn exec(env: &Env, sql: &str) {
    let mut conn = env.services.store().conn().await.unwrap();
    sqlx::query(sql).execute(conn.conn()).await.unwrap();
}

async fn live_payment(env: &Env, client: i64) -> i64 {
    let currency = env.services.settings().currency;
    let total = Money::new(10_000, currency);
    let mut conn = env.services.store().conn().await.unwrap();
    let order = conn
        .orders()
        .create(&NewOrder {
            client_id: ClientId(client),
            subscription_id: None,
            kind: OrderKind::TopUp,
            intent: PurchaseIntent::TopUp { amount: total },
            quote: Quote {
                currency,
                lines: Vec::new(),
                subtotal: total,
                discount: Money::zero(currency),
                total,
                stars: None,
                days: 0,
                extra_devices: 0,
            },
            snapshot: None,
        })
        .await
        .unwrap();
    let payment = conn
        .payments()
        .create(&NewPayment {
            order_id: order.id,
            client_id: ClientId(client),
            provider: ProviderId::from("platega"),
            method: None,
            amount: Amount::new(10_000, PayCurrency::from(currency)),
            expires_at: None,
        })
        .await
        .unwrap();
    conn.payments()
        .transition(payment.id, PaymentStatus::Paid, Some("tx-live"), None)
        .await
        .unwrap();
    payment.id.0
}

async fn imported_payments_earn_nothing(env: &Env, source: Source) {
    let s = &env.services;
    exec(
        env,
        "UPDATE payments SET paid_at = now() - interval '1 day' WHERE provider_payload ? 'imported'",
    )
    .await;
    assert!(
        scalar(s, WOULD_EARN).await > 0,
        "{source:?}: в копии есть оплаты приглашённых, которые воркер мог бы взять"
    );
    let ctx = s.module_context();
    let report = sn_modules::catalog::referral::settle(&ctx, 1000)
        .await
        .unwrap();
    assert_eq!(
        report.payments, 0,
        "{source:?}: старый бот уже начислил за эти оплаты"
    );
    assert_eq!(
        scalar(s, "SELECT count(*) FROM referral_credits").await,
        0,
        "{source:?}"
    );
    assert_eq!(
        scalar(
            s,
            "SELECT count(*) FROM balance_entries WHERE wallet = 'referral'"
        )
        .await,
        0,
        "{source:?}"
    );

    let invited = scalar(
        s,
        "SELECT min(l.client_id) FROM referral_links l JOIN clients r ON r.id = l.referrer_id \
         WHERE r.status = 'active' AND r.deleted_at IS NULL",
    )
    .await;
    let fresh = live_payment(env, invited).await;
    let report = sn_modules::catalog::referral::settle(&ctx, 1000)
        .await
        .unwrap();
    assert_eq!(report.payments, 1, "{source:?}: новая оплата приглашённого");
    assert!(
        scalar(
            s,
            &format!("SELECT count(*) FROM referral_credits WHERE payment_id = {fresh}")
        )
        .await
            > 0,
        "{source:?}: за новую оплату бонус начислен"
    );
    assert_eq!(
        scalar(
            s,
            &format!("SELECT count(*) FROM referral_credits WHERE payment_id <> {fresh}")
        )
        .await,
        0,
        "{source:?}"
    );
}

async fn checked(bytes: &[u8], source: Source) {
    let Some(env) = env().await else { return };
    let admin = owner(&env.services).await;
    let (preview, _) = import(&env, bytes, Some(admin)).await;
    assert_eq!(preview.detected, source);
    imported_payments_earn_nothing(&env, source).await;
}

#[tokio::test]
async fn оплаты_из_старой_stealthnet_не_дают_реферальный_бонус_второй_раз() {
    checked(&stealthnet_dump(true), Source::Stealthnet).await;
}

#[tokio::test]
async fn оплаты_из_бота_бедолаги_не_дают_реферальный_бонус_второй_раз() {
    checked(&bedolaga_referrals(), Source::Bedolaga).await;
}

#[tokio::test]
async fn оплаты_из_remnawave_telegram_shop_не_дают_реферальный_бонус_второй_раз() {
    checked(SHOP, Source::TelegramShop).await;
}

#[tokio::test]
async fn оплаты_из_chill_не_дают_реферальный_бонус_второй_раз() {
    checked(CHILL_PG, Source::Chill).await;
}

#[tokio::test]
async fn оплаты_из_remnashop_не_дают_реферальный_бонус_второй_раз() {
    checked(REMNASHOP, Source::Remnashop).await;
}

#[tokio::test]
async fn оплаты_из_minishop_не_дают_реферальный_бонус_второй_раз() {
    let Some(env) = env().await else { return };
    let admin = owner(&env.services).await;
    let dir = std::env::temp_dir().join(format!("sn-ref-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("minishop-20261118-09-40.zip");
    std::fs::write(&path, MINISHOP).unwrap();
    let (legacy, _): (Legacy, _) = read_file(&path, None).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(legacy.source, Source::Minishop);
    import_legacy(&env, &legacy, Some(admin), runs::StartOptions::default()).await;
    imported_payments_earn_nothing(&env, Source::Minishop).await;
}

async fn client_of(env: &Env, telegram: i64) -> ClientId {
    ClientId(
        scalar(
            &env.services,
            &format!(
                "SELECT client_id FROM client_identities WHERE kind = 'telegram' AND value = '{telegram}'"
            ),
        )
        .await,
    )
}

fn rub(minor: i64) -> Money {
    Money::new(minor, Currency::Rub)
}

#[tokio::test]
async fn заработанное_в_боте_бедолаги_видно_после_переноса() {
    use sn_modules::catalog::referral::{overview, settle};
    let Some(env) = env().await else { return };
    let admin = owner(&env.services).await;
    let s = &env.services;
    let (preview, outcome) = import(&env, &bedolaga_referrals(), Some(admin)).await;
    assert_eq!(preview.counts.referral_credits, 3);
    assert_eq!(outcome.counts.referral_credits, 3);
    let skipped = |code: &str| {
        preview
            .skipped
            .iter()
            .find(|x| x.code == code)
            .map_or(0, |x| x.count)
    };
    assert_eq!(skipped("referral_credits_lost"), 1);
    assert_eq!(skipped("referral_days"), 1);

    let anna = client_of(&env, 4101).await;
    let lena = client_of(&env, 4102).await;
    let oleg = client_of(&env, 4103).await;
    let ctx = s.module_context();
    let anna_view = overview(&ctx, anna).await.unwrap();
    assert_eq!(
        anna_view.earned,
        rub(119_000),
        "как «Заработано» в боте Бедолаги"
    );
    assert_eq!(
        anna_view.balance,
        rub(0),
        "реферальная часть баланса осталась в основном"
    );
    assert_eq!(overview(&ctx, lena).await.unwrap().earned, rub(87_000));
    assert_eq!(overview(&ctx, oleg).await.unwrap().earned, rub(0));

    let mut conn = s.store().conn().await.unwrap();
    let totals = conn.referrals().totals(anna, Currency::Rub).await.unwrap();
    assert_eq!(
        (totals.earned, totals.imported),
        (rub(119_000), rub(119_000))
    );
    let page = PageRequest::new(None, None);
    let invited = conn
        .referrals()
        .invited(anna, Currency::Rub, page)
        .await
        .unwrap();
    let bonuses: Vec<(ClientId, Money)> = invited
        .items
        .iter()
        .map(|i| (i.client_id, i.bonus))
        .collect();
    assert_eq!(bonuses, vec![(lena, rub(90_000))]);
    let invited = conn
        .referrals()
        .invited(lena, Currency::Rub, page)
        .await
        .unwrap();
    let bonuses: Vec<(ClientId, Money)> = invited
        .items
        .iter()
        .map(|i| (i.client_id, i.bonus))
        .collect();
    assert_eq!(bonuses, vec![(oleg, rub(87_000))]);
    drop(conn);

    let (_, again) = import(&env, &bedolaga_referrals(), Some(admin)).await;
    assert_eq!(again.counts.referral_credits, 0, "повтор не задваивает");
    assert_eq!(
        scalar(s, "SELECT count(*) FROM legacy_referral_credits").await,
        3
    );
    assert_eq!(overview(&ctx, anna).await.unwrap().earned, rub(119_000));

    let fresh = live_payment(&env, lena.0).await;
    settle(&ctx, 1000).await.unwrap();
    assert!(
        scalar(
            s,
            &format!("SELECT count(*) FROM referral_credits WHERE payment_id = {fresh}")
        )
        .await
            > 0
    );
    let anna_view = overview(&ctx, anna).await.unwrap();
    assert_eq!(
        anna_view.earned,
        rub(122_000),
        "новые бонусы прибавляются к перенесённым"
    );
    assert_eq!(anna_view.balance, rub(3_000));
    let mut conn = s.store().conn().await.unwrap();
    let totals = conn.referrals().totals(anna, Currency::Rub).await.unwrap();
    assert_eq!(
        (totals.earned, totals.imported),
        (rub(122_000), rub(119_000))
    );
}

#[tokio::test]
async fn копия_бедолаги_перенесённая_ещё_раз_добавляет_только_начисления() {
    use sn_modules::catalog::referral::overview;
    let Some(env) = env().await else { return };
    let admin = owner(&env.services).await;
    let s = &env.services;
    let (_, first) = import(&env, &bedolaga_copy(false), Some(admin)).await;
    assert_eq!(first.counts.referral_credits, 0);
    let anna = client_of(&env, 4101).await;
    let ctx = s.module_context();
    assert_eq!(overview(&ctx, anna).await.unwrap().earned, rub(0));
    let state = [
        "SELECT COALESCE(sum(delta_minor), 0) FROM balance_entries",
        "SELECT count(*) FROM balance_entries",
        "SELECT count(*) FROM payments",
        "SELECT count(*) FROM referral_links",
        "SELECT count(*) FROM clients",
    ];
    let mut before = Vec::new();
    for sql in state {
        before.push(scalar(s, sql).await);
    }

    let (_, again) = import(&env, &bedolaga_copy(true), Some(admin)).await;
    assert_eq!(again.created, 0);
    assert_eq!(again.counts.payments, 0);
    assert_eq!(again.counts.referrals, 0);
    assert_eq!(again.counts.referral_credits, 3);
    let mut after = Vec::new();
    for sql in state {
        after.push(scalar(s, sql).await);
    }
    assert_eq!(before, after, "балансы, платежи, связи и клиенты те же");
    assert_eq!(overview(&ctx, anna).await.unwrap().earned, rub(119_000));
}
