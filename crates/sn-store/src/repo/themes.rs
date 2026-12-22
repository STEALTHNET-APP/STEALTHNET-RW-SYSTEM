use crate::error::StoreResult;
use sqlx::PgConnection;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeFile {
    pub path: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

pub struct ThemeRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> ThemeRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        ThemeRepo { conn }
    }

    pub async fn lock(&mut self) -> StoreResult<()> {
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('theme_files'))")
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }

    pub async fn put(&mut self, theme: &str, files: &[ThemeFile]) -> StoreResult<()> {
        sqlx::query("DELETE FROM theme_files WHERE theme = $1")
            .bind(theme)
            .execute(&mut *self.conn)
            .await?;
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        let types: Vec<&str> = files.iter().map(|f| f.content_type.as_str()).collect();
        let bytes: Vec<&[u8]> = files.iter().map(|f| f.bytes.as_slice()).collect();
        let hashes: Vec<&str> = files.iter().map(|f| f.sha256.as_str()).collect();
        sqlx::query(
            "INSERT INTO theme_files (theme, path, content_type, bytes, sha256) \
             SELECT $1, * FROM UNNEST($2::text[], $3::text[], $4::bytea[], $5::text[])",
        )
        .bind(theme)
        .bind(&paths)
        .bind(&types)
        .bind(&bytes)
        .bind(&hashes)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn keep(&mut self, themes: &[String]) -> StoreResult<u64> {
        let done = sqlx::query("DELETE FROM theme_files WHERE NOT (theme = ANY($1))")
            .bind(themes)
            .execute(&mut *self.conn)
            .await?;
        Ok(done.rows_affected())
    }

    pub async fn all(&mut self, theme: &str) -> StoreResult<Vec<ThemeFile>> {
        let rows: Vec<(String, String, Vec<u8>, String)> = sqlx::query_as(
            "SELECT path, content_type, bytes, sha256 FROM theme_files \
             WHERE theme = $1 ORDER BY path",
        )
        .bind(theme)
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows.into_iter().map(file).collect())
    }

    pub async fn get(&mut self, theme: &str, path: &str) -> StoreResult<Option<ThemeFile>> {
        let row: Option<(String, String, Vec<u8>, String)> = sqlx::query_as(
            "SELECT path, content_type, bytes, sha256 FROM theme_files \
             WHERE theme = $1 AND path = $2",
        )
        .bind(theme)
        .bind(path)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(row.map(file))
    }
}

fn file((path, content_type, bytes, sha256): (String, String, Vec<u8>, String)) -> ThemeFile {
    ThemeFile {
        path,
        content_type,
        bytes,
        sha256,
    }
}
