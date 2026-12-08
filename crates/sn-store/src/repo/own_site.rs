use crate::error::StoreResult;
use sqlx::PgConnection;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnSiteFile {
    pub path: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

pub struct OwnSiteRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> OwnSiteRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        OwnSiteRepo { conn }
    }

    pub async fn replace(&mut self, files: &[OwnSiteFile]) -> StoreResult<()> {
        self.clear().await?;
        if files.is_empty() {
            return Ok(());
        }
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        let types: Vec<&str> = files.iter().map(|f| f.content_type.as_str()).collect();
        let bytes: Vec<&[u8]> = files.iter().map(|f| f.bytes.as_slice()).collect();
        let hashes: Vec<&str> = files.iter().map(|f| f.sha256.as_str()).collect();
        sqlx::query(
            "INSERT INTO own_site_files (path, content_type, bytes, sha256) \
             SELECT * FROM UNNEST($1::text[], $2::text[], $3::bytea[], $4::text[])",
        )
        .bind(&paths)
        .bind(&types)
        .bind(&bytes)
        .bind(&hashes)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn clear(&mut self) -> StoreResult<u64> {
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('own_site_files'))")
            .execute(&mut *self.conn)
            .await?;
        let done = sqlx::query("DELETE FROM own_site_files")
            .execute(&mut *self.conn)
            .await?;
        Ok(done.rows_affected())
    }

    pub async fn all(&mut self) -> StoreResult<Vec<OwnSiteFile>> {
        let rows: Vec<(String, String, Vec<u8>, String)> = sqlx::query_as(
            "SELECT path, content_type, bytes, sha256 FROM own_site_files ORDER BY path",
        )
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(path, content_type, bytes, sha256)| OwnSiteFile {
                path,
                content_type,
                bytes,
                sha256,
            })
            .collect())
    }
}
