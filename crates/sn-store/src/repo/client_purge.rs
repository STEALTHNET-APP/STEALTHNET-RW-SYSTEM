use super::audit::audit_entity;
use super::clients::ClientsRepo;
use crate::error::StoreResult;
use sn_domain::ids::{ClientId, RemnaUserId, SubscriptionId};

pub const PRIVATE_AUDIT_KEYS: [&str; 22] = [
    "email",
    "previous",
    "address",
    "account",
    "login",
    "telegram",
    "telegram_id",
    "telegram_ids",
    "telegram_id_before",
    "telegram_user_id",
    "username",
    "first_name",
    "last_name",
    "remna_username",
    "ip",
    "user_agent",
    "hwid",
    "disconnected",
    "text",
    "chat",
    "chat_id",
    "legacy_user_id",
];

pub const DELETED_RECIPIENT: &str = "клиент удалён";

const BY_FREE_TELEGRAM: [&str; 6] = [
    "DELETE FROM bot_consents WHERE telegram_id = ANY($1)",
    "DELETE FROM bot_dialogs WHERE chat_id = ANY($1)",
    "DELETE FROM multi_bot_dialogs WHERE chat_id = ANY($1)",
    "DELETE FROM bot_maintenance_notices WHERE chat_id = ANY($1)",
    "DELETE FROM channel_members WHERE telegram_id = ANY($1)",
    "DELETE FROM channel_reminders WHERE telegram_id = ANY($1)",
];

const BY_FREE_EMAIL: [&str; 4] = [
    "DELETE FROM broadcast_unsubscribes WHERE lower(email) = ANY($1)",
    "DELETE FROM client_login_requests WHERE lower(email) = ANY($1)",
    "DELETE FROM email_signups WHERE lower(email) = ANY($1)",
    "DELETE FROM site_signups WHERE lower(address) = ANY($1)",
];

const HELD_SINCE: &str = "SELECT 1 FROM client_identities i JOIN clients c ON c.id = i.client_id \
     AND c.deleted_at IS NULL WHERE i.created_at <= x.deleted_at";

const BY_CLIENT: [&str; 74] = [
    "DELETE FROM client_credentials t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM client_consents t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM client_sessions t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM client_passwords t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM client_photos t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM client_access_codes t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM client_bots t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM client_login_requests t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM oauth_requests t USING unnest($1::bigint[]) d(id) \
     WHERE t.client_id = d.id OR t.result_client_id = d.id",
    "DELETE FROM site_signups t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM app_links t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM device_links t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM guest_purchases t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM app_devices t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM saved_payment_methods t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM notifications_sent t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM auto_broadcast_cases t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM auto_broadcast_tariffs t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM broadcast_unsubscribes t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM broadcast_list_clients t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM broadcast_site_clients t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM broadcast_site_marks t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM client_news_reads t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM client_site_notices t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM antibot_marks t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM antibot_events t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM antibot_checks t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM traffic_exceeds t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM traffic_limit_rule_clients t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM node_quota_events t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM app_page_orders o USING subscriptions s \
     WHERE o.subscription_id = s.id AND s.client_id = ANY($1)",
    "DELETE FROM node_quota_orders o USING subscriptions s \
     WHERE o.subscription_id = s.id AND s.client_id = ANY($1)",
    "DELETE FROM node_quota_counters c USING subscriptions s \
     WHERE c.subscription_id = s.id AND s.client_id = ANY($1)",
    "DELETE FROM contest_entries t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM roulette_spins t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM roulette_tickets t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM ai_support_log t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM ticket_files t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM tickets t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM referral_codes t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM referral_aliases t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id OR t.referrer_id = d.id",
    "DELETE FROM promo_attempts t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM channel_bonus_hidden t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM email_reminders t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM telegram_reminders t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM email_bonuses t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM ext_module_rewards t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM ext_module_alerts t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM remna_transfer_notes t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM remna_snapshots n USING subscriptions s \
     WHERE n.subscription_id = s.id AND s.client_id = ANY($1)",
    "DELETE FROM automation_measures t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM automation_notices t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM automation_fires t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM auto_broadcast_codes t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM balance_operation_items t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM client_discounts t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM client_tariff_blocks t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM client_ips i USING subscriptions s \
     WHERE i.subscription_id = s.id AND s.client_id = ANY($1)",
    "DELETE FROM torrent_reports t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM torrent_measures t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM antishare_seen i USING subscriptions s \
     WHERE i.subscription_id = s.id AND s.client_id = ANY($1)",
    "DELETE FROM antishare_cases i USING subscriptions s \
     WHERE i.subscription_id = s.id AND s.client_id = ANY($1)",
    "DELETE FROM antishare_episodes i USING subscriptions s \
     WHERE i.subscription_id = s.id AND s.client_id = ANY($1)",
    "DELETE FROM antishare_watch i USING subscriptions s \
     WHERE i.subscription_id = s.id AND s.client_id = ANY($1)",
    "DELETE FROM antishare_devices i USING subscriptions s \
     WHERE i.subscription_id = s.id AND s.client_id = ANY($1)",
    "DELETE FROM antishare_skips t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM survey_invites t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM survey_optouts t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM leaving_asks t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM device_hits t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
    "DELETE FROM antishare_measures i USING subscriptions s \
     WHERE i.subscription_id = s.id AND s.client_id = ANY($1)",
    "DELETE FROM remna_events e USING subscriptions s \
     WHERE s.client_id = ANY($1) AND e.subject_kind = 'user' AND e.subject_id = s.remna_user_id::text",
    "DELETE FROM remna_events e USING app_free_access f \
     WHERE f.client_id = ANY($1) AND e.subject_kind = 'user' AND e.subject_id = f.remna_user_id::text",
    "DELETE FROM app_free_access f WHERE f.client_id = ANY($1) AND f.remna_user_id IS NULL",
];

const SCRUB: [&str; 11] = [
    "DELETE FROM promo_codes p WHERE p.owner_client_id = ANY($1) \
     AND NOT EXISTS (SELECT 1 FROM promo_redemptions r WHERE r.promo_id = p.id)",
    "UPDATE promo_codes SET active = false, disabled_at = COALESCE(disabled_at, now()) \
     WHERE owner_client_id = ANY($1) AND active",
    "UPDATE broadcast_recipients SET chat_id = CASE WHEN chat_id IS NULL THEN NULL ELSE -client_id END, \
     email = CASE WHEN email IS NULL THEN NULL ELSE 'deleted-' || client_id END \
     WHERE client_id = ANY($1) AND (chat_id IS DISTINCT FROM -client_id OR email IS DISTINCT FROM 'deleted-' || client_id)",
    "UPDATE subscriptions SET remna_username = NULL, short_uuid = NULL \
     WHERE client_id = ANY($1) AND remna_user_id IS NULL \
     AND (remna_username IS NOT NULL OR short_uuid IS NOT NULL)",
    "UPDATE domain_events SET payload = jsonb_set(payload, '{telegram_id}', '0') \
     WHERE client_id = ANY($1) AND kind = 'client_telegram_linked' \
     AND payload -> 'telegram_id' IS DISTINCT FROM '0'::jsonb",
    "UPDATE domain_events SET payload = jsonb_set(payload, '{reason}', 'null') \
     WHERE client_id = ANY($1) AND kind = 'client_blocked' AND payload ->> 'reason' IS NOT NULL",
    "UPDATE referral_withdrawals SET bank = NULL, recipient = NULL \
     WHERE client_id = ANY($1) AND decided_at IS NOT NULL AND (bank IS NOT NULL OR recipient IS NOT NULL)",
    "UPDATE payments SET provider_payload = provider_payload #- '{recurring,email}' \
     WHERE client_id = ANY($1) AND provider_payload #> '{recurring,email}' IS NOT NULL",
    "UPDATE provider_subscriptions SET email = '' \
     WHERE client_id = ANY($1) AND status IN ('cancelled', 'failed') AND email <> ''",
    "UPDATE provider_subscriptions SET check_at = now() + interval '30 days' \
     WHERE client_id = ANY($1) AND status = 'pending' AND check_at IS NULL",
    "UPDATE clients SET note = NULL, block_reason = NULL, receipt_email = NULL, purged_at = now() \
     WHERE id = ANY($1)",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PurgeReport {
    pub clients: u64,
    pub identities: u64,
    pub rows: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemnaLeftover {
    pub subscription_id: SubscriptionId,
    pub client_id: ClientId,
    pub user_id: RemnaUserId,
    pub username: Option<String>,
    pub short_uuid: Option<String>,
}

#[derive(sqlx::FromRow)]
struct LeftoverRow {
    id: i64,
    client_id: i64,
    remna_user_id: i64,
    remna_username: Option<String>,
    short_uuid: Option<String>,
}

#[derive(sqlx::FromRow)]
struct ValueRow {
    kind: String,
    value: String,
    held: bool,
}

impl<'c> ClientsRepo<'c> {
    pub async fn unpurged(&mut self, limit: i64) -> StoreResult<Vec<ClientId>> {
        let rows: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM clients WHERE deleted_at IS NOT NULL AND purged_at IS NULL ORDER BY id LIMIT $1",
        )
        .bind(limit.max(1))
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows.into_iter().map(ClientId).collect())
    }

    pub async fn purge(&mut self, ids: &[ClientId]) -> StoreResult<PurgeReport> {
        let wanted: Vec<i64> = ids.iter().map(|id| id.0).collect();
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM clients WHERE id = ANY($1) AND deleted_at IS NOT NULL ORDER BY id FOR UPDATE",
        )
        .bind(&wanted)
        .fetch_all(&mut *self.conn)
        .await?;
        if ids.is_empty() {
            return Ok(PurgeReport::default());
        }
        let mut report = PurgeReport {
            clients: ids.len() as u64,
            ..PurgeReport::default()
        };
        let values: Vec<ValueRow> = sqlx::query_as(
            "WITH v AS ( \
                 SELECT kind, value FROM client_identities WHERE client_id = ANY($1) AND kind IN ('telegram', 'email') \
                 UNION SELECT kind, value FROM trial_claims WHERE client_id = ANY($1) AND kind IN ('telegram', 'email') \
                 UNION SELECT kind, value FROM trial_variant_claims WHERE client_id = ANY($1) \
                     AND kind IN ('telegram', 'email') \
                 UNION SELECT 'telegram', telegram_id::text FROM channel_bonuses WHERE client_id = ANY($1) \
                 UNION SELECT 'telegram', telegram_id::text FROM telegram_bonuses WHERE client_id = ANY($1) \
                 UNION SELECT 'telegram', telegram_id::text FROM client_sessions \
                     WHERE client_id = ANY($1) AND telegram_id IS NOT NULL \
                 UNION SELECT 'telegram', chat_id::text FROM broadcast_recipients \
                     WHERE client_id = ANY($1) AND chat_id > 0 \
                 UNION SELECT 'email', lower(email) FROM broadcast_recipients \
                     WHERE client_id = ANY($1) AND email LIKE '%@%' \
                 UNION SELECT 'telegram', n.telegram_id::text FROM remna_snapshots n \
                     JOIN subscriptions s ON s.id = n.subscription_id \
                     WHERE s.client_id = ANY($1) AND n.telegram_id IS NOT NULL \
                 UNION SELECT 'email', lower(n.email) FROM remna_snapshots n \
                     JOIN subscriptions s ON s.id = n.subscription_id \
                     WHERE s.client_id = ANY($1) AND n.email IS NOT NULL \
                 UNION SELECT 'email', lower(email) FROM client_login_requests \
                     WHERE client_id = ANY($1) AND email IS NOT NULL \
                 UNION SELECT 'email', lower(address) FROM site_signups \
                     WHERE client_id = ANY($1) AND address IS NOT NULL \
                 UNION SELECT 'email', email FROM guest_purchases \
                     WHERE client_id = ANY($1) AND email IS NOT NULL \
                 UNION SELECT 'email', lower(receipt_email) FROM clients \
                     WHERE id = ANY($1) AND receipt_email IS NOT NULL) \
             SELECT v.kind, v.value, EXISTS (SELECT 1 FROM client_identities i \
                 JOIN clients c ON c.id = i.client_id AND c.deleted_at IS NULL \
                 WHERE i.kind = v.kind AND i.value = v.value) AS held \
             FROM v WHERE v.value <> ''",
        )
        .bind(&ids)
        .fetch_all(&mut *self.conn)
        .await?;
        let free_telegram: Vec<i64> = values
            .iter()
            .filter(|v| !v.held && v.kind == "telegram")
            .filter_map(|v| v.value.parse().ok())
            .collect();
        let free_email: Vec<String> = values
            .iter()
            .filter(|v| !v.held && v.kind == "email")
            .map(|v| v.value.clone())
            .collect();
        if !free_telegram.is_empty() {
            for sql in BY_FREE_TELEGRAM {
                report.rows += self.run(sql, &free_telegram).await?;
            }
        }
        if !free_email.is_empty() {
            for sql in BY_FREE_EMAIL {
                report.rows += sqlx::query(sql)
                    .bind(&free_email)
                    .execute(&mut *self.conn)
                    .await?
                    .rows_affected();
            }
        }
        let guarded = [
            format!(
                "DELETE FROM trial_claims t USING clients x WHERE x.id = ANY($1) AND t.client_id = x.id \
                 AND NOT EXISTS ({HELD_SINCE} AND i.kind = t.kind AND i.value = t.value)"
            ),
            format!(
                "DELETE FROM trial_variant_claims t USING clients x WHERE x.id = ANY($1) AND t.client_id = x.id \
                 AND NOT EXISTS ({HELD_SINCE} AND i.kind = t.kind AND i.value = t.value)"
            ),
            format!(
                "DELETE FROM channel_bonuses b USING clients x WHERE x.id = ANY($1) AND b.client_id = x.id \
                 AND NOT EXISTS ({HELD_SINCE} AND i.kind = 'telegram' AND i.value = b.telegram_id::text)"
            ),
            format!(
                "DELETE FROM telegram_bonuses b USING clients x WHERE x.id = ANY($1) AND b.client_id = x.id \
                 AND NOT EXISTS ({HELD_SINCE} AND i.kind = 'telegram' AND i.value = b.telegram_id::text)"
            ),
        ];
        for sql in &guarded {
            report.rows += self.run(sql, &ids).await?;
        }
        report.rows += sqlx::query(&format!(
            "UPDATE audit_log a SET details = a.details - $2::text[], \
                 ip = CASE WHEN a.actor_kind = 'client' THEN NULL ELSE a.ip END \
             WHERE a.id IN ( \
                 SELECT x.id FROM audit_log x WHERE (x.entity_kind, x.entity_id) IN ( \
                     SELECT '{client}', d.id FROM unnest($1::bigint[]) d(id) \
                     UNION ALL SELECT '{subscription}', id FROM subscriptions WHERE client_id = ANY($1) \
                     UNION ALL SELECT '{order}', id FROM orders WHERE client_id = ANY($1) \
                     UNION ALL SELECT '{payment}', id FROM payments WHERE client_id = ANY($1) \
                     UNION ALL SELECT '{ticket}', id FROM tickets WHERE client_id = ANY($1)) \
                 UNION SELECT x.id FROM audit_log x WHERE x.actor_kind = 'client' AND x.actor_id = ANY($1)) \
             AND (a.details ?| $2::text[] OR (a.actor_kind = 'client' AND a.ip IS NOT NULL))",
            client = audit_entity::CLIENT,
            subscription = audit_entity::SUBSCRIPTION,
            order = audit_entity::ORDER,
            payment = audit_entity::PAYMENT,
            ticket = audit_entity::TICKET,
        ))
        .bind(&ids)
        .bind(&PRIVATE_AUDIT_KEYS[..])
        .execute(&mut *self.conn)
        .await?
        .rows_affected();
        report.rows += sqlx::query(
            "UPDATE broadcast_recipients SET state = 'skipped', error = $2 \
             WHERE client_id = ANY($1) AND state = 'pending'",
        )
        .bind(&ids)
        .bind(DELETED_RECIPIENT)
        .execute(&mut *self.conn)
        .await?
        .rows_affected();
        for sql in BY_CLIENT.iter().chain(SCRUB.iter()) {
            report.rows += self.run(sql, &ids).await?;
        }
        report.identities = self.run(
            "DELETE FROM client_identities t USING unnest($1::bigint[]) d(id) WHERE t.client_id = d.id",
            &ids,
        )
        .await?;
        Ok(report)
    }

    async fn run(&mut self, sql: &str, ids: &[i64]) -> StoreResult<u64> {
        Ok(sqlx::query(sql)
            .bind(ids)
            .execute(&mut *self.conn)
            .await?
            .rows_affected())
    }

    pub async fn remna_leftovers(
        &mut self,
        client: Option<ClientId>,
        after: SubscriptionId,
        limit: i64,
    ) -> StoreResult<Vec<RemnaLeftover>> {
        let rows: Vec<LeftoverRow> = sqlx::query_as(
            "SELECT s.id, s.client_id, s.remna_user_id, s.remna_username, s.short_uuid \
             FROM subscriptions s JOIN clients c ON c.id = s.client_id \
             WHERE c.deleted_at IS NOT NULL AND s.remna_user_id IS NOT NULL AND s.ended_at IS NOT NULL \
             AND ($1::bigint IS NULL OR s.client_id = $1) AND s.id > $2 \
             ORDER BY s.id LIMIT $3",
        )
        .bind(client.map(|id| id.0))
        .bind(after.0)
        .bind(limit.max(1))
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| RemnaLeftover {
                subscription_id: SubscriptionId(row.id),
                client_id: ClientId(row.client_id),
                user_id: RemnaUserId(row.remna_user_id),
                username: row.remna_username,
                short_uuid: row.short_uuid,
            })
            .collect())
    }

    pub async fn forget_remna(&mut self, subscription: SubscriptionId) -> StoreResult<bool> {
        Ok(sqlx::query(
            "UPDATE subscriptions s SET remna_user_id = NULL, remna_username = NULL, short_uuid = NULL \
             FROM clients c WHERE s.id = $1 AND c.id = s.client_id AND c.deleted_at IS NOT NULL \
             AND s.ended_at IS NOT NULL",
        )
        .bind(subscription.0)
        .execute(&mut *self.conn)
        .await?
        .rows_affected()
            > 0)
    }
}
