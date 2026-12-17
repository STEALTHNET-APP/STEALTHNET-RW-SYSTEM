use sn_services::bot_content::Document;
use sn_store::{Db, StoreResult};

pub use sn_services::bot_content::DOCUMENTS_KEY;
pub use sn_services::consent::version;

pub async fn accepted(db: &mut impl Db, telegram_id: i64, version: &str) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM bot_consents WHERE telegram_id = $1 AND version = $2) \
         OR EXISTS (SELECT 1 FROM client_identities i JOIN client_consents c ON c.client_id = i.client_id \
             WHERE i.kind = 'telegram' AND i.value = $1::text AND c.version = $2)",
    )
    .bind(telegram_id)
    .bind(version)
    .fetch_one(db.conn())
    .await?)
}

pub async fn accept(
    db: &mut impl Db,
    telegram_id: i64,
    version: &str,
    documents: &[Document],
) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO bot_consents (telegram_id, version, documents) VALUES ($1, $2, $3) \
         ON CONFLICT (telegram_id, version) DO NOTHING",
    )
    .bind(telegram_id)
    .bind(version)
    .bind(serde_json::to_value(documents)?)
    .execute(db.conn())
    .await?;
    Ok(())
}
