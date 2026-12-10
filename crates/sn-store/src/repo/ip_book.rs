use super::to_i32;
use crate::error::StoreResult;
use chrono::{DateTime, Utc};
use sqlx::PgConnection;

#[derive(Debug, Clone, Default, PartialEq, Eq, sqlx::FromRow)]
pub struct IpBookRecord {
    pub source: Option<String>,
    pub etag: Option<String>,
    pub published_at: Option<DateTime<Utc>>,
    pub loaded_at: Option<DateTime<Utc>>,
    pub ranges: i32,
    pub networks: i32,
    pub next_check_at: Option<DateTime<Utc>>,
    pub problem: Option<String>,
}

pub struct NewIpBook<'a> {
    pub data: &'a [u8],
    pub source: &'a str,
    pub etag: Option<&'a str>,
    pub published_at: Option<DateTime<Utc>>,
    pub loaded_at: DateTime<Utc>,
    pub ranges: u32,
    pub networks: u32,
    pub next_check_at: DateTime<Utc>,
}

const COLUMNS: &str =
    "source, etag, published_at, loaded_at, ranges, networks, next_check_at, problem";

pub struct IpBookRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> IpBookRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        IpBookRepo { conn }
    }

    pub async fn record(&mut self) -> StoreResult<Option<IpBookRecord>> {
        Ok(
            sqlx::query_as(&format!("SELECT {COLUMNS} FROM ip_book WHERE id = 1"))
                .fetch_optional(&mut *self.conn)
                .await?,
        )
    }

    pub async fn data(&mut self) -> StoreResult<Option<(DateTime<Utc>, Vec<u8>)>> {
        Ok(sqlx::query_as(
            "SELECT loaded_at, data FROM ip_book \
             WHERE id = 1 AND data IS NOT NULL AND loaded_at IS NOT NULL",
        )
        .fetch_optional(&mut *self.conn)
        .await?)
    }

    pub async fn claim(
        &mut self,
        now: DateTime<Utc>,
        until: DateTime<Utc>,
        farthest: DateTime<Utc>,
    ) -> StoreResult<Option<IpBookRecord>> {
        Ok(sqlx::query_as(&format!(
            "INSERT INTO ip_book AS b (id, next_check_at) VALUES (1, $2) \
             ON CONFLICT (id) DO UPDATE SET next_check_at = EXCLUDED.next_check_at \
             WHERE b.next_check_at IS NULL OR b.next_check_at <= $1 OR b.next_check_at > $3 \
             RETURNING {COLUMNS}"
        ))
        .bind(now)
        .bind(until)
        .bind(farthest)
        .fetch_optional(&mut *self.conn)
        .await?)
    }

    pub async fn save(&mut self, book: &NewIpBook<'_>) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO ip_book (id, data, source, etag, published_at, loaded_at, ranges, networks, next_check_at) \
             VALUES (1, $1, $2, $3, $4, $5, $6, $7, $8) \
             ON CONFLICT (id) DO UPDATE SET data = EXCLUDED.data, source = EXCLUDED.source, \
                 etag = EXCLUDED.etag, published_at = EXCLUDED.published_at, \
                 loaded_at = EXCLUDED.loaded_at, ranges = EXCLUDED.ranges, \
                 networks = EXCLUDED.networks, next_check_at = EXCLUDED.next_check_at, problem = NULL",
        )
        .bind(book.data)
        .bind(book.source)
        .bind(book.etag)
        .bind(book.published_at)
        .bind(book.loaded_at)
        .bind(to_i32(book.ranges, "ranges")?)
        .bind(to_i32(book.networks, "networks")?)
        .bind(book.next_check_at)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn checked(
        &mut self,
        problem: Option<&str>,
        next_check_at: DateTime<Utc>,
    ) -> StoreResult<()> {
        sqlx::query("UPDATE ip_book SET problem = $1, next_check_at = $2 WHERE id = 1")
            .bind(problem)
            .bind(next_check_at)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }
}
