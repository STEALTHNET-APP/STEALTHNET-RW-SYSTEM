use super::account_marks::mark_hash;
use crate::error::StoreResult;
use sn_domain::client::IdentityKind;
use sn_domain::ids::{ClientId, SubscriptionId};
use sqlx::PgConnection;

pub struct TrialsRepo<'c> {
    conn: &'c mut PgConnection,
}

fn split(identities: &[(IdentityKind, String)]) -> (Vec<&'static str>, Vec<String>) {
    identities
        .iter()
        .map(|(kind, value)| (kind.as_str(), value.clone()))
        .unzip()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrialRecords {
    pub all: bool,
    pub variants: Vec<u32>,
    pub earlier: Vec<Option<String>>,
}

impl<'c> TrialsRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        TrialsRepo { conn }
    }

    pub async fn was_claimed(
        &mut self,
        client_id: ClientId,
        identities: &[(IdentityKind, String)],
    ) -> StoreResult<bool> {
        let (kinds, values) = split(identities);
        let hash = mark_hash("i.kind", "i.value");
        Ok(sqlx::query_scalar(&format!(
            "SELECT EXISTS (SELECT 1 FROM trial_claims t JOIN unnest($1::text[], $2::text[]) AS i(kind, value) \
                 ON t.kind = i.kind AND t.value = i.value) \
                 OR EXISTS (SELECT 1 FROM trial_claims t WHERE t.client_id = $3) \
                 OR EXISTS (SELECT 1 FROM app_devices d WHERE d.client_id = $3 AND d.trial_started_at IS NOT NULL) \
                 OR EXISTS (SELECT 1 FROM trial_variant_claims v JOIN unnest($1::text[], $2::text[]) AS i(kind, value) \
                     ON v.kind = i.kind AND v.value = i.value) \
                 OR EXISTS (SELECT 1 FROM trial_variant_claims v WHERE v.client_id = $3) \
                 OR EXISTS (SELECT 1 FROM subscriptions s WHERE s.client_id = $3 AND s.deleted_by_client_at IS NOT NULL) \
                 OR EXISTS (SELECT 1 FROM account_marks m JOIN unnest($1::text[], $2::text[]) AS i(kind, value) \
                     ON m.kind = 'trial' AND m.hash = {hash})"
        ))
        .bind(&kinds)
        .bind(&values)
        .bind(client_id.0)
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn claim(
        &mut self,
        client_id: ClientId,
        identities: &[(IdentityKind, String)],
    ) -> StoreResult<bool> {
        if identities.is_empty() {
            return Ok(false);
        }
        let (kinds, values) = split(identities);
        let hash = mark_hash("o.kind", "o.value");
        let done = sqlx::query(&format!(
            "INSERT INTO trial_claims (kind, value, client_id) \
             SELECT kind, value, $3 FROM unnest($1::text[], $2::text[]) AS i(kind, value) \
             WHERE NOT EXISTS (SELECT 1 FROM trial_claims t WHERE t.client_id = $3) \
             AND NOT EXISTS (SELECT 1 FROM app_devices d WHERE d.client_id = $3 AND d.trial_started_at IS NOT NULL) \
             AND NOT EXISTS (SELECT 1 FROM trial_variant_claims v WHERE v.client_id = $3) \
             AND NOT EXISTS (SELECT 1 FROM trial_variant_claims v JOIN unnest($1::text[], $2::text[]) AS o(kind, value) \
                 ON v.kind = o.kind AND v.value = o.value) \
             AND NOT EXISTS (SELECT 1 FROM account_marks m JOIN unnest($1::text[], $2::text[]) AS o(kind, value) \
                 ON m.kind = 'trial' AND m.hash = {hash}) \
             ON CONFLICT (kind, value) DO NOTHING"
        ))
        .bind(&kinds)
        .bind(&values)
        .bind(client_id.0)
        .execute(&mut *self.conn)
        .await?;
        Ok(done.rows_affected() as usize == identities.len())
    }

    pub async fn used(
        &mut self,
        client_id: ClientId,
        identities: &[(IdentityKind, String)],
    ) -> StoreResult<TrialRecords> {
        let (kinds, values) = split(identities);
        let hash = mark_hash("i.kind", "i.value");
        let (all, variants, earlier): (bool, Vec<i32>, Vec<Option<String>>) = sqlx::query_as(&format!(
            "SELECT EXISTS (SELECT 1 FROM app_devices d WHERE d.client_id = $3 \
                     AND d.trial_started_at IS NOT NULL AND d.trial_variant IS NULL) \
                 OR EXISTS (SELECT 1 FROM account_marks m JOIN unnest($1::text[], $2::text[]) AS i(kind, value) \
                     ON m.kind = 'trial' AND m.hash = {hash} WHERE m.variant < 0), \
             ARRAY(SELECT v.variant FROM trial_variant_claims v JOIN unnest($1::text[], $2::text[]) AS i(kind, value) \
                     ON v.kind = i.kind AND v.value = i.value \
                 UNION SELECT v.variant FROM trial_variant_claims v WHERE v.client_id = $3 \
                 UNION SELECT d.trial_variant FROM app_devices d WHERE d.client_id = $3 \
                     AND d.trial_started_at IS NOT NULL AND d.trial_variant IS NOT NULL \
                 UNION SELECT m.variant FROM account_marks m JOIN unnest($1::text[], $2::text[]) AS i(kind, value) \
                     ON m.kind = 'trial' AND m.hash = {hash} WHERE m.variant >= 0), \
             ARRAY(SELECT CASE WHEN t.client_id = $3 THEN (SELECT o.snapshot ->> 'name' FROM orders o \
                         WHERE o.client_id = $3 AND o.kind = 'trial' AND o.created_at = t.claimed_at \
                         ORDER BY o.id LIMIT 1) END \
                 FROM trial_claims t WHERE t.client_id = $3 \
                     OR (t.kind, t.value) IN (SELECT i.kind, i.value FROM unnest($1::text[], $2::text[]) AS i(kind, value)))"
        ))
        .bind(&kinds)
        .bind(&values)
        .bind(client_id.0)
        .fetch_one(&mut *self.conn)
        .await?;
        Ok(TrialRecords {
            all,
            earlier,
            variants: variants
                .into_iter()
                .filter_map(|id| u32::try_from(id).ok())
                .collect(),
        })
    }

    pub async fn claim_variant(
        &mut self,
        client_id: ClientId,
        identities: &[(IdentityKind, String)],
        variant: u32,
        used: &[u32],
    ) -> StoreResult<bool> {
        let Ok(wanted) = i32::try_from(variant) else {
            return Ok(false);
        };
        if identities.is_empty() || used.contains(&variant) {
            return Ok(false);
        }
        let taken: Vec<i32> = used
            .iter()
            .filter_map(|id| i32::try_from(*id).ok())
            .chain([wanted])
            .collect();
        let (kinds, values) = split(identities);
        let written: Vec<i32> = sqlx::query_scalar(
            "INSERT INTO trial_variant_claims (kind, value, variant, client_id) \
             SELECT i.kind, i.value, v.id, $4 \
             FROM unnest($1::text[], $2::text[]) AS i(kind, value) CROSS JOIN unnest($3::integer[]) AS v(id) \
             ON CONFLICT (kind, value, variant) DO NOTHING RETURNING variant",
        )
        .bind(&kinds)
        .bind(&values)
        .bind(&taken)
        .bind(client_id.0)
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(written.iter().filter(|id| **id == wanted).count() == identities.len())
    }

    pub async fn names_of(
        &mut self,
        subscriptions: &[SubscriptionId],
    ) -> StoreResult<Vec<(SubscriptionId, String)>> {
        let ids: Vec<i64> = subscriptions.iter().map(|id| id.0).collect();
        let rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT DISTINCT ON (subscription_id) subscription_id, snapshot ->> 'name' FROM orders \
             WHERE subscription_id = ANY($1) AND kind = 'trial' AND status = 'fulfilled' \
                 AND snapshot ->> 'name' IS NOT NULL \
             ORDER BY subscription_id, id DESC",
        )
        .bind(&ids)
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(id, name)| (SubscriptionId(id), name))
            .collect())
    }
}
