use crate::error::StoreResult;
use chrono::{DateTime, Utc};
use sn_domain::ids::AdminId;
use sqlx::PgConnection;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, sqlx::FromRow)]
pub struct ClientView {
    pub id: i64,
    pub name: String,
    pub query: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const COLUMNS: &str = "id, name, query, created_at, updated_at";

pub struct ClientViewsRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> ClientViewsRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        ClientViewsRepo { conn }
    }

    pub async fn list(&mut self, admin: AdminId) -> StoreResult<Vec<ClientView>> {
        Ok(sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM admin_client_views WHERE admin_id = $1 ORDER BY position, id"
        ))
        .bind(admin.0)
        .fetch_all(&mut *self.conn)
        .await?)
    }

    pub async fn create(
        &mut self,
        admin: AdminId,
        name: &str,
        query: &str,
    ) -> StoreResult<ClientView> {
        Ok(sqlx::query_as(&format!(
            "INSERT INTO admin_client_views (admin_id, name, query, position) \
             VALUES ($1, $2, $3, (SELECT coalesce(max(position), 0) + 1 \
                 FROM admin_client_views WHERE admin_id = $1)) \
             RETURNING {COLUMNS}"
        ))
        .bind(admin.0)
        .bind(name)
        .bind(query)
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn update(
        &mut self,
        admin: AdminId,
        id: i64,
        name: Option<&str>,
        query: Option<&str>,
    ) -> StoreResult<Option<ClientView>> {
        Ok(sqlx::query_as(&format!(
            "UPDATE admin_client_views SET name = coalesce($3, name), \
             query = coalesce($4, query), updated_at = now() \
             WHERE admin_id = $1 AND id = $2 RETURNING {COLUMNS}"
        ))
        .bind(admin.0)
        .bind(id)
        .bind(name)
        .bind(query)
        .fetch_optional(&mut *self.conn)
        .await?)
    }

    pub async fn delete(&mut self, admin: AdminId, id: i64) -> StoreResult<bool> {
        let done = sqlx::query("DELETE FROM admin_client_views WHERE admin_id = $1 AND id = $2")
            .bind(admin.0)
            .bind(id)
            .execute(&mut *self.conn)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}
