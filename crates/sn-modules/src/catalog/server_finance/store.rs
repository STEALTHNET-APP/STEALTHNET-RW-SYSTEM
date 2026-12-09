use super::hosters::Balance;
use super::rates::CbrRates;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sn_store::{Db, StoreResult};
use uuid::Uuid;

pub const NOTICE_FRESH_HOURS: i64 = 36;
pub const NOTICES_KEEP_DAYS: i64 = 40;
pub const BALANCE_DAYS_KEEP: i64 = 60;
pub const PAYMENTS_PAGE_MAX: i64 = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Term {
    pub billing_uuid: Uuid,
    pub node_uuid: Option<Uuid>,
    pub months: i16,
    pub amount_minor: Option<i64>,
    pub anchor_day: Option<i16>,
}

const TERM_COLUMNS: &str = "billing_uuid, node_uuid, months, amount_minor, anchor_day";

pub async fn terms(db: &mut impl Db) -> StoreResult<Vec<Term>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {TERM_COLUMNS} FROM server_finance_terms ORDER BY billing_uuid"
    ))
    .fetch_all(db.conn())
    .await?)
}

pub async fn term(db: &mut impl Db, billing: Uuid) -> StoreResult<Option<Term>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {TERM_COLUMNS} FROM server_finance_terms WHERE billing_uuid = $1"
    ))
    .bind(billing)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn save_term(
    db: &mut impl Db,
    billing: Uuid,
    node: Option<Uuid>,
    months: i16,
    amount_minor: Option<i64>,
) -> StoreResult<Term> {
    Ok(sqlx::query_as(&format!(
        "INSERT INTO server_finance_terms AS t (billing_uuid, node_uuid, months, amount_minor) \
         VALUES ($1, $2, $3, $4) ON CONFLICT (billing_uuid) DO UPDATE SET \
         node_uuid = coalesce(EXCLUDED.node_uuid, t.node_uuid), months = EXCLUDED.months, \
         amount_minor = EXCLUDED.amount_minor, updated_at = now() RETURNING {TERM_COLUMNS}"
    ))
    .bind(billing)
    .bind(node)
    .bind(months)
    .bind(amount_minor)
    .fetch_one(db.conn())
    .await?)
}

pub async fn set_anchor(
    db: &mut impl Db,
    billing: Uuid,
    node: Option<Uuid>,
    anchor: i16,
) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO server_finance_terms AS t (billing_uuid, node_uuid, anchor_day) VALUES ($1, $2, $3) \
         ON CONFLICT (billing_uuid) DO UPDATE SET anchor_day = EXCLUDED.anchor_day, \
         node_uuid = coalesce(EXCLUDED.node_uuid, t.node_uuid), updated_at = now()",
    )
    .bind(billing)
    .bind(node)
    .bind(anchor)
    .execute(db.conn())
    .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Expense {
    pub id: i64,
    pub title: String,
    pub payee: Option<String>,
    pub amount_minor: i64,
    pub currency: String,
    pub months: Option<i16>,
    pub due_at: Option<DateTime<Utc>>,
    pub anchor_day: Option<i16>,
    pub created_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpenseInput {
    pub title: String,
    pub payee: Option<String>,
    pub amount_minor: i64,
    pub currency: String,
    pub months: Option<i16>,
    pub due_at: Option<DateTime<Utc>>,
    pub anchor_day: Option<i16>,
}

const EXPENSE_COLUMNS: &str =
    "id, title, payee, amount_minor, currency, months, due_at, anchor_day, created_at, closed_at";

pub async fn open_expenses(db: &mut impl Db) -> StoreResult<Vec<Expense>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {EXPENSE_COLUMNS} FROM server_finance_expenses WHERE closed_at IS NULL \
         ORDER BY due_at NULLS LAST, id"
    ))
    .fetch_all(db.conn())
    .await?)
}

pub async fn open_expense(db: &mut impl Db, id: i64) -> StoreResult<Option<Expense>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {EXPENSE_COLUMNS} FROM server_finance_expenses WHERE id = $1 AND closed_at IS NULL FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn add_expense(db: &mut impl Db, input: &ExpenseInput) -> StoreResult<Expense> {
    Ok(sqlx::query_as(&format!(
        "INSERT INTO server_finance_expenses (title, payee, amount_minor, currency, months, due_at, anchor_day) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING {EXPENSE_COLUMNS}"
    ))
    .bind(&input.title)
    .bind(&input.payee)
    .bind(input.amount_minor)
    .bind(&input.currency)
    .bind(input.months)
    .bind(input.due_at)
    .bind(input.anchor_day)
    .fetch_one(db.conn())
    .await?)
}

pub async fn update_expense(
    db: &mut impl Db,
    id: i64,
    input: &ExpenseInput,
) -> StoreResult<Option<Expense>> {
    Ok(sqlx::query_as(&format!(
        "UPDATE server_finance_expenses SET title = $2, payee = $3, amount_minor = $4, currency = $5, \
         months = $6, due_at = $7, anchor_day = $8 WHERE id = $1 AND closed_at IS NULL RETURNING {EXPENSE_COLUMNS}"
    ))
    .bind(id)
    .bind(&input.title)
    .bind(&input.payee)
    .bind(input.amount_minor)
    .bind(&input.currency)
    .bind(input.months)
    .bind(input.due_at)
    .bind(input.anchor_day)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn close_expense(
    db: &mut impl Db,
    id: i64,
    now: DateTime<Utc>,
) -> StoreResult<Option<Expense>> {
    Ok(sqlx::query_as(&format!(
        "UPDATE server_finance_expenses SET closed_at = $2 WHERE id = $1 AND closed_at IS NULL \
         RETURNING {EXPENSE_COLUMNS}"
    ))
    .bind(id)
    .bind(now)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn move_expense(
    db: &mut impl Db,
    id: i64,
    due_at: DateTime<Utc>,
    anchor: i16,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE server_finance_expenses SET due_at = $2, anchor_day = $3 WHERE id = $1 AND closed_at IS NULL",
    )
    .bind(id)
    .bind(due_at)
    .bind(anchor)
    .execute(db.conn())
    .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Payment {
    pub id: i64,
    pub expense_id: Option<i64>,
    pub title: String,
    pub payee: Option<String>,
    pub amount_minor: i64,
    pub currency: String,
    pub rate_micro: Option<i64>,
    pub panel_minor: Option<i64>,
    pub panel_currency: String,
    pub paid_at: DateTime<Utc>,
    pub admin_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPayment<'a> {
    pub expense_id: Option<i64>,
    pub title: &'a str,
    pub payee: Option<&'a str>,
    pub amount_minor: i64,
    pub currency: &'a str,
    pub rate_micro: Option<i64>,
    pub panel_minor: Option<i64>,
    pub panel_currency: &'a str,
    pub paid_at: DateTime<Utc>,
    pub admin_id: Option<i64>,
}

const PAYMENT_COLUMNS: &str = "id, expense_id, title, payee, amount_minor, currency, rate_micro, \
     panel_minor, panel_currency, paid_at, admin_id";

pub async fn add_payment(db: &mut impl Db, new: &NewPayment<'_>) -> StoreResult<Payment> {
    Ok(sqlx::query_as(&format!(
        "INSERT INTO server_finance_payments (expense_id, title, payee, amount_minor, currency, rate_micro, \
         panel_minor, panel_currency, paid_at, admin_id) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
         RETURNING {PAYMENT_COLUMNS}"
    ))
    .bind(new.expense_id)
    .bind(new.title)
    .bind(new.payee)
    .bind(new.amount_minor)
    .bind(new.currency)
    .bind(new.rate_micro)
    .bind(new.panel_minor)
    .bind(new.panel_currency)
    .bind(new.paid_at)
    .bind(new.admin_id)
    .fetch_one(db.conn())
    .await?)
}

pub async fn payments(
    db: &mut impl Db,
    offset: i64,
    limit: i64,
) -> StoreResult<(Vec<Payment>, i64)> {
    let rows = sqlx::query_as(&format!(
        "SELECT {PAYMENT_COLUMNS} FROM server_finance_payments ORDER BY paid_at DESC, id DESC \
         OFFSET $1 LIMIT $2"
    ))
    .bind(offset.max(0))
    .bind(limit.clamp(1, PAYMENTS_PAGE_MAX))
    .fetch_all(db.conn())
    .await?;
    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM server_finance_payments")
        .fetch_one(db.conn())
        .await?;
    Ok((rows, total))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Spent {
    pub minor: i64,
    pub count: i64,
    pub unconverted: i64,
}

pub async fn spent_between(
    db: &mut impl Db,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    panel_currency: &str,
) -> StoreResult<Spent> {
    let (minor, count, unconverted): (i64, i64, i64) = sqlx::query_as(
        "SELECT coalesce(sum(panel_minor) FILTER (WHERE panel_currency = $3), 0)::bigint, count(*), \
         count(*) FILTER (WHERE panel_minor IS NULL OR panel_currency <> $3) \
         FROM server_finance_payments WHERE paid_at >= $1 AND paid_at < $2",
    )
    .bind(from)
    .bind(to)
    .bind(panel_currency)
    .fetch_one(db.conn())
    .await?;
    Ok(Spent {
        minor,
        count,
        unconverted,
    })
}

pub async fn spent_total(db: &mut impl Db, panel_currency: &str) -> StoreResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT coalesce(sum(panel_minor), 0)::bigint FROM server_finance_payments \
         WHERE panel_currency = $1 AND panel_minor IS NOT NULL",
    )
    .bind(panel_currency)
    .fetch_one(db.conn())
    .await?)
}

pub async fn spent_by_title(
    db: &mut impl Db,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    panel_currency: &str,
) -> StoreResult<Vec<(String, i64, i64)>> {
    Ok(sqlx::query_as(
        "SELECT title, coalesce(sum(panel_minor), 0)::bigint, count(*) FROM server_finance_payments \
         WHERE paid_at >= $1 AND paid_at < $2 AND panel_currency = $3 AND panel_minor IS NOT NULL \
         GROUP BY title ORDER BY 2 DESC, 1",
    )
    .bind(from)
    .bind(to)
    .bind(panel_currency)
    .fetch_all(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Account {
    pub provider_uuid: Uuid,
    pub provider: String,
    pub hoster: String,
    pub threshold_minor: Option<i64>,
    pub balance_minor: Option<i64>,
    pub pending_minor: Option<i64>,
    pub currency: Option<String>,
    pub hours_left: Option<i32>,
    pub checked_at: Option<DateTime<Utc>>,
    pub problem: Option<String>,
    pub alerted_on: Option<NaiveDate>,
}

impl Account {
    pub fn available(&self) -> Option<i64> {
        self.balance_minor
            .map(|b| b.saturating_sub(self.pending_minor.unwrap_or(0)))
    }
}

const ACCOUNT_COLUMNS: &str = "provider_uuid, provider, hoster, threshold_minor, balance_minor, \
     pending_minor, currency, hours_left, checked_at, problem, alerted_on";

pub async fn accounts(db: &mut impl Db) -> StoreResult<Vec<Account>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {ACCOUNT_COLUMNS} FROM server_finance_accounts ORDER BY provider, provider_uuid"
    ))
    .fetch_all(db.conn())
    .await?)
}

pub async fn account(db: &mut impl Db, provider: Uuid) -> StoreResult<Option<Account>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {ACCOUNT_COLUMNS} FROM server_finance_accounts WHERE provider_uuid = $1"
    ))
    .bind(provider)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn save_account(
    db: &mut impl Db,
    provider_uuid: Uuid,
    provider: &str,
    hoster: &str,
    threshold_minor: Option<i64>,
) -> StoreResult<Account> {
    Ok(sqlx::query_as(&format!(
        "INSERT INTO server_finance_accounts AS a (provider_uuid, provider, hoster, threshold_minor) \
         VALUES ($1, $2, $3, $4) ON CONFLICT (provider_uuid) DO UPDATE SET \
         provider = EXCLUDED.provider, threshold_minor = EXCLUDED.threshold_minor, hoster = EXCLUDED.hoster, \
         balance_minor = CASE WHEN a.hoster = EXCLUDED.hoster THEN a.balance_minor END, \
         pending_minor = CASE WHEN a.hoster = EXCLUDED.hoster THEN a.pending_minor END, \
         currency = CASE WHEN a.hoster = EXCLUDED.hoster THEN a.currency END, \
         hours_left = CASE WHEN a.hoster = EXCLUDED.hoster THEN a.hours_left END, \
         checked_at = CASE WHEN a.hoster = EXCLUDED.hoster THEN a.checked_at END, \
         problem = CASE WHEN a.hoster = EXCLUDED.hoster THEN a.problem END, \
         alerted_on = CASE WHEN a.hoster = EXCLUDED.hoster \
             AND a.threshold_minor IS NOT DISTINCT FROM EXCLUDED.threshold_minor THEN a.alerted_on END \
         RETURNING {ACCOUNT_COLUMNS}"
    ))
    .bind(provider_uuid)
    .bind(provider)
    .bind(hoster)
    .bind(threshold_minor)
    .fetch_one(db.conn())
    .await?)
}

pub async fn delete_account(db: &mut impl Db, provider: Uuid) -> StoreResult<bool> {
    Ok(
        sqlx::query("DELETE FROM server_finance_accounts WHERE provider_uuid = $1")
            .bind(provider)
            .execute(db.conn())
            .await?
            .rows_affected()
            > 0,
    )
}

pub async fn forget_check(db: &mut impl Db, provider: Uuid) -> StoreResult<()> {
    sqlx::query(
        "UPDATE server_finance_accounts SET checked_at = NULL, problem = NULL WHERE provider_uuid = $1",
    )
    .bind(provider)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn record_balance(
    db: &mut impl Db,
    provider: Uuid,
    outcome: &Result<Balance, String>,
    now: DateTime<Utc>,
    today: NaiveDate,
) -> StoreResult<Option<Account>> {
    match outcome {
        Ok(balance) => {
            let saved: Option<Account> = sqlx::query_as(&format!(
                "UPDATE server_finance_accounts SET balance_minor = $2, pending_minor = $3, currency = $4, \
                 hours_left = $5, checked_at = $6, problem = NULL WHERE provider_uuid = $1 RETURNING {ACCOUNT_COLUMNS}"
            ))
            .bind(provider)
            .bind(balance.minor)
            .bind(balance.pending_minor)
            .bind(&balance.currency)
            .bind(balance.hours_left)
            .bind(now)
            .fetch_optional(db.conn())
            .await?;
            if saved.is_some() {
                sqlx::query(
                    "INSERT INTO server_finance_balance_days (provider_uuid, day, balance_minor, currency) \
                     VALUES ($1, $2, $3, $4) ON CONFLICT (provider_uuid, day) DO UPDATE SET \
                     balance_minor = EXCLUDED.balance_minor, currency = EXCLUDED.currency",
                )
                .bind(provider)
                .bind(today)
                .bind(balance.available())
                .bind(&balance.currency)
                .execute(db.conn())
                .await?;
                sqlx::query(
                    "DELETE FROM server_finance_balance_days WHERE provider_uuid = $1 AND day < $2",
                )
                .bind(provider)
                .bind(today - Duration::days(BALANCE_DAYS_KEEP))
                .execute(db.conn())
                .await?;
            }
            Ok(saved)
        }
        Err(problem) => Ok(sqlx::query_as(&format!(
            "UPDATE server_finance_accounts SET checked_at = $2, problem = $3 WHERE provider_uuid = $1 \
             RETURNING {ACCOUNT_COLUMNS}"
        ))
        .bind(provider)
        .bind(now)
        .bind(problem)
        .fetch_optional(db.conn())
        .await?),
    }
}

pub async fn mark_alerted(db: &mut impl Db, provider: Uuid, today: NaiveDate) -> StoreResult<()> {
    sqlx::query("UPDATE server_finance_accounts SET alerted_on = $2 WHERE provider_uuid = $1")
        .bind(provider)
        .bind(today)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn balance_days(
    db: &mut impl Db,
    provider: Uuid,
    currency: &str,
    since: NaiveDate,
) -> StoreResult<Vec<(NaiveDate, i64)>> {
    Ok(sqlx::query_as(
        "SELECT day, balance_minor FROM server_finance_balance_days \
         WHERE provider_uuid = $1 AND currency = $2 AND day >= $3 ORDER BY day",
    )
    .bind(provider)
    .bind(currency)
    .bind(since)
    .fetch_all(db.conn())
    .await?)
}

pub fn burn_per_day(days: &[(NaiveDate, i64)]) -> Option<i64> {
    let (first, last) = (days.first()?, days.last()?);
    let span = (last.0 - first.0).num_days();
    if span < 3 {
        return None;
    }
    let drops: i64 = days
        .windows(2)
        .map(|w| w[0].1.saturating_sub(w[1].1).max(0))
        .sum();
    (drops > 0).then(|| ((drops + span / 2) / span).max(1))
}

pub async fn hours_left(
    db: &mut impl Db,
    account: &Account,
    today: NaiveDate,
) -> StoreResult<Option<i64>> {
    if let Some(hours) = account.hours_left {
        return Ok(Some(i64::from(hours)));
    }
    let (Some(available), Some(currency)) = (account.available(), account.currency.as_deref())
    else {
        return Ok(None);
    };
    let days = balance_days(
        db,
        account.provider_uuid,
        currency,
        today - Duration::days(30),
    )
    .await?;
    Ok(burn_per_day(&days).map(|burn| available.max(0).saturating_mul(24) / burn))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Rate {
    pub currency: String,
    pub rub_micro: i64,
    pub manual: bool,
    pub rate_date: Option<NaiveDate>,
    pub updated_at: DateTime<Utc>,
}

pub async fn rates(db: &mut impl Db) -> StoreResult<Vec<Rate>> {
    Ok(sqlx::query_as(
        "SELECT currency, rub_micro, manual, rate_date, updated_at FROM server_finance_rates ORDER BY currency",
    )
    .fetch_all(db.conn())
    .await?)
}

pub async fn apply_cbr(db: &mut impl Db, rates: &CbrRates, now: DateTime<Utc>) -> StoreResult<()> {
    let codes: Vec<String> = rates.rates.iter().map(|(c, _)| c.clone()).collect();
    let values: Vec<i64> = rates.rates.iter().map(|(_, v)| *v).collect();
    sqlx::query(
        "INSERT INTO server_finance_rates AS r (currency, rub_micro, manual, rate_date, updated_at) \
         SELECT code, micro, false, $3, $4 FROM unnest($1::text[], $2::bigint[]) AS x(code, micro) \
         ON CONFLICT (currency) DO UPDATE SET rub_micro = EXCLUDED.rub_micro, rate_date = EXCLUDED.rate_date, \
         updated_at = EXCLUDED.updated_at WHERE NOT r.manual",
    )
    .bind(&codes)
    .bind(&values)
    .bind(rates.date)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn set_manual_rate(
    db: &mut impl Db,
    currency: &str,
    rub_micro: i64,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO server_finance_rates (currency, rub_micro, manual, rate_date, updated_at) \
         VALUES ($1, $2, true, NULL, $3) ON CONFLICT (currency) DO UPDATE SET rub_micro = EXCLUDED.rub_micro, \
         manual = true, rate_date = NULL, updated_at = EXCLUDED.updated_at",
    )
    .bind(currency)
    .bind(rub_micro)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn clear_manual(db: &mut impl Db, currency: &str) -> StoreResult<bool> {
    Ok(sqlx::query(
        "UPDATE server_finance_rates SET manual = false, rate_date = NULL WHERE currency = $1 AND manual",
    )
    .bind(currency)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn auto_rates_day(db: &mut impl Db) -> StoreResult<Option<DateTime<Utc>>> {
    Ok(sqlx::query_scalar(
        "SELECT max(updated_at) FROM server_finance_rates WHERE NOT manual AND rate_date IS NOT NULL",
    )
    .fetch_one(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FinanceNotice {
    Due {
        title: String,
        payee: Option<String>,
        node: bool,
        amount_minor: Option<i64>,
        currency: String,
        due_at: DateTime<Utc>,
        days_left: i64,
    },
    LowBalance {
        provider: String,
        balance_minor: i64,
        currency: String,
        threshold_minor: i64,
        hours_left: Option<i64>,
    },
}

pub async fn push_notice(
    db: &mut impl Db,
    key: &str,
    notice: &FinanceNotice,
    now: DateTime<Utc>,
) -> StoreResult<bool> {
    let body = serde_json::to_value(notice).unwrap_or(serde_json::Value::Null);
    Ok(sqlx::query(
        "INSERT INTO server_finance_notices (key, body, created_at) VALUES ($1, $2, $3) \
         ON CONFLICT (key) DO NOTHING",
    )
    .bind(key)
    .bind(body)
    .bind(now)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn take_notices(
    db: &mut impl Db,
    send: bool,
    now: DateTime<Utc>,
) -> StoreResult<Vec<FinanceNotice>> {
    let rows: Vec<(String, serde_json::Value, DateTime<Utc>)> = sqlx::query_as(
        "SELECT key, body, created_at FROM server_finance_notices WHERE taken_at IS NULL \
         ORDER BY created_at, key FOR UPDATE SKIP LOCKED",
    )
    .fetch_all(db.conn())
    .await?;
    if !rows.is_empty() {
        let keys: Vec<&str> = rows.iter().map(|(k, _, _)| k.as_str()).collect();
        sqlx::query("UPDATE server_finance_notices SET taken_at = $1 WHERE key = ANY($2)")
            .bind(now)
            .bind(&keys)
            .execute(db.conn())
            .await?;
    }
    sqlx::query("DELETE FROM server_finance_notices WHERE taken_at < $1")
        .bind(now - Duration::days(NOTICES_KEEP_DAYS))
        .execute(db.conn())
        .await?;
    if !send {
        return Ok(Vec::new());
    }
    let fresh = now - Duration::hours(NOTICE_FRESH_HOURS);
    Ok(rows
        .into_iter()
        .filter(|(_, _, created)| *created >= fresh)
        .filter_map(|(_, body, _)| serde_json::from_value(body).ok())
        .collect())
}
