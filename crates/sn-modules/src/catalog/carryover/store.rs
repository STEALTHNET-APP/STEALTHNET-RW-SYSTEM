use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use sn_domain::ids::{AdminId, ClientId, OrderId};
use sn_store::{Db, StoreResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Open,
    Approved,
    Rejected,
    Cancelled,
}

impl Status {
    pub const fn as_str(self) -> &'static str {
        match self {
            Status::Open => "open",
            Status::Approved => "approved",
            Status::Rejected => "rejected",
            Status::Cancelled => "cancelled",
        }
    }

    fn parse(value: &str) -> Status {
        match value {
            "approved" => Status::Approved,
            "rejected" => Status::Rejected,
            "cancelled" => Status::Cancelled,
            _ => Status::Open,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Request {
    pub id: i64,
    #[serde(skip)]
    pub client_id: ClientId,
    pub service: String,
    pub ends_on: NaiveDate,
    pub message: Option<String>,
    pub status: Status,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub decider: Option<String>,
    pub days: Option<i32>,
    #[serde(skip)]
    pub tariff_name: Option<String>,
    pub answer: Option<String>,
    pub files: i64,
}

#[derive(sqlx::FromRow)]
struct RequestRow {
    id: i64,
    client_id: i64,
    service: String,
    ends_on: NaiveDate,
    message: Option<String>,
    status: String,
    created_at: DateTime<Utc>,
    decided_at: Option<DateTime<Utc>>,
    decider: Option<String>,
    days: Option<i32>,
    tariff_name: Option<String>,
    answer: Option<String>,
    files: i64,
}

impl From<RequestRow> for Request {
    fn from(row: RequestRow) -> Self {
        Request {
            id: row.id,
            client_id: ClientId(row.client_id),
            service: row.service,
            ends_on: row.ends_on,
            message: row.message,
            status: Status::parse(&row.status),
            created_at: row.created_at,
            decided_at: row.decided_at,
            decider: row.decider,
            days: row.days,
            tariff_name: row.tariff_name,
            answer: row.answer,
            files: row.files,
        }
    }
}

const COLUMNS: &str = "r.id, r.client_id, r.service, r.ends_on, r.message, r.status, r.created_at, \
    r.decided_at, (SELECT a.email FROM admins a WHERE a.id = r.decided_by) AS decider, r.days, r.tariff_name, r.answer, \
    (SELECT count(*) FROM carryover_files f WHERE f.request_id = r.id) AS files";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Open,
    Decided,
    All,
}

impl Filter {
    pub fn parse(value: Option<&str>) -> Option<Filter> {
        match value.unwrap_or("open") {
            "open" => Some(Filter::Open),
            "decided" => Some(Filter::Decided),
            "all" => Some(Filter::All),
            _ => None,
        }
    }

    const fn condition(self) -> &'static str {
        match self {
            Filter::Open => "r.status = 'open'",
            Filter::Decided => "r.status IN ('approved', 'rejected')",
            Filter::All => "r.status <> 'cancelled'",
        }
    }

    const fn order(self) -> &'static str {
        match self {
            Filter::Open => "r.created_at, r.id",
            Filter::Decided => "r.decided_at DESC, r.id DESC",
            Filter::All => "r.created_at DESC, r.id DESC",
        }
    }
}

pub async fn latest(db: &mut impl Db, client_id: ClientId) -> StoreResult<Option<Request>> {
    let row: Option<RequestRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM carryover_requests r WHERE r.client_id = $1 \
         ORDER BY r.created_at DESC, r.id DESC LIMIT 1"
    ))
    .bind(client_id.0)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.map(Request::from))
}

pub async fn find(db: &mut impl Db, id: i64) -> StoreResult<Option<Request>> {
    let row: Option<RequestRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM carryover_requests r WHERE r.id = $1"
    ))
    .bind(id)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.map(Request::from))
}

pub async fn blocking(db: &mut impl Db, client_id: ClientId) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM carryover_requests \
         WHERE client_id = $1 AND status IN ('open', 'approved'))",
    )
    .bind(client_id.0)
    .fetch_one(db.conn())
    .await?)
}

pub async fn paid_before(db: &mut impl Db, client_id: ClientId) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM payments WHERE client_id = $1 \
         AND status IN ('paid', 'partially_refunded', 'refunded') \
         AND provider NOT IN ('balance', 'manual') AND amount_minor > 0)",
    )
    .bind(client_id.0)
    .fetch_one(db.conn())
    .await?)
}

pub async fn list(db: &mut impl Db, filter: Filter, limit: i64) -> StoreResult<Vec<Request>> {
    let rows: Vec<RequestRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM carryover_requests r WHERE {} ORDER BY {} LIMIT $1",
        filter.condition(),
        filter.order(),
    ))
    .bind(limit)
    .fetch_all(db.conn())
    .await?;
    Ok(rows.into_iter().map(Request::from).collect())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub open: i64,
    pub approved: i64,
    pub rejected: i64,
}

pub async fn counts(db: &mut impl Db) -> StoreResult<Counts> {
    let (open, approved, rejected): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE status = 'open'), \
         count(*) FILTER (WHERE status = 'approved'), \
         count(*) FILTER (WHERE status = 'rejected') FROM carryover_requests",
    )
    .fetch_one(db.conn())
    .await?;
    Ok(Counts {
        open,
        approved,
        rejected,
    })
}

pub struct NewRequest<'a> {
    pub client_id: ClientId,
    pub service: &'a str,
    pub ends_on: NaiveDate,
    pub message: Option<&'a str>,
}

pub async fn insert(db: &mut impl Db, new: &NewRequest<'_>) -> StoreResult<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO carryover_requests (client_id, service, ends_on, message) \
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(new.client_id.0)
    .bind(new.service)
    .bind(new.ends_on)
    .bind(new.message)
    .fetch_one(db.conn())
    .await?)
}

pub async fn attach(
    db: &mut impl Db,
    client_id: ClientId,
    request_id: i64,
    files: &[i64],
) -> StoreResult<u64> {
    Ok(sqlx::query(
        "UPDATE carryover_files SET request_id = $3 \
         WHERE client_id = $1 AND id = ANY($2) AND request_id IS NULL",
    )
    .bind(client_id.0)
    .bind(files)
    .bind(request_id)
    .execute(db.conn())
    .await?
    .rows_affected())
}

pub async fn cancel(db: &mut impl Db, client_id: ClientId, id: i64) -> StoreResult<bool> {
    let done = sqlx::query(
        "UPDATE carryover_requests SET status = 'cancelled', decided_at = now() \
         WHERE id = $1 AND client_id = $2 AND status = 'open'",
    )
    .bind(id)
    .bind(client_id.0)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0;
    if done {
        sqlx::query("DELETE FROM carryover_files WHERE request_id = $1")
            .bind(id)
            .execute(db.conn())
            .await?;
    }
    Ok(done)
}

pub struct Approval<'a> {
    pub id: i64,
    pub admin: AdminId,
    pub days: u32,
    pub tariff_name: &'a str,
    pub order_id: OrderId,
    pub answer: Option<&'a str>,
}

pub async fn approve(db: &mut impl Db, approval: &Approval<'_>) -> StoreResult<bool> {
    Ok(sqlx::query(
        "UPDATE carryover_requests SET status = 'approved', decided_at = now(), decided_by = $2, \
         days = $3, tariff_name = $4, order_id = $5, answer = $6 \
         WHERE id = $1 AND status = 'open'",
    )
    .bind(approval.id)
    .bind(approval.admin.0)
    .bind(i32::try_from(approval.days).unwrap_or(i32::MAX))
    .bind(approval.tariff_name)
    .bind(approval.order_id.0)
    .bind(approval.answer)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn reject(db: &mut impl Db, id: i64, admin: AdminId, answer: &str) -> StoreResult<bool> {
    Ok(sqlx::query(
        "UPDATE carryover_requests SET status = 'rejected', decided_at = now(), decided_by = $2, \
         answer = $3 WHERE id = $1 AND status = 'open'",
    )
    .bind(id)
    .bind(admin.0)
    .bind(answer)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn remove(db: &mut impl Db, id: i64) -> StoreResult<bool> {
    Ok(sqlx::query("DELETE FROM carryover_requests WHERE id = $1")
        .bind(id)
        .execute(db.conn())
        .await?
        .rows_affected()
        > 0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct FileInfo {
    pub id: i64,
    #[serde(skip)]
    pub request_id: Option<i64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub size: i32,
}

pub struct NewFile<'a> {
    pub client_id: ClientId,
    pub mime: &'a str,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub data: &'a [u8],
}

pub async fn pending_count(db: &mut impl Db, client_id: ClientId) -> StoreResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM carryover_files WHERE client_id = $1 AND request_id IS NULL",
    )
    .bind(client_id.0)
    .fetch_one(db.conn())
    .await?)
}

pub async fn insert_file(db: &mut impl Db, file: &NewFile<'_>) -> StoreResult<FileInfo> {
    Ok(sqlx::query_as(
        "INSERT INTO carryover_files (client_id, mime, size, width, height, data) \
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id, request_id, width, height, size",
    )
    .bind(file.client_id.0)
    .bind(file.mime)
    .bind(i32::try_from(file.data.len()).unwrap_or(i32::MAX))
    .bind(file.width)
    .bind(file.height)
    .bind(file.data)
    .fetch_one(db.conn())
    .await?)
}

pub async fn drop_pending(db: &mut impl Db, client_id: ClientId, id: i64) -> StoreResult<bool> {
    Ok(sqlx::query(
        "DELETE FROM carryover_files WHERE id = $1 AND client_id = $2 AND request_id IS NULL",
    )
    .bind(id)
    .bind(client_id.0)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn files_of(db: &mut impl Db, requests: &[i64]) -> StoreResult<Vec<FileInfo>> {
    if requests.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_as(
        "SELECT id, request_id, width, height, size FROM carryover_files \
         WHERE request_id = ANY($1) ORDER BY id",
    )
    .bind(requests)
    .fetch_all(db.conn())
    .await?)
}

pub async fn file(db: &mut impl Db, id: i64) -> StoreResult<Option<(String, Vec<u8>)>> {
    Ok(sqlx::query_as(
        "SELECT mime, data FROM carryover_files WHERE id = $1 AND request_id IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn purge_pending(db: &mut impl Db, hours: i64) -> StoreResult<u64> {
    Ok(sqlx::query(
        "DELETE FROM carryover_files WHERE request_id IS NULL \
         AND created_at < now() - make_interval(hours => $1::int)",
    )
    .bind(i32::try_from(hours).unwrap_or(24))
    .execute(db.conn())
    .await?
    .rows_affected())
}
