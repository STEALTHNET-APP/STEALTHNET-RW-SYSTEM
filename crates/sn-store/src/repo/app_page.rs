use crate::error::StoreResult;
use chrono::{DateTime, Utc};
use sn_domain::ids::{OrderId, SubscriptionId};
use sqlx::PgConnection;
use uuid::Uuid;

pub struct AppPageRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> AppPageRepo<'c> {
    pub(crate) fn new(conn: &'c mut PgConnection) -> Self {
        AppPageRepo { conn }
    }

    pub async fn add(
        &mut self,
        order_id: OrderId,
        subscription_id: SubscriptionId,
        request: &str,
    ) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO app_page_orders (order_id, subscription_id, request) VALUES ($1, $2, $3) \
             ON CONFLICT (order_id) DO NOTHING",
        )
        .bind(order_id.0)
        .bind(subscription_id.0)
        .bind(request)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn made_for(
        &mut self,
        order_id: OrderId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM app_page_orders WHERE order_id = $1 AND subscription_id = $2)",
        )
        .bind(order_id.0)
        .bind(subscription_id.0)
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn unpaid(
        &mut self,
        subscription_id: SubscriptionId,
        request: &str,
        lives_until: DateTime<Utc>,
    ) -> StoreResult<Option<Uuid>> {
        Ok(sqlx::query_scalar(
            "SELECT p.public_id FROM app_page_orders a \
             JOIN orders o ON o.id = a.order_id AND o.status = 'pending' \
             JOIN payments p ON p.order_id = o.id AND p.status = 'pending' \
             AND p.pay_url IS NOT NULL AND p.expires_at > $3 \
             WHERE a.subscription_id = $1 AND a.request = $2 ORDER BY p.id DESC LIMIT 1",
        )
        .bind(subscription_id.0)
        .bind(request)
        .bind(lives_until)
        .fetch_optional(&mut *self.conn)
        .await?)
    }
}
