use crate::error::StoreResult;
use chrono::{DateTime, Duration, Utc};
use sn_domain::client::LINKED_WITHOUT_CODE;
use sn_domain::email_bonus::address_key;
use sn_domain::ids::ClientId;
use sqlx::PgConnection;

const NETWORK_KEPT: Duration = Duration::days(1);

pub(super) fn mark_hash(kind: &str, value: &str) -> String {
    format!("sha256(convert_to({kind} || ':' || {value}, 'UTF8'))")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BonusMark {
    Channel,
    Telegram,
}

impl BonusMark {
    const fn as_str(self) -> &'static str {
        match self {
            BonusMark::Channel => "channel_bonus",
            BonusMark::Telegram => "telegram_bonus",
        }
    }
}

pub struct AccountMarksRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> AccountMarksRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        AccountMarksRepo { conn }
    }

    pub async fn leave(
        &mut self,
        client_id: ClientId,
        any_subscription: bool,
        at: DateTime<Utc>,
    ) -> StoreResult<()> {
        let hash = mark_hash("h.kind", "h.value");
        sqlx::query(&format!(
            "WITH own AS (SELECT kind, value FROM client_identities WHERE client_id = $1 \
                 AND NOT (kind = 'email' AND NOT verified AND meta ? '{LINKED_WITHOUT_CODE}')), \
             claims AS (SELECT t.kind, t.value, -1 AS variant FROM trial_claims t \
                     WHERE t.client_id = $1 OR (t.kind, t.value) IN (SELECT kind, value FROM own) \
                 UNION SELECT v.kind, v.value, v.variant FROM trial_variant_claims v \
                     WHERE v.client_id = $1 OR (v.kind, v.value) IN (SELECT kind, value FROM own)), \
             variants AS (SELECT variant FROM claims \
                 UNION SELECT COALESCE(d.trial_variant, -1) FROM app_devices d \
                     WHERE d.client_id = $1 AND d.trial_started_at IS NOT NULL \
                 UNION SELECT -1 WHERE $2 AND EXISTS (SELECT 1 FROM subscriptions s WHERE s.client_id = $1)), \
             holders AS (SELECT kind, value FROM own UNION SELECT kind, value FROM claims) \
             INSERT INTO account_marks (kind, hash, variant, left_at) \
             SELECT 'trial', {hash}, v.variant, $3 FROM holders h CROSS JOIN variants v \
             ON CONFLICT (kind, hash, variant) DO UPDATE SET left_at = excluded.left_at"
        ))
        .bind(client_id.0)
        .bind(any_subscription)
        .bind(at)
        .execute(&mut *self.conn)
        .await?;
        let hash = mark_hash("'telegram'", "h.telegram");
        sqlx::query(&format!(
            "WITH taken AS (SELECT 'channel_bonus' AS kind, telegram_id::text AS telegram \
                     FROM channel_bonuses WHERE client_id = $1 \
                 UNION ALL SELECT 'telegram_bonus', telegram_id::text FROM telegram_bonuses WHERE client_id = $1), \
             holders AS (SELECT kind, telegram FROM taken \
                 UNION SELECT t.kind, i.value FROM taken t \
                     JOIN client_identities i ON i.client_id = $1 AND i.kind = 'telegram') \
             INSERT INTO account_marks (kind, hash, left_at) SELECT h.kind, {hash}, $2 FROM holders h \
             ON CONFLICT (kind, hash, variant) DO UPDATE SET left_at = excluded.left_at"
        ))
        .bind(client_id.0)
        .bind(at)
        .execute(&mut *self.conn)
        .await?;
        sqlx::query("UPDATE email_bonuses SET client_id = NULL WHERE client_id = $1")
            .bind(client_id.0)
            .execute(&mut *self.conn)
            .await?;
        self.leave_device(client_id, at).await
    }

    async fn leave_device(&mut self, client_id: ClientId, at: DateTime<Utc>) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO app_device_marks AS m (device_hash, fingerprint_hash, network_hash, trial_at, \
                 free_started_at, free_refresh_at, free_used_bytes, left_at) \
             SELECT d.device_hash, d.fingerprint_hash, \
                 CASE WHEN d.trial_started_at > $3 THEN d.network_hash END, \
                 COALESCE(d.trial_started_at, \
                     (SELECT max(t.claimed_at) FROM trial_claims t WHERE t.client_id = d.client_id), \
                     (SELECT max(v.claimed_at) FROM trial_variant_claims v WHERE v.client_id = d.client_id)), \
                 f.period_started_at, f.refresh_at, COALESCE(f.spent_bytes + f.traffic_used_bytes, 0), $2 \
             FROM app_devices d LEFT JOIN app_free_access f ON f.client_id = d.client_id \
                 AND f.status IN ('idle', 'active') AND f.period_started_at IS NOT NULL AND f.refresh_at > $2 \
             WHERE d.client_id = $1 \
             ON CONFLICT (device_hash) DO UPDATE SET \
                 fingerprint_hash = COALESCE(excluded.fingerprint_hash, m.fingerprint_hash), \
                 network_hash = COALESCE(excluded.network_hash, m.network_hash), \
                 trial_at = COALESCE(excluded.trial_at, m.trial_at), \
                 free_started_at = excluded.free_started_at, free_refresh_at = excluded.free_refresh_at, \
                 free_used_bytes = excluded.free_used_bytes, left_at = excluded.left_at",
        )
        .bind(client_id.0)
        .bind(at)
        .bind(at - NETWORK_KEPT)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn forget_networks(&mut self, now: DateTime<Utc>) -> StoreResult<u64> {
        let cleared = sqlx::query(
            "UPDATE app_device_marks SET network_hash = NULL \
             WHERE network_hash IS NOT NULL AND (trial_at IS NULL OR trial_at <= $1)",
        )
        .bind(now - NETWORK_KEPT)
        .execute(&mut *self.conn)
        .await?;
        Ok(cleared.rows_affected())
    }

    pub async fn forget(&mut self, client_id: ClientId) -> StoreResult<()> {
        let hash = mark_hash("i.kind", "i.value");
        sqlx::query(&format!(
            "DELETE FROM account_marks m USING client_identities i WHERE i.client_id = $1 \
             AND m.kind IN ('trial', 'channel_bonus', 'telegram_bonus') AND m.hash = {hash}"
        ))
        .bind(client_id.0)
        .execute(&mut *self.conn)
        .await?;
        let emails: Vec<String> = sqlx::query_scalar(
            "SELECT value FROM client_identities WHERE client_id = $1 AND kind = 'email'",
        )
        .bind(client_id.0)
        .fetch_all(&mut *self.conn)
        .await?;
        if !emails.is_empty() {
            let keys: Vec<String> = emails.iter().map(|email| address_key(email)).collect();
            sqlx::query(
                "DELETE FROM email_bonuses b USING unnest($1::text[]) k(address) \
                 WHERE b.client_id IS NULL AND b.address_hash = sha256(convert_to(k.address, 'UTF8'))",
            )
            .bind(&keys)
            .execute(&mut *self.conn)
            .await?;
        }
        sqlx::query(
            "DELETE FROM app_device_marks m USING app_devices d WHERE d.client_id = $1 \
             AND (m.device_hash = d.device_hash OR m.fingerprint_hash = d.fingerprint_hash)",
        )
        .bind(client_id.0)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn bonus_taken(&mut self, bonus: BonusMark, telegram_id: i64) -> StoreResult<bool> {
        let hash = mark_hash("'telegram'", "$2::text");
        Ok(sqlx::query_scalar(&format!(
            "SELECT EXISTS (SELECT 1 FROM account_marks WHERE kind = $1 AND hash = {hash})"
        ))
        .bind(bonus.as_str())
        .bind(telegram_id.to_string())
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn device_had_trial(
        &mut self,
        device_hash: &[u8],
        fingerprint_hash: Option<&[u8]>,
    ) -> StoreResult<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM app_device_marks WHERE trial_at IS NOT NULL \
             AND (device_hash = $1 OR fingerprint_hash = $2))",
        )
        .bind(device_hash)
        .bind(fingerprint_hash)
        .fetch_one(&mut *self.conn)
        .await?)
    }
}
