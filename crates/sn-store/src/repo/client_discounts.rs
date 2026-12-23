use crate::error::{StoreError, StoreResult};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::client_discount::{ClientDiscount, ClientDiscountDraft};
use sn_domain::ids::{AdminId, ClientId, OrderId, TariffId};
use sqlx::PgConnection;

const COLUMNS: &str = "d.id, d.client_id, d.percent, d.once, d.payments, d.invited_by, d.tariff_ids, \
                       d.ends_at, d.source, d.reason, d.created_by, d.created_at, d.revoked_at";

fn state(now: &str) -> String {
    format!(
        "CASE \
           WHEN u.status = 'used' THEN 'used' \
           WHEN u.status <> 'reserved' THEN NULL \
           WHEN o.status IN ('paid', 'fulfilled', 'review') THEN 'used' \
           WHEN o.status <> 'pending' THEN NULL \
           WHEN u.reserved_until IS NULL OR u.reserved_until > {now} THEN 'held' \
           WHEN EXISTS (SELECT 1 FROM payments p WHERE p.order_id = u.order_id AND p.status = 'pending' \
                        AND (p.expires_at IS NULL OR p.expires_at > {now})) THEN 'held' \
         END"
    )
}

pub fn discount_used(id: &str, now: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM client_discount_uses u JOIN orders o ON o.id = u.order_id \
         WHERE u.discount_id = {id} AND {} = 'used')",
        state(now)
    )
}

pub fn discount_live(alias: &str, now: &str) -> String {
    format!(
        "{alias}.revoked_at IS NULL AND ({alias}.ends_at IS NULL OR {alias}.ends_at > {now}) \
         AND NOT (({alias}.once OR {alias}.payments IS NOT NULL) AND ( \
             SELECT count(*) FROM client_discount_uses u JOIN orders o ON o.id = u.order_id \
             WHERE u.discount_id = {alias}.id AND ({state} = 'used' \
                 OR ({state} = 'held' AND o.channel = 'autorenew'))) >= COALESCE({alias}.payments, 1))",
        state = state(now)
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscountSource {
    Admin,
    Auto,
    Import,
    Module,
    Invitation,
}

impl DiscountSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            DiscountSource::Admin => "admin",
            DiscountSource::Auto => "auto",
            DiscountSource::Import => "import",
            DiscountSource::Module | DiscountSource::Invitation => "module",
        }
    }

    fn parse(value: &str) -> StoreResult<Self> {
        match value {
            "admin" => Ok(DiscountSource::Admin),
            "auto" => Ok(DiscountSource::Auto),
            "import" => Ok(DiscountSource::Import),
            "module" => Ok(DiscountSource::Module),
            _ => Err(StoreError::Decode("личная скидка: поле source".into())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscountUseStatus {
    Reserved,
    Used,
    Released,
}

impl DiscountUseStatus {
    const fn as_str(self) -> &'static str {
        match self {
            DiscountUseStatus::Reserved => "reserved",
            DiscountUseStatus::Used => "used",
            DiscountUseStatus::Released => "released",
        }
    }

    fn parse(value: &str) -> StoreResult<Self> {
        match value {
            "reserved" => Ok(DiscountUseStatus::Reserved),
            "used" => Ok(DiscountUseStatus::Used),
            "released" => Ok(DiscountUseStatus::Released),
            _ => Err(StoreError::Decode("личная скидка: поле status".into())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientDiscountRecord {
    pub client_id: ClientId,
    pub discount: ClientDiscount,
    pub source: DiscountSource,
    pub invited_by: Option<ClientId>,
    pub reason: Option<String>,
    pub created_by: Option<AdminId>,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientDiscountItem {
    pub record: ClientDiscountRecord,
    pub admin: Option<String>,
    pub used: u32,
    pub held: u32,
    pub last_used_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiscountUse {
    pub id: i64,
    pub status: DiscountUseStatus,
    pub reserved_until: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiscountUsage {
    pub used: u32,
    pub held: u32,
}

impl DiscountUsage {
    pub const fn taken(self) -> u32 {
        self.used.saturating_add(self.held)
    }
}

pub struct NewClientDiscount<'a> {
    pub client_id: ClientId,
    pub draft: &'a ClientDiscountDraft,
    pub source: DiscountSource,
    pub invited_by: Option<ClientId>,
    pub request_id: Option<&'a str>,
    pub created_by: Option<AdminId>,
}

#[derive(sqlx::FromRow)]
struct DiscountRow {
    id: i64,
    client_id: i64,
    percent: i16,
    once: bool,
    payments: Option<i32>,
    invited_by: Option<i64>,
    tariff_ids: Vec<i64>,
    ends_at: Option<DateTime<Utc>>,
    source: String,
    reason: Option<String>,
    created_by: Option<i64>,
    created_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct ItemRow {
    #[sqlx(flatten)]
    row: DiscountRow,
    admin: Option<String>,
    used: i64,
    held: i64,
    last_used_at: Option<DateTime<Utc>>,
}

fn count(value: i64) -> u32 {
    u32::try_from(value.max(0)).unwrap_or(u32::MAX)
}

fn record_from(row: DiscountRow) -> StoreResult<ClientDiscountRecord> {
    Ok(ClientDiscountRecord {
        client_id: ClientId(row.client_id),
        discount: ClientDiscount {
            id: row.id,
            percent: u8::try_from(row.percent)
                .map_err(|_| StoreError::Decode("личная скидка: поле percent".into()))?,
            once: row.once,
            payments: row.payments.and_then(|n| u32::try_from(n).ok()),
            invitation: row.invited_by.is_some(),
            tariff_ids: row.tariff_ids.into_iter().map(TariffId).collect(),
            ends_at: row.ends_at,
        },
        source: match row.invited_by {
            Some(_) => DiscountSource::Invitation,
            None => DiscountSource::parse(&row.source)?,
        },
        invited_by: row.invited_by.map(ClientId),
        reason: row.reason,
        created_by: row.created_by.map(AdminId),
        created_at: row.created_at,
        revoked_at: row.revoked_at,
    })
}

pub struct ClientDiscountsRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> ClientDiscountsRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        ClientDiscountsRepo { conn }
    }

    pub async fn usable(
        &mut self,
        client: ClientId,
        now: DateTime<Utc>,
    ) -> StoreResult<Vec<ClientDiscount>> {
        let rows: Vec<DiscountRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM client_discounts d WHERE d.client_id = $1 AND {live} ORDER BY d.id",
            live = discount_live("d", "$2")
        ))
        .bind(client.0)
        .bind(now)
        .fetch_all(&mut *self.conn)
        .await?;
        rows.into_iter()
            .map(|row| record_from(row).map(|record| record.discount))
            .collect()
    }

    pub async fn list(
        &mut self,
        client: ClientId,
        now: DateTime<Utc>,
        limit: i64,
    ) -> StoreResult<Vec<ClientDiscountItem>> {
        let rows: Vec<ItemRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS}, a.email AS admin, \
                 COALESCE(s.used, 0) AS used, COALESCE(s.held, 0) AS held, s.last_used_at \
             FROM client_discounts d \
             LEFT JOIN admins a ON a.id = d.created_by \
             LEFT JOIN LATERAL ( \
                 SELECT count(*) FILTER (WHERE x.state = 'used') AS used, \
                     count(*) FILTER (WHERE x.state = 'held') AS held, \
                     max(x.at) FILTER (WHERE x.state = 'used') AS last_used_at \
                 FROM (SELECT {state} AS state, COALESCE(u.used_at, o.paid_at, u.created_at) AS at \
                       FROM client_discount_uses u JOIN orders o ON o.id = u.order_id \
                       WHERE u.discount_id = d.id) x) s ON true \
             WHERE d.client_id = $1 \
             ORDER BY (d.revoked_at IS NULL AND (d.ends_at IS NULL OR d.ends_at > $2) \
                 AND NOT ((d.once OR d.payments IS NOT NULL) \
                     AND COALESCE(s.used, 0) >= COALESCE(d.payments, 1))) DESC, d.id DESC LIMIT $3",
            state = state("$2")
        ))
        .bind(client.0)
        .bind(now)
        .bind(limit)
        .fetch_all(&mut *self.conn)
        .await?;
        rows.into_iter()
            .map(|item| {
                Ok(ClientDiscountItem {
                    record: record_from(item.row)?,
                    admin: item.admin,
                    used: count(item.used),
                    held: count(item.held),
                    last_used_at: item.last_used_at,
                })
            })
            .collect()
    }

    pub async fn find(&mut self, id: i64) -> StoreResult<Option<ClientDiscountRecord>> {
        let row: Option<DiscountRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM client_discounts d WHERE d.id = $1"
        ))
        .bind(id)
        .fetch_optional(&mut *self.conn)
        .await?;
        row.map(record_from).transpose()
    }

    pub async fn by_request(
        &mut self,
        request_id: &str,
    ) -> StoreResult<Option<ClientDiscountRecord>> {
        let row: Option<DiscountRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM client_discounts d WHERE d.request_id = $1"
        ))
        .bind(request_id)
        .fetch_optional(&mut *self.conn)
        .await?;
        row.map(record_from).transpose()
    }

    pub async fn create(
        &mut self,
        new: &NewClientDiscount<'_>,
    ) -> StoreResult<ClientDiscountRecord> {
        let tariffs: Vec<i64> = new.draft.tariff_ids.iter().map(|id| id.0).collect();
        let row: DiscountRow = sqlx::query_as(&format!(
            "INSERT INTO client_discounts AS d \
                 (client_id, percent, once, tariff_ids, ends_at, source, reason, request_id, created_by, \
                  payments, invited_by) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
             RETURNING {COLUMNS}",
        ))
        .bind(new.client_id.0)
        .bind(i16::from(new.draft.percent))
        .bind(new.draft.once)
        .bind(&tariffs)
        .bind(new.draft.ends_at)
        .bind(new.source.as_str())
        .bind(new.draft.reason.as_deref())
        .bind(new.request_id)
        .bind(new.created_by.map(|id| id.0))
        .bind(new.draft.payments.and_then(|n| i32::try_from(n).ok()))
        .bind(new.invited_by.map(|id| id.0))
        .fetch_one(&mut *self.conn)
        .await?;
        record_from(row)
    }

    pub async fn revoke(
        &mut self,
        id: i64,
        by: Option<AdminId>,
    ) -> StoreResult<Option<ClientDiscountRecord>> {
        let row: Option<DiscountRow> = sqlx::query_as(&format!(
            "UPDATE client_discounts d SET revoked_at = now(), revoked_by = $2 \
             WHERE d.id = $1 AND d.revoked_at IS NULL \
             RETURNING {COLUMNS}",
        ))
        .bind(id)
        .bind(by.map(|id| id.0))
        .fetch_optional(&mut *self.conn)
        .await?;
        row.map(record_from).transpose()
    }

    pub async fn usage(
        &mut self,
        id: i64,
        now: DateTime<Utc>,
        except: &[OrderId],
    ) -> StoreResult<DiscountUsage> {
        let except: Vec<i64> = except.iter().map(|order| order.0).collect();
        let (used, held): (i64, i64) = sqlx::query_as(&format!(
            "SELECT count(*) FILTER (WHERE x.state = 'used'), count(*) FILTER (WHERE x.state = 'held') \
             FROM (SELECT {} AS state FROM client_discount_uses u JOIN orders o ON o.id = u.order_id \
                   WHERE u.discount_id = $1 AND NOT (u.order_id = ANY($3))) x",
            state("$2")
        ))
        .bind(id)
        .bind(now)
        .bind(&except)
        .fetch_one(&mut *self.conn)
        .await?;
        Ok(DiscountUsage {
            used: count(used),
            held: count(held),
        })
    }

    pub async fn unpaid_holds(
        &mut self,
        id: i64,
        now: DateTime<Utc>,
        except: OrderId,
    ) -> StoreResult<Vec<OrderId>> {
        let ids: Vec<i64> = sqlx::query_scalar(&format!(
            "SELECT u.order_id FROM client_discount_uses u JOIN orders o ON o.id = u.order_id \
             WHERE u.discount_id = $1 AND o.status = 'pending' AND u.order_id <> $3 \
             AND o.channel IS DISTINCT FROM 'autorenew' AND {} = 'held' ORDER BY u.order_id",
            state("$2")
        ))
        .bind(id)
        .bind(now)
        .bind(except.0)
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(ids.into_iter().map(OrderId).collect())
    }

    pub async fn use_of(&mut self, order: OrderId) -> StoreResult<Option<DiscountUse>> {
        let row: Option<(i64, String, Option<DateTime<Utc>>)> = sqlx::query_as(
            "SELECT id, status, reserved_until FROM client_discount_uses WHERE order_id = $1",
        )
        .bind(order.0)
        .fetch_optional(&mut *self.conn)
        .await?;
        row.map(|(id, status, reserved_until)| {
            Ok(DiscountUse {
                id,
                status: DiscountUseStatus::parse(&status)?,
                reserved_until,
            })
        })
        .transpose()
    }

    pub async fn add_use(
        &mut self,
        id: i64,
        order: OrderId,
        status: DiscountUseStatus,
        reserved_until: Option<DateTime<Utc>>,
    ) -> StoreResult<bool> {
        Ok(sqlx::query(
            "INSERT INTO client_discount_uses (discount_id, order_id, status, reserved_until, used_at) \
             SELECT d.id, $2, $3, $4, CASE WHEN $3 = 'used' THEN now() END \
             FROM client_discounts d WHERE d.id = $1 \
             ON CONFLICT (order_id) DO NOTHING",
        )
        .bind(id)
        .bind(order.0)
        .bind(status.as_str())
        .bind(reserved_until)
        .execute(&mut *self.conn)
        .await?
        .rows_affected()
            > 0)
    }

    pub async fn move_use(
        &mut self,
        order: OrderId,
        from: &[DiscountUseStatus],
        to: DiscountUseStatus,
    ) -> StoreResult<bool> {
        let from: Vec<&str> = from.iter().map(|status| status.as_str()).collect();
        Ok(sqlx::query(
            "UPDATE client_discount_uses SET status = $3, \
                 used_at = CASE WHEN $3 = 'used' THEN now() ELSE used_at END, \
                 released_at = CASE WHEN $3 = 'released' THEN now() END \
             WHERE order_id = $1 AND status = ANY($2)",
        )
        .bind(order.0)
        .bind(&from)
        .bind(to.as_str())
        .execute(&mut *self.conn)
        .await?
        .rows_affected()
            > 0)
    }
}
