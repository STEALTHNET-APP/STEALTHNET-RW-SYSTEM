use super::*;
use crate::checkout::testkit::*;
use crate::checkout::{Channel, CheckoutRequest, CheckoutResult};
use crate::referral_links::SectionSees;
use crate::remna_sync::RemnaWebhookResult;
use sn_domain::ids::RemnaUserId;
use sn_domain::payment::Payment;
use sn_domain::subscription::{AutoRenewState, RemnaLink, SubscriptionKind};
use sn_domain::tariff::Tariff;
use sn_modules::catalog::analytics::facts;
use sn_modules::catalog::referral::{self, ReferralModule};
use sn_modules::catalog::utm::{self, GroupBy, UtmRow};
use sn_payments::{PaymentRef, ProviderStatus, WebhookOutcome, WebhookReply};
use sn_remnawave::RemnaUser;
use sn_remnawave::fake::{Fault, user_webhook};
use sn_remnawave::webhook::{events, sign};
use sn_store::{NewSubscription, PRIVATE_AUDIT_KEYS};
use std::sync::Arc;
use std::time::Duration;

const ADMIN: Actor = Actor::Admin(AdminId(1));
const GONE_TELEGRAM: i64 = 9_100_002;
const GONE_EMAIL: &str = "gone@example.com";

async fn scalar(kit: &Kit, sql: &str, id: i64) -> i64 {
    sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(kit.services.store().pool())
        .await
        .unwrap()
}

async fn inserted(kit: &Kit, sql: &str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(kit.services.store().pool())
        .await
        .unwrap()
}

async fn trial(kit: &Kit, client_id: ClientId) -> Subscription {
    let id = kit
        .services
        .checkout()
        .start_trial(client_id, None)
        .await
        .unwrap();
    kit.services.fulfillment().run(id).await.unwrap();
    subscription(&kit.services, &order(&kit.services, id).await).await
}

async fn bought(kit: &Kit, client_id: ClientId, tariff: &Tariff) -> (Subscription, Payment) {
    let started = kit
        .services
        .checkout()
        .start(
            client_id,
            &CheckoutRequest {
                cart: cart(tariff, 30, None),
                provider: TEST_PAY.into(),
                method: None,
                channel: Channel::Cabinet,
                return_url: None,
            },
        )
        .await
        .unwrap();
    let CheckoutResult::Redirect {
        order_id,
        payment_id,
        ..
    } = started
    else {
        panic!("ожидался счёт: {started:?}");
    };
    let payment = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.payments().by_public_id(payment_id).await.unwrap()
    };
    kit.services
        .inbox()
        .apply_outcome(
            TEST_PAY,
            &WebhookOutcome {
                event_key: format!("paid:{}", payment.id),
                payment: Some(PaymentRef::Payment(payment.id)),
                provider_txid: payment
                    .provider_txid
                    .clone()
                    .or_else(|| Some(format!("tx-{}", payment.id))),
                status: ProviderStatus::Paid,
                amount: Some(payment.amount),
                saved_method: None,
                reply: WebhookReply::ok(),
                signal: None,
            },
        )
        .await
        .unwrap();
    let placed = order_by_public_id(&kit.services, order_id).await;
    kit.services.fulfillment().run(placed.id).await.unwrap();
    (
        subscription(&kit.services, &order(&kit.services, placed.id).await).await,
        payment,
    )
}

async fn closed_with_user(kit: &Kit, id: ClientId, sample: &RemnaUser) -> RemnaUser {
    let mut user = sample.clone();
    user.id = RemnaUserId(sample.id.0 + 1_000);
    user.username = format!("sn_closed_{}", id.0);
    user.short_uuid = format!("closed{}", id.0);
    kit.remna.insert_user(user.clone());
    let mut conn = kit.services.store().conn().await.unwrap();
    let sub = conn
        .subscriptions()
        .create(&NewSubscription {
            client_id: id,
            tariff_id: None,
            kind: SubscriptionKind::Manual,
            extra_devices: 0,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap();
    conn.subscriptions()
        .link_remna(
            sub.id,
            &RemnaLink {
                user_id: user.id,
                username: user.username.clone(),
                short_uuid: Some(user.short_uuid.clone()),
            },
        )
        .await
        .unwrap();
    sqlx::query("UPDATE subscriptions SET ended_at = now() - interval '40 days' WHERE id = $1")
        .bind(sub.id.0)
        .execute(conn.conn())
        .await
        .unwrap();
    user
}

#[derive(Debug, PartialEq)]
struct Takings {
    utm: Vec<UtmRow>,
    analytics: Vec<(i64, i64, i64)>,
    revenue: (i64, i64, i64, i64),
}

async fn takings(kit: &Kit) -> Takings {
    let currency = kit.services.settings().currency;
    let mut conn = kit.services.store().conn().await.unwrap();
    let utm = utm::report(&mut conn, currency, None, None, GroupBy::Source)
        .await
        .unwrap();
    facts::rebuild_all(&mut conn, currency).await.unwrap();
    let analytics = sqlx::query_as(
        "SELECT payment_id, client_id, amount_minor FROM analytics_payments ORDER BY payment_id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    let stats = conn
        .subscriptions()
        .dashboard_in(
            kit.services.now(),
            currency,
            kit.services.settings().remna_offset(),
        )
        .await
        .unwrap();
    Takings {
        utm,
        analytics,
        revenue: (
            stats.revenue_today_minor,
            stats.revenue_7d_minor,
            stats.revenue_30d_minor,
            stats.payments_today,
        ),
    }
}

async fn earnings(kit: &Kit, id: ClientId) -> (i64, i64, i64) {
    let section = kit
        .services
        .referral_links()
        .section(id, SectionSees::ALL, None)
        .await
        .unwrap();
    let money = section.money.unwrap();
    (
        money.earned.minor,
        money.balance.minor,
        section.invited_count,
    )
}

async fn private_audit(kit: &Kit, id: ClientId) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE ((entity_kind = 'client' AND entity_id = $1) \
         OR (actor_kind = 'client' AND actor_id = $1)) \
         AND (details ?| $2::text[] OR (actor_kind = 'client' AND ip IS NOT NULL))",
    )
    .bind(id.0)
    .bind(&PRIVATE_AUDIT_KEYS[..])
    .fetch_one(kit.services.store().pool())
    .await
    .unwrap()
}

async fn leftovers(kit: &Kit, id: ClientId) -> Vec<(String, i64)> {
    let checks: [(&str, &str); 29] = [
        (
            "audit_log.disconnected",
            "SELECT count(*) FROM audit_log WHERE actor_kind = 'client' AND actor_id = $1 \
             AND details::text LIKE '%hw-gone%'",
        ),
        (
            "roulette_spins",
            "SELECT count(*) FROM roulette_spins WHERE client_id = $1",
        ),
        (
            "roulette_tickets",
            "SELECT count(*) FROM roulette_tickets WHERE client_id = $1",
        ),
        (
            "contest_entries",
            "SELECT count(*) FROM contest_entries WHERE client_id = $1",
        ),
        (
            "tickets",
            "SELECT count(*) FROM tickets WHERE client_id = $1",
        ),
        (
            "ticket_files",
            "SELECT count(*) FROM ticket_files WHERE client_id = $1",
        ),
        (
            "ai_support_log",
            "SELECT count(*) FROM ai_support_log WHERE client_id = $1",
        ),
        (
            "trial_claims",
            "SELECT count(*) FROM trial_claims WHERE client_id = $1",
        ),
        (
            "trial_variant_claims",
            "SELECT count(*) FROM trial_variant_claims WHERE client_id = $1",
        ),
        (
            "notifications_sent",
            "SELECT count(*) FROM notifications_sent WHERE client_id = $1",
        ),
        (
            "client_sessions",
            "SELECT count(*) FROM client_sessions WHERE client_id = $1",
        ),
        (
            "client_identities",
            "SELECT count(*) FROM client_identities WHERE client_id = $1",
        ),
        (
            "referral_codes",
            "SELECT count(*) FROM referral_codes WHERE client_id = $1",
        ),
        (
            "referral_aliases",
            "SELECT count(*) FROM referral_aliases WHERE client_id = $1 OR referrer_id = $1",
        ),
        (
            "promo_codes",
            "SELECT count(*) FROM promo_codes WHERE owner_client_id = $1 AND active",
        ),
        (
            "telegram_bonuses",
            "SELECT count(*) FROM telegram_bonuses WHERE client_id = $1",
        ),
        (
            "client_consents",
            "SELECT count(*) FROM client_consents WHERE client_id = $1",
        ),
        (
            "bot_consents",
            "SELECT count(*) FROM bot_consents WHERE telegram_id = 9100002",
        ),
        (
            "channel_members",
            "SELECT count(*) FROM channel_members WHERE telegram_id = 9100002",
        ),
        (
            "broadcast_unsubscribes",
            "SELECT count(*) FROM broadcast_unsubscribes WHERE lower(email) = 'gone@example.com'",
        ),
        (
            "broadcast_recipients",
            "SELECT count(*) FROM broadcast_recipients WHERE client_id = $1 \
             AND (chat_id > 0 OR email LIKE '%@%' OR state = 'pending')",
        ),
        (
            "remna_links",
            "SELECT count(*) FROM subscriptions WHERE client_id = $1 AND remna_user_id IS NOT NULL",
        ),
        (
            "domain_events",
            "SELECT count(*) FROM domain_events WHERE client_id = $1 \
             AND kind = 'client_telegram_linked' AND payload ->> 'telegram_id' <> '0'",
        ),
        (
            "clients",
            "SELECT count(*) FROM clients WHERE id = $1 AND (note IS NOT NULL OR purged_at IS NULL)",
        ),
        (
            "remna_snapshots",
            "SELECT count(*) FROM remna_snapshots n JOIN subscriptions s ON s.id = n.subscription_id \
             WHERE s.client_id = $1",
        ),
        (
            "client_utm",
            "SELECT 1 - count(*) FROM client_utm WHERE client_id = $1",
        ),
        (
            "auto_broadcast_codes",
            "SELECT count(*) FROM auto_broadcast_codes WHERE client_id = $1",
        ),
        (
            "client_discounts",
            "SELECT count(*) FROM client_discounts WHERE client_id = $1",
        ),
        (
            "client_tariff_blocks",
            "SELECT count(*) FROM client_tariff_blocks WHERE client_id = $1",
        ),
    ];
    let mut found = Vec::new();
    for (name, sql) in checks {
        let rows = scalar(kit, sql, id.0).await;
        if rows != 0 {
            found.push((name.to_string(), rows));
        }
    }
    let private = private_audit(kit, id).await;
    if private != 0 {
        found.push(("audit_log".into(), private));
    }
    found
}

async fn personal_data(kit: &Kit, gone: ClientId, trial_sub: &Subscription) {
    let pool = kit.services.store().pool();
    sqlx::query(
        "INSERT INTO client_identities (client_id, kind, value, verified) VALUES ($1, 'email', $2, true)",
    )
    .bind(gone.0)
    .bind(GONE_EMAIL)
    .execute(pool)
    .await
    .unwrap();
    for sql in [
        "INSERT INTO trial_claims (kind, value, client_id) VALUES ('email', 'gone@example.com', $1)",
        "INSERT INTO trial_variant_claims (kind, value, variant, client_id) VALUES ('email', 'gone@example.com', 1, $1)",
        "INSERT INTO telegram_bonuses (client_id, telegram_id, amount_minor, currency) VALUES ($1, 9100002, 100, 'USD')",
        "INSERT INTO bot_consents (telegram_id, version) VALUES (9100002, 'v1')",
        "INSERT INTO client_consents (client_id, version, channel, ip, user_agent) \
         VALUES ($1, 'v1', 'site', '203.0.113.7', 'Safari')",
        "INSERT INTO channel_members (telegram_id, chat_id, member) VALUES (9100002, -100500, true)",
        "INSERT INTO broadcast_unsubscribes (email, client_id) VALUES ('gone@example.com', $1)",
        "INSERT INTO notifications_sent (client_id, kind, cycle_key) VALUES ($1, 'expiring', 'c1')",
        "INSERT INTO client_sessions (client_id, token_hash, channel, ip, user_agent, expires_at, telegram_id) \
         VALUES ($1, '\\x0102', 'cabinet', '203.0.113.7', 'Safari', now() + interval '1 day', 9100002)",
        "INSERT INTO client_utm (client_id, source, start_param, registration_source) \
         VALUES ($1, 'tiktok', 's_tiktok', 'bot') ON CONFLICT (client_id) DO NOTHING",
        "INSERT INTO promo_codes (code, kind, percent, owner_client_id) VALUES ('GONE10', 'percent', 10, $1)",
        "UPDATE clients SET note = 'звонил 12.11, телефон +7 900 000-00-00' WHERE id = $1",
        "INSERT INTO audit_log (actor_kind, actor_id, action, entity_kind, entity_id, details, ip) \
         VALUES ('client', $1, 'client.email_linked', 'client', $1, \
         '{\"email\": \"gone@example.com\", \"channel\": \"cabinet\"}', '203.0.113.7')",
        "INSERT INTO audit_log (actor_kind, actor_id, action, entity_kind, entity_id, details) \
         VALUES ('client', $1, 'subscription.reissue_link', 'client', $1, \
         '{\"disconnected\": [{\"hwid\": \"hw-gone\", \"title\": \"iPhone\"}]}')",
        "INSERT INTO domain_events (kind, client_id, payload) \
         VALUES ('client_telegram_linked', $1, jsonb_build_object('client_id', $1, 'telegram_id', 9100002))",
    ] {
        sqlx::query(sql).bind(gone.0).execute(pool).await.unwrap();
    }
    let ticket = scalar(
        kit,
        "INSERT INTO tickets (client_id, channel, subject) VALUES ($1, 'bot', 'Не работает') RETURNING id",
        gone.0,
    )
    .await;
    let message: i64 = sqlx::query_scalar(
        "INSERT INTO ticket_messages (ticket_id, author, body) \
         VALUES ($1, 'client', 'мой номер +7 900 000-00-00') RETURNING id",
    )
    .bind(ticket)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO ticket_files (ticket_id, message_id, author, client_id, name, mime, size, data) \
         VALUES ($1, $2, 'client', $3, 'screen.png', 'image/png', 3, '\\x010203')",
    )
    .bind(ticket)
    .bind(message)
    .bind(gone.0)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO ai_support_log (ticket_id, client_id, outcome) VALUES ($1, $2, 'answered')",
    )
    .bind(ticket)
    .bind(gone.0)
    .execute(pool)
    .await
    .unwrap();
    let ticket_id = scalar(
        kit,
        "INSERT INTO roulette_tickets (client_id) VALUES ($1) RETURNING id",
        gone.0,
    )
    .await;
    sqlx::query(
        "INSERT INTO roulette_spins (client_id, request_id, source, ticket_id, config_version, sector, prize, label, state) \
         VALUES ($1, gen_random_uuid(), 'purchase', $2, 1, 0, '{}', '7 дней', 'issued')",
    )
    .bind(gone.0)
    .bind(ticket_id)
    .execute(pool)
    .await
    .unwrap();
    let contest = inserted(
        kit,
        "INSERT INTO contests (title, prize, winners, starts_at, ends_at, seed, seed_hash) \
         VALUES ('Розыгрыш', '{}', 1, now() - interval '2 days', now() - interval '1 day', \
         decode(repeat('00', 32), 'hex'), 'h') RETURNING id",
    )
    .await;
    sqlx::query("INSERT INTO contest_entries (contest_id, client_id) VALUES ($1, $2)")
        .bind(contest)
        .bind(gone.0)
        .execute(pool)
        .await
        .unwrap();
    let broadcast = inserted(
        kit,
        "INSERT INTO broadcasts (text, audience) VALUES ('Скидка', '{}') RETURNING id",
    )
    .await;
    sqlx::query(
        "INSERT INTO broadcast_recipients (broadcast_id, client_id, chat_id) VALUES ($1, $2, 9100002)",
    )
    .bind(broadcast)
    .bind(gone.0)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "WITH rule AS (INSERT INTO auto_broadcasts (trigger, amount, channel, text) \
             VALUES ('lapsed', 30, 'bot', 'Скидка') RETURNING id), \
         batch AS (INSERT INTO broadcasts (text, audience, status, rule_id, rule_day, rule_version, rule_locale) \
             SELECT 'Скидка', '{}', 'done', id, current_date, 1, 'ru' FROM rule RETURNING id), \
         code AS (INSERT INTO promo_codes (code, kind, percent, owner_client_id) \
             VALUES ('SALE-GONE', 'percent', 20, $1) RETURNING id) \
         INSERT INTO auto_broadcast_codes (broadcast_id, client_id, rule_id, percent, days, state, promo_id, issued_at) \
         SELECT batch.id, $1, rule.id, 20, 7, 'sent', code.id, now() FROM rule, batch, code",
    )
    .bind(gone.0)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO client_discounts (client_id, percent, once, source, reason) \
         VALUES ($1, 15, true, 'admin', 'Перешёл от друга')",
    )
    .bind(gone.0)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO client_tariff_blocks (client_id, tariff_id, reason) \
         SELECT $1, id, 'Раздавал доступ' FROM tariffs ORDER BY id LIMIT 1",
    )
    .bind(gone.0)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO referral_withdrawals (client_id, amount_minor, currency, method, details, bank, recipient, status, decided_at) \
         VALUES ($1, 500, $2, 'card', '4111111111111111', 'Банк Пример', 'Иван П.', 'paid', now())",
    )
    .bind(gone.0)
    .bind(kit.services.settings().currency.code())
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO remna_snapshots (subscription_id, telegram_id, email) VALUES ($1, 9100002, 'gone@example.com')",
    )
    .bind(trial_sub.id.0)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn удалённый_клиент_возвращается_новым_а_оплаты_и_рефералы_остаются() {
    let Some(kit) = kit_with(vec![Arc::new(ReferralModule)]).await else {
        return;
    };
    let tariff = standard(&kit.services).await;
    let ctx = kit.services.module_context();
    let inviter = client(&kit.services, 9_100_001).await;
    let invite = {
        let mut conn = kit.services.store().conn().await.unwrap();
        referral::ensure_code(&mut conn, inviter).await.unwrap()
    };
    let gone = client(&kit.services, GONE_TELEGRAM).await;
    assert!(
        referral::link_by_start_param(&ctx, gone, &format!("ref_{invite}"))
            .await
            .unwrap()
    );
    let own = {
        let mut conn = kit.services.store().conn().await.unwrap();
        referral::ensure_code(&mut conn, gone).await.unwrap()
    };
    let friend = client(&kit.services, 9_100_003).await;
    assert!(
        referral::link_by_start_param(&ctx, friend, &format!("ref_{own}"))
            .await
            .unwrap()
    );

    let trial_sub = trial(&kit, gone).await;
    let (paid_sub, payment) = bought(&kit, gone, &tariff).await;
    referral::accrue(
        &ctx,
        payment.id,
        gone,
        payment.amount,
        &ProviderId::from(TEST_PAY),
    )
    .await
    .unwrap();
    let paid_user = remna_user(&kit, &paid_sub).await;
    let closed_user = closed_with_user(&kit, gone, &paid_user).await;
    personal_data(&kit, gone, &trial_sub).await;
    sqlx::query(
        "INSERT INTO referral_aliases (client_id, referrer_id, alias, shown_name) \
         VALUES ($1, $2, 4827, 'Марина'), ($3, $1, 5120, NULL)",
    )
    .bind(gone.0)
    .bind(inviter.0)
    .bind(friend.0)
    .execute(kit.services.store().pool())
    .await
    .unwrap();

    let earned = earnings(&kit, inviter).await;
    assert!(
        earned.0 > 0,
        "пригласивший должен получить начисление: {earned:?}"
    );
    let before = takings(&kit).await;
    assert_eq!(before.utm.len(), 1, "{:?}", before.utm);
    assert_eq!(before.utm[0].paying_clients, 1);
    assert!(before.revenue.2 > 0, "{before:?}");
    let payments = scalar(
        &kit,
        "SELECT count(*) FROM payments WHERE client_id = $1",
        gone.0,
    )
    .await;
    assert!(payments > 0);

    kit.services.clients().delete(gone, ADMIN).await.unwrap();

    assert_eq!(leftovers(&kit, gone).await, Vec::<(String, i64)>::new());
    assert!(
        kit.remna.user(closed_user.id).is_none(),
        "пользователь закрытой подписки остался в Remnawave"
    );
    assert!(
        kit.remna.user(paid_user.id).is_none(),
        "пользователь оплаченной подписки остался в Remnawave"
    );
    assert_eq!(
        scalar(
            &kit,
            "SELECT count(*) FROM referral_withdrawals WHERE client_id = $1 \
             AND amount_minor = 500 AND bank IS NULL AND recipient IS NULL",
            gone.0
        )
        .await,
        1
    );
    assert_eq!(takings(&kit).await, before);
    assert_eq!(
        scalar(
            &kit,
            "SELECT count(*) FROM payments WHERE client_id = $1",
            gone.0
        )
        .await,
        payments
    );
    assert_eq!(earnings(&kit, inviter).await, earned);
    let section = kit
        .services
        .referral_links()
        .section(inviter, SectionSees::ALL, None)
        .await
        .unwrap();
    let listed = section
        .invited
        .items
        .iter()
        .find(|i| i.client.client_id == gone)
        .expect("удалённый остаётся в приглашённых");
    assert!(listed.deleted);
    let friends = kit
        .services
        .referral_links()
        .section(friend, SectionSees::ALL, None)
        .await
        .unwrap();
    let their = friends
        .inviter
        .expect("у приглашённого остаётся пригласивший");
    assert_eq!(their.client.client_id, gone);
    assert!(their.deleted);
    let stranger = client(&kit.services, 9_100_004).await;
    assert!(
        !referral::link_by_start_param(&ctx, stranger, &format!("ref_{own}"))
            .await
            .unwrap(),
        "старая ссылка удалённого больше никого не приводит"
    );
    let entries = deleted_audit(&kit, gone).await;
    assert_eq!(entries.len(), 1);

    let back = client(&kit.services, GONE_TELEGRAM).await;
    assert_ne!(back, gone);
    let history = kit
        .services
        .clients()
        .history(back, PageRequest::new(Some(100), None), true)
        .await
        .unwrap();
    assert!(
        history.items.iter().all(|item| !matches!(
            item.record,
            HistoryRecord::Payment { .. } | HistoryRecord::Order { .. }
        )),
        "{:?}",
        history.items
    );
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        let stats = conn
            .clients()
            .card_stats(back, kit.services.settings().currency)
            .await
            .unwrap();
        assert_eq!(stats.payments_count, 0);
        assert_eq!(stats.paid_total_minor, 0);
        assert!(stats.referrer.is_none());
    }
    assert_eq!(leftovers_of_new(&kit, back).await, 0);
    assert!(kit.services.checkout().trial_open(back).await.unwrap());
    let again = trial(&kit, back).await;
    assert_eq!(again.client_id, back);
    kit.db.cleanup().await;
}

async fn deleted_audit(kit: &Kit, id: ClientId) -> Vec<serde_json::Value> {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.audit()
        .for_entity("client", id.0, 50)
        .await
        .unwrap()
        .into_iter()
        .filter(|record| record.action == "client.deleted")
        .map(|record| record.details)
        .collect()
}

async fn leftovers_of_new(kit: &Kit, id: ClientId) -> i64 {
    scalar(
        kit,
        "SELECT (SELECT count(*) FROM roulette_spins WHERE client_id = $1) \
         + (SELECT count(*) FROM tickets WHERE client_id = $1) \
         + (SELECT count(*) FROM contest_entries WHERE client_id = $1) \
         + (SELECT count(*) FROM payments WHERE client_id = $1) \
         + (SELECT count(*) FROM client_utm WHERE client_id = $1) \
         + (SELECT count(*) FROM referral_links WHERE client_id = $1)",
        id.0,
    )
    .await
}

async fn old_style_delete(kit: &Kit, id: ClientId, ago: &str) {
    sqlx::query(&format!(
        "UPDATE clients SET deleted_at = now() - interval '{ago}' WHERE id = $1"
    ))
    .bind(id.0)
    .execute(kit.services.store().pool())
    .await
    .unwrap();
    sqlx::query("DELETE FROM client_identities WHERE client_id = $1")
        .bind(id.0)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
}

async fn claim(kit: &Kit, id: ClientId, telegram: i64) {
    sqlx::query("INSERT INTO trial_claims (kind, value, client_id) VALUES ('telegram', $1, $2)")
        .bind(telegram.to_string())
        .bind(id.0)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO bot_consents (telegram_id, version) VALUES ($1, 'v1') ON CONFLICT DO NOTHING",
    )
    .bind(telegram)
    .execute(kit.services.store().pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO roulette_spins (client_id, request_id, source, config_version, sector, prize, label, state) \
         VALUES ($1, gen_random_uuid(), 'free', 1, 0, '{}', 'Пусто', 'empty')",
    )
    .bind(id.0)
    .execute(kit.services.store().pool())
    .await
    .unwrap();
}

async fn consent(kit: &Kit, telegram: i64) -> i64 {
    scalar(
        kit,
        "SELECT count(*) FROM bot_consents WHERE telegram_id = $1",
        telegram,
    )
    .await
}

async fn claims(kit: &Kit, id: ClientId) -> i64 {
    scalar(
        kit,
        "SELECT count(*) FROM trial_claims WHERE client_id = $1",
        id.0,
    )
    .await
}

#[tokio::test]
async fn дочистка_ранее_удалённых_идёт_пачками_и_повтор_ничего_не_меняет() {
    let Some(kit) = kit().await else { return };
    let alive = client(&kit.services, 9_200_001).await;
    claim(&kit, alive, 9_200_001).await;
    let plain = client(&kit.services, 9_200_002).await;
    claim(&kit, plain, 9_200_002).await;
    old_style_delete(&kit, plain, "3 days").await;
    let returned = client(&kit.services, 9_200_003).await;
    claim(&kit, returned, 9_200_003).await;
    old_style_delete(&kit, returned, "3 days").await;
    let comeback = client(&kit.services, 9_200_003).await;
    assert_ne!(comeback, returned);
    let moved = client(&kit.services, 9_200_004).await;
    claim(&kit, moved, 9_200_004).await;
    old_style_delete(&kit, moved, "1 day").await;
    let holder = client(&kit.services, 9_200_005).await;
    sqlx::query(
        "INSERT INTO client_identities (client_id, kind, value, verified, created_at) \
         VALUES ($1, 'telegram', '9200004', true, now() - interval '2 days')",
    )
    .bind(holder.0)
    .execute(kit.services.store().pool())
    .await
    .unwrap();
    assert!(!kit.services.checkout().trial_open(comeback).await.unwrap());

    let first = kit
        .services
        .clients()
        .purge_deleted(1, Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(first.clients, 1);
    assert!(first.more);
    let rest = kit
        .services
        .clients()
        .purge_deleted(2, Duration::from_secs(20))
        .await
        .unwrap();
    assert_eq!(rest.clients, 2);
    assert!(!rest.more);

    assert_eq!(claims(&kit, plain).await, 0);
    assert_eq!(consent(&kit, 9_200_002).await, 0);
    assert_eq!(claims(&kit, returned).await, 0);
    assert_eq!(
        consent(&kit, 9_200_003).await,
        1,
        "согласие вернувшегося остаётся"
    );
    assert!(kit.services.checkout().trial_open(comeback).await.unwrap());
    assert_eq!(
        claims(&kit, moved).await,
        1,
        "пробный, взятый с Telegram, который ещё до удаления перешёл живому клиенту, не возвращается"
    );
    assert_eq!(consent(&kit, 9_200_004).await, 1);
    assert!(!kit.services.checkout().trial_open(holder).await.unwrap());
    for id in [plain, returned, moved] {
        assert_eq!(
            scalar(
                &kit,
                "SELECT count(*) FROM roulette_spins WHERE client_id = $1",
                id.0
            )
            .await,
            0
        );
    }
    assert_eq!(claims(&kit, alive).await, 1);
    assert_eq!(consent(&kit, 9_200_001).await, 1);
    assert_eq!(
        scalar(
            &kit,
            "SELECT count(*) FROM roulette_spins WHERE client_id = $1",
            alive.0
        )
        .await,
        1
    );
    assert_eq!(
        scalar(
            &kit,
            "SELECT count(*) FROM clients WHERE purged_at IS NOT NULL AND id <> $1",
            alive.0
        )
        .await,
        3
    );

    let snapshot: Vec<(i64, Option<chrono::DateTime<chrono::Utc>>)> =
        sqlx::query_as("SELECT id, purged_at FROM clients ORDER BY id")
            .fetch_all(kit.services.store().pool())
            .await
            .unwrap();
    let again = kit
        .services
        .clients()
        .purge_deleted(500, Duration::from_secs(20))
        .await
        .unwrap();
    assert_eq!(again, PurgeRun::default());
    let after: Vec<(i64, Option<chrono::DateTime<chrono::Utc>>)> =
        sqlx::query_as("SELECT id, purged_at FROM clients ORDER BY id")
            .fetch_all(kit.services.store().pool())
            .await
            .unwrap();
    assert_eq!(after, snapshot);
    kit.db.cleanup().await;
}

async fn closed_and_deleted(kit: &Kit, telegram: i64, tariff: &Tariff) -> (ClientId, Subscription) {
    let id = client(&kit.services, telegram).await;
    let sub = provision(kit, id, tariff, 30).await;
    sqlx::query("UPDATE subscriptions SET ended_at = now() WHERE id = $1")
        .bind(sub.id.0)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    old_style_delete(kit, id, "1 day").await;
    (id, sub)
}

async fn linked(kit: &Kit, sub: &Subscription) -> bool {
    scalar(
        kit,
        "SELECT count(*) FROM subscriptions WHERE id = $1 AND remna_user_id IS NOT NULL",
        sub.id.0,
    )
    .await
        == 1
}

#[tokio::test]
async fn пользователи_remnawave_ранее_удалённых_удаляются_а_чужие_остаются() {
    let Some(kit) = kit().await else { return };
    let tariff = standard(&kit.services).await;
    let alive = client(&kit.services, 9_300_001).await;
    let alive_sub = provision(&kit, alive, &tariff, 30).await;
    let alive_user = remna_user(&kit, &alive_sub).await;
    let (_, own) = closed_and_deleted(&kit, 9_300_002, &tariff).await;
    let own_user = remna_user(&kit, &own).await;
    let (_, taken) = closed_and_deleted(&kit, 9_300_003, &tariff).await;
    let mut stranger = remna_user(&kit, &taken).await;
    stranger.username = "someone_else".into();
    stranger.short_uuid = "foreign-short".into();
    kit.remna.insert_user(stranger.clone());

    kit.remna.fail_on("delete_user", Fault::Unavailable);
    let failed = kit
        .services
        .clients()
        .drop_remna_leftovers(None, REMNA_BATCH)
        .await
        .unwrap();
    assert!(failed.error.is_some(), "{failed:?}");
    assert_eq!((failed.deleted, failed.failed, failed.forgotten), (0, 1, 0));
    assert!(kit.remna.user(own_user.id).is_some());
    assert!(linked(&kit, &own).await, "при сбое связь не забывается");
    assert!(
        linked(&kit, &taken).await,
        "Remnawave не отвечает: до следующих пользователей очередь не доходит"
    );

    kit.remna.fail_on("get_user", Fault::ServerError);
    let skipped = kit
        .services
        .clients()
        .drop_remna_leftovers(None, REMNA_BATCH)
        .await
        .unwrap();
    assert!(skipped.error.is_some(), "{skipped:?}");
    assert_eq!(
        (
            skipped.deleted,
            skipped.foreign,
            skipped.forgotten,
            skipped.failed
        ),
        (0, 1, 1, 1),
        "ошибка на одном пользователе не держит остальных"
    );
    assert!(kit.remna.user(own_user.id).is_some());
    assert!(linked(&kit, &own).await);
    assert!(!linked(&kit, &taken).await);

    let cleanup = kit
        .services
        .clients()
        .drop_remna_leftovers(None, REMNA_BATCH)
        .await
        .unwrap();
    assert_eq!(
        cleanup,
        RemnaCleanup {
            deleted: 1,
            forgotten: 1,
            ..RemnaCleanup::default()
        }
    );
    assert!(kit.remna.user(own_user.id).is_none());
    assert_eq!(
        kit.remna.user(stranger.id).map(|u| u.username),
        Some(stranger.username.clone())
    );
    assert!(!linked(&kit, &own).await);
    assert!(!linked(&kit, &taken).await);
    assert!(kit.remna.user(alive_user.id).is_some());
    assert!(linked(&kit, &alive_sub).await);
    let idle = kit
        .services
        .clients()
        .drop_remna_leftovers(None, REMNA_BATCH)
        .await
        .unwrap();
    assert_eq!(idle, RemnaCleanup::default());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn удаление_не_ломается_когда_remnawave_не_отвечает_после_закрытия() {
    let Some(kit) = kit().await else { return };
    let tariff = standard(&kit.services).await;
    let id = client(&kit.services, 9_400_001).await;
    let closed = provision(&kit, id, &tariff, 30).await;
    let closed_user = remna_user(&kit, &closed).await;
    sqlx::query("UPDATE subscriptions SET ended_at = now() WHERE id = $1")
        .bind(closed.id.0)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    kit.remna.fail_on("get_user", Fault::Unavailable);
    kit.services.clients().delete(id, ADMIN).await.unwrap();
    assert!(kit.remna.user(closed_user.id).is_some());
    assert!(linked(&kit, &closed).await);
    assert_eq!(
        scalar(
            &kit,
            "SELECT count(*) FROM clients WHERE id = $1 AND purged_at IS NOT NULL",
            id.0
        )
        .await,
        1
    );
    let later = kit
        .services
        .clients()
        .drop_remna_leftovers(None, REMNA_BATCH)
        .await
        .unwrap();
    assert_eq!(later.deleted, 1);
    assert!(kit.remna.user(closed_user.id).is_none());
    assert!(!linked(&kit, &closed).await);
    kit.db.cleanup().await;
}

const HOOK_SECRET: &str = "0123456789abcdef0123456789abcdef";

async fn hook(kit: &Kit, event: &str, user: &RemnaUser, minute: i64) -> i64 {
    let at = Utc::now() - chrono::Duration::minutes(minute);
    let body = user_webhook(event, user, at);
    let accepted = kit
        .services
        .remna_sync()
        .accept_webhook(Some(&sign(HOOK_SECRET, &body)), &body)
        .await
        .unwrap();
    match accepted {
        RemnaWebhookResult::Accepted { event_id } => event_id,
        other => panic!("{other:?}"),
    }
}

async fn journal(kit: &Kit, user: &RemnaUser) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM remna_events WHERE subject_kind = 'user' AND subject_id = $1",
    )
    .bind(user.id.to_string())
    .fetch_one(kit.services.store().pool())
    .await
    .unwrap()
}

#[tokio::test]
async fn записи_remnawave_удаляются_вместе_с_клиентом() {
    let Some(kit) = kit().await else { return };
    kit.services
        .set_remna_webhook_secret(Some(HOOK_SECRET.into()));
    let sync = kit.services.remna_sync();
    let tariff = standard(&kit.services).await;
    let gone = client(&kit.services, 9_400_001).await;
    let sub = provision(&kit, gone, &tariff, 30).await;
    let user = remna_user(&kit, &sub).await;
    let closed = closed_with_user(&kit, gone, &user).await;
    let alive = client(&kit.services, 9_400_002).await;
    let alive_sub = provision(&kit, alive, &tariff, 30).await;
    let alive_user = remna_user(&kit, &alive_sub).await;

    for (minute, owner) in [(9, &user), (8, &closed), (7, &alive_user)] {
        let id = hook(&kit, events::USER_MODIFIED, owner, minute).await;
        sync.process_event(id).await.unwrap();
    }
    let pending = hook(&kit, events::USER_ENABLED, &user, 6).await;
    let alive_before = journal(&kit, &alive_user).await;
    assert!(alive_before > 0);
    assert!(journal(&kit, &user).await > 0);
    assert!(journal(&kit, &closed).await > 0);

    kit.services.clients().delete(gone, ADMIN).await.unwrap();
    assert_eq!(journal(&kit, &user).await, 0);
    assert_eq!(journal(&kit, &closed).await, 0);
    assert_eq!(journal(&kit, &alive_user).await, alive_before);
    sync.process_event(pending).await.unwrap();

    let late = hook(&kit, events::USER_DELETED, &user, 1).await;
    assert_eq!(journal(&kit, &user).await, 1);
    sync.process_event(late).await.unwrap();
    assert_eq!(journal(&kit, &user).await, 0);

    let other = hook(&kit, events::USER_DELETED, &alive_user, 0).await;
    sync.process_event(other).await.unwrap();
    assert_eq!(journal(&kit, &alive_user).await, alive_before + 1);
    kit.db.cleanup().await;
}
