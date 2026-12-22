use sn_domain::ids::{ClientId, PaymentId};
use sn_domain::payment::providers;
use sn_store::{Db, LockSpace, StoreResult, Tx};

fn counted(payment: &str) -> String {
    format!(
        "{payment}.status IN ('paid', 'partially_refunded', 'refunded') AND {payment}.amount_minor > 0 \
         AND {payment}.provider NOT IN ('{balance}', '{manual}', '{stars}') AND {payment}.currency IN ('USD', 'RUB')",
        balance = providers::BALANCE,
        manual = providers::MANUAL,
        stars = providers::STARS,
    )
}

fn to_number(value: i64) -> u32 {
    u32::try_from(value.max(0)).unwrap_or(u32::MAX)
}

pub async fn rank(db: &mut impl Db, payment_id: PaymentId) -> StoreResult<Option<u32>> {
    let found: i64 = sqlx::query_scalar(&format!(
        "SELECT count(*) FROM payments p JOIN payments q ON q.client_id = p.client_id \
           AND (COALESCE(q.paid_at, q.created_at), q.id) <= (COALESCE(p.paid_at, p.created_at), p.id) \
         WHERE p.id = $1 AND {} AND {}",
        counted("p"),
        counted("q"),
    ))
    .bind(payment_id.0)
    .fetch_one(db.conn())
    .await?;
    Ok((found > 0).then(|| to_number(found)))
}

pub async fn paid(db: &mut impl Db, client_id: ClientId) -> StoreResult<u32> {
    let found: i64 = sqlx::query_scalar(&format!(
        "SELECT count(*) FROM payments q WHERE q.client_id = $1 AND {}",
        counted("q"),
    ))
    .bind(client_id.0)
    .fetch_one(db.conn())
    .await?;
    Ok(to_number(found))
}

pub async fn take(
    tx: &mut Tx,
    payment_id: PaymentId,
    client_id: ClientId,
) -> StoreResult<Option<u32>> {
    tx.lock(LockSpace::Client, client_id.0).await?;
    let known: Option<i32> =
        sqlx::query_scalar("SELECT number FROM referral_payment_numbers WHERE payment_id = $1")
            .bind(payment_id.0)
            .fetch_optional(tx.conn())
            .await?;
    if let Some(known) = known {
        return Ok(Some(to_number(known.into())));
    }
    let Some(rank) = rank(tx, payment_id).await? else {
        return Ok(None);
    };
    let taken: Vec<i32> = sqlx::query_scalar(
        "SELECT number FROM referral_payment_numbers WHERE client_id = $1 AND number >= $2 ORDER BY number",
    )
    .bind(client_id.0)
    .bind(i32::try_from(rank).unwrap_or(i32::MAX))
    .fetch_all(tx.conn())
    .await?;
    let mut number = rank;
    for busy in taken {
        if to_number(busy.into()) != number {
            break;
        }
        number += 1;
    }
    sqlx::query(
        "INSERT INTO referral_payment_numbers (payment_id, client_id, number) VALUES ($1, $2, $3)",
    )
    .bind(payment_id.0)
    .bind(client_id.0)
    .bind(i32::try_from(number).unwrap_or(i32::MAX))
    .execute(tx.conn())
    .await?;
    Ok(Some(number))
}
