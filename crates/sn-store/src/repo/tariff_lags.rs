use super::subscriptions::SubscriptionsRepo;
use crate::error::StoreResult;
use chrono::{DateTime, Utc};
use sn_domain::ids::{SubscriptionId, TariffId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TariffParts {
    pub squads: bool,
    pub traffic: bool,
    pub reset: bool,
    pub devices: bool,
    pub external: bool,
}

impl TariffParts {
    pub const NONE: TariffParts = TariffParts {
        squads: false,
        traffic: false,
        reset: false,
        devices: false,
        external: false,
    };

    pub const ALL: TariffParts = TariffParts {
        squads: true,
        traffic: true,
        reset: true,
        devices: true,
        external: true,
    };

    pub fn any(self) -> bool {
        self != TariffParts::NONE
    }

    pub fn with(self, other: TariffParts) -> TariffParts {
        self.pair(other, |a, b| a || b)
    }

    pub fn only(self, other: TariffParts) -> TariffParts {
        self.pair(other, |a, b| a && b)
    }

    pub fn without(self, other: TariffParts) -> TariffParts {
        self.pair(other, |a, b| a && !b)
    }

    fn pair(self, other: TariffParts, of: fn(bool, bool) -> bool) -> TariffParts {
        TariffParts {
            squads: of(self.squads, other.squads),
            traffic: of(self.traffic, other.traffic),
            reset: of(self.reset, other.reset),
            devices: of(self.devices, other.devices),
            external: of(self.external, other.external),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TariffLag {
    pub parts: TariffParts,
    pub marked_at: DateTime<Utc>,
}

#[derive(Default)]
struct Columns {
    ids: Vec<i64>,
    squads: Vec<bool>,
    traffic: Vec<bool>,
    reset: Vec<bool>,
    devices: Vec<bool>,
    external: Vec<bool>,
}

impl Columns {
    fn of(rows: impl Iterator<Item = (SubscriptionId, TariffParts)>) -> Columns {
        let mut columns = Columns::default();
        for (id, parts) in rows {
            columns.ids.push(id.0);
            columns.squads.push(parts.squads);
            columns.traffic.push(parts.traffic);
            columns.reset.push(parts.reset);
            columns.devices.push(parts.devices);
            columns.external.push(parts.external);
        }
        columns
    }
}

impl SubscriptionsRepo<'_> {
    pub async fn mark_tariff_lags(
        &mut self,
        tariff: TariffId,
        missed: &[(SubscriptionId, TariffParts)],
    ) -> StoreResult<()> {
        if missed.is_empty() {
            return Ok(());
        }
        let columns = Columns::of(missed.iter().copied());
        sqlx::query(
            "INSERT INTO tariff_lags AS l \
                 (subscription_id, tariff_id, squads, traffic, reset, devices, external, marked_at) \
             SELECT s.id, $1, m.squads, m.traffic, m.reset, m.devices, m.external, clock_timestamp() \
             FROM UNNEST($2::bigint[], $3::bool[], $4::bool[], $5::bool[], $6::bool[], $7::bool[]) \
                  AS m(id, squads, traffic, reset, devices, external) \
             JOIN subscriptions s ON s.id = m.id AND s.tariff_id = $1 ORDER BY s.id \
             ON CONFLICT (subscription_id) DO UPDATE SET tariff_id = $1, \
                 squads = EXCLUDED.squads OR (l.squads AND l.tariff_id = $1), \
                 traffic = EXCLUDED.traffic OR (l.traffic AND l.tariff_id = $1), \
                 reset = EXCLUDED.reset OR (l.reset AND l.tariff_id = $1), \
                 devices = EXCLUDED.devices OR (l.devices AND l.tariff_id = $1), \
                 external = EXCLUDED.external OR (l.external AND l.tariff_id = $1), \
                 marked_at = EXCLUDED.marked_at",
        )
        .bind(tariff.0)
        .bind(columns.ids)
        .bind(columns.squads)
        .bind(columns.traffic)
        .bind(columns.reset)
        .bind(columns.devices)
        .bind(columns.external)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn lag_behind_reset(&mut self, tariff: TariffId) -> StoreResult<()> {
        sqlx::query(
            "WITH behind AS (SELECT subscription_id FROM tariff_lags \
                 WHERE tariff_id = $1 AND traffic AND NOT reset ORDER BY subscription_id FOR UPDATE) \
             UPDATE tariff_lags l SET reset = true FROM behind b \
             WHERE l.subscription_id = b.subscription_id",
        )
        .bind(tariff.0)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn clear_tariff_lags(
        &mut self,
        sent: &[(SubscriptionId, TariffLag)],
    ) -> StoreResult<()> {
        if sent.is_empty() {
            return Ok(());
        }
        let columns = Columns::of(sent.iter().map(|(id, lag)| (*id, lag.parts)));
        let marked: Vec<DateTime<Utc>> = sent.iter().map(|(_, lag)| lag.marked_at).collect();
        sqlx::query(
            "WITH sent AS (SELECT m.* FROM tariff_lags l \
                 JOIN UNNEST($1::bigint[], $2::timestamptz[], $3::bool[], $4::bool[], $5::bool[], \
                             $6::bool[], $7::bool[]) \
                      AS m(id, marked_at, squads, traffic, reset, devices, external) \
                 ON m.id = l.subscription_id AND m.marked_at = l.marked_at \
                 ORDER BY l.subscription_id FOR UPDATE OF l) \
             UPDATE tariff_lags l SET squads = l.squads AND NOT m.squads, \
                 traffic = l.traffic AND NOT m.traffic, \
                 reset = l.reset AND NOT (m.reset OR m.traffic), \
                 devices = l.devices AND NOT m.devices, external = l.external AND NOT m.external \
             FROM sent m WHERE l.subscription_id = m.id",
        )
        .bind(&columns.ids)
        .bind(marked)
        .bind(columns.squads)
        .bind(columns.traffic)
        .bind(columns.reset)
        .bind(columns.devices)
        .bind(columns.external)
        .execute(&mut *self.conn)
        .await?;
        self.drop_empty_lags(&columns.ids).await
    }

    pub async fn forget_tariff_parts(
        &mut self,
        id: SubscriptionId,
        parts: TariffParts,
    ) -> StoreResult<()> {
        sqlx::query(
            "UPDATE tariff_lags SET squads = squads AND NOT $2, traffic = traffic AND NOT $3, \
             reset = reset AND NOT $4, devices = devices AND NOT $5, external = external AND NOT $6 \
             WHERE subscription_id = $1",
        )
        .bind(id.0)
        .bind(parts.squads)
        .bind(parts.traffic)
        .bind(parts.reset)
        .bind(parts.devices)
        .bind(parts.external)
        .execute(&mut *self.conn)
        .await?;
        self.drop_empty_lags(&[id.0]).await
    }

    async fn drop_empty_lags(&mut self, ids: &[i64]) -> StoreResult<()> {
        sqlx::query(
            "DELETE FROM tariff_lags WHERE subscription_id = ANY($1) \
             AND NOT (squads OR traffic OR reset OR devices OR external)",
        )
        .bind(ids)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }
}
