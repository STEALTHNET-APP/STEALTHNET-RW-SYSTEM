use serde::Deserialize;
use sn_domain::access::ClientChannel;
use sn_domain::ids::{ClientId, TariffId};
use sn_store::{Db, Store, StoreResult};

pub const KEEP_DAYS: i32 = 180;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PurchaseStep {
    Opened,
    Picked,
    Checkout,
}

impl PurchaseStep {
    pub const fn number(self) -> i16 {
        match self {
            PurchaseStep::Opened => 1,
            PurchaseStep::Picked => 2,
            PurchaseStep::Checkout => 3,
        }
    }
}

const fn channel_key(channel: ClientChannel) -> &'static str {
    match channel {
        ClientChannel::Bot => "bot",
        ClientChannel::Miniapp => "miniapp",
        ClientChannel::Cabinet => "cabinet",
    }
}

pub async fn record(
    store: &Store,
    client: ClientId,
    channel: ClientChannel,
    step: PurchaseStep,
    tariff: Option<TariffId>,
) -> StoreResult<()> {
    let mut conn = store.conn().await?;
    sqlx::query(
        "INSERT INTO purchase_steps (client_id, channel, step, day, at, tariff_id) \
         VALUES ($1, $2, $3, (now() AT TIME ZONE 'UTC')::date, now(), $4) \
         ON CONFLICT (client_id, channel, step, day) DO UPDATE SET tariff_id = EXCLUDED.tariff_id \
           WHERE EXCLUDED.tariff_id IS NOT NULL AND purchase_steps.tariff_id IS DISTINCT FROM EXCLUDED.tariff_id",
    )
    .bind(client.0)
    .bind(channel_key(channel))
    .bind(step.number())
    .bind(tariff.map(|t| t.0))
    .execute(conn.conn())
    .await?;
    Ok(())
}

pub async fn sweep(db: &mut impl Db) -> StoreResult<()> {
    sqlx::query("DELETE FROM purchase_steps WHERE at < now() - make_interval(days => $1)")
        .bind(KEEP_DAYS)
        .execute(db.conn())
        .await?;
    Ok(())
}
