use super::hosters::Hoster;
use super::store::{self, Account, Expense, ExpenseInput, NewPayment, Payment, Rate, Term};
use super::{
    AMOUNT_MAX, MONTHS_MAX, Settings, anchor_for, check_account, convert, local_day, node_amount,
    panel_code, refresh_rates, shift, token_field,
};
use crate::catalog::web::{Admin, WebError};
use crate::context::{BillingNode, ModuleContext};
use crate::error::ModuleError;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Datelike, Duration, FixedOffset, Months, NaiveDate, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sn_domain::access::Permission;
use sn_domain::module::ModuleId;
use sn_store::Db;
use uuid::Uuid;

const TITLE_MAX: usize = 120;
const PROVIDER_MAX: usize = 60;
const TOKEN_MAX: usize = 4096;
const RATE_MAX: i64 = 1_000_000_000_000;
const PRICE_MAX: i64 = 100_000_000;
const CHECK_GAP_SECONDS: i64 = 20;
const SHOWN_RATES: [&str; 2] = ["USD", "EUR"];

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/view", get(view))
        .route("/payments", get(payments))
        .route("/nodes/{billing}", get(node_term))
        .route("/nodes/{billing}/term", put(save_term))
        .route("/nodes/{billing}/paid", post(node_paid))
        .route("/nodes/{billing}/skip", post(node_skip))
        .route("/expenses", post(add_expense))
        .route("/expenses/{id}", put(change_expense).delete(remove_expense))
        .route("/expenses/{id}/paid", post(expense_paid))
        .route("/expenses/{id}/skip", post(expense_skip))
        .route(
            "/accounts/{provider}",
            put(save_account).delete(remove_account),
        )
        .route("/accounts/{provider}/check", post(check_now))
        .route("/rates/{currency}", put(set_rate).delete(clear_rate))
        .with_state(ctx)
}

fn invalid(message: impl Into<String>) -> WebError {
    WebError::rejected("validation.invalid_value", message)
}

fn journal_entry(admin: &Admin, action: &str, details: serde_json::Value) -> sn_store::AuditEntry {
    sn_store::AuditEntry {
        actor_kind: sn_store::ActorKind::Admin,
        actor_id: Some(admin.0.admin_id.0),
        action: action.into(),
        entity_kind: Some("server_finance".into()),
        entity_id: None,
        details,
        ip: None,
    }
}

fn offset_of(ctx: &ModuleContext) -> FixedOffset {
    ctx.core.core_settings().remna_offset()
}

pub fn noon(day: NaiveDate, offset: FixedOffset) -> DateTime<Utc> {
    let local = day.and_time(NaiveTime::from_hms_opt(12, 0, 0).unwrap_or_default());
    (local - Duration::seconds(i64::from(offset.local_minus_utc()))).and_utc()
}

fn month_bounds(today: NaiveDate, offset: FixedOffset) -> (DateTime<Utc>, DateTime<Utc>) {
    let first = today.with_day(1).unwrap_or(today);
    let next = first.checked_add_months(Months::new(1)).unwrap_or(first);
    let start = |day: NaiveDate| {
        (day.and_time(NaiveTime::MIN) - Duration::seconds(i64::from(offset.local_minus_utc())))
            .and_utc()
    };
    (start(first), start(next))
}

fn check_amount(amount: i64) -> Result<i64, WebError> {
    if (1..=AMOUNT_MAX).contains(&amount) {
        Ok(amount)
    } else {
        Err(invalid(
            "сумма должна быть больше нуля и не больше миллиарда",
        ))
    }
}

fn check_months(months: i16) -> Result<i16, WebError> {
    if (1..=MONTHS_MAX).contains(&months) {
        Ok(months)
    } else {
        Err(invalid(format!(
            "срок оплаты — от 1 до {MONTHS_MAX} месяцев"
        )))
    }
}

fn check_currency(raw: &str) -> Result<String, WebError> {
    let code = raw.trim().to_ascii_uppercase();
    if code.len() == 3 && code.chars().all(|c| c.is_ascii_uppercase()) {
        Ok(code)
    } else {
        Err(invalid(
            "валюта — трёхбуквенный код, например RUB, USD или EUR",
        ))
    }
}

fn months_of(term: Option<&Term>) -> u32 {
    term.map_or(1, |t| u32::try_from(t.months.max(1)).unwrap_or(1))
}

#[derive(Debug, Serialize)]
struct NodeView {
    billing_uuid: Uuid,
    node_uuid: Option<Uuid>,
    name: String,
    provider_uuid: Uuid,
    provider: String,
    next_billing_at: DateTime<Utc>,
    due_on: NaiveDate,
    days_left: i64,
    months: u32,
    amount_minor: Option<i64>,
    monthly_minor: Option<i64>,
    next_after: DateTime<Utc>,
}

fn node_view(
    node: &BillingNode,
    term: Option<&Term>,
    offset: FixedOffset,
    today: NaiveDate,
) -> NodeView {
    let months = months_of(term);
    let anchor = anchor_for(
        term.and_then(|t| t.anchor_day),
        node.next_billing_at,
        offset,
    );
    let due_on = local_day(node.next_billing_at, offset);
    NodeView {
        billing_uuid: node.uuid,
        node_uuid: node.node_uuid,
        name: node.name.clone(),
        provider_uuid: node.provider_uuid,
        provider: node.provider.clone(),
        next_billing_at: node.next_billing_at,
        due_on,
        days_left: (due_on - today).num_days(),
        months,
        amount_minor: node_amount(node, term),
        monthly_minor: node.monthly_minor,
        next_after: shift(node.next_billing_at, months, anchor, offset),
    }
}

#[derive(Debug, Serialize)]
struct ExpenseView {
    #[serde(flatten)]
    expense: Expense,
    due_on: Option<NaiveDate>,
    days_left: Option<i64>,
    panel_minor: Option<i64>,
    next_after: Option<DateTime<Utc>>,
}

fn expense_view(
    expense: Expense,
    offset: FixedOffset,
    today: NaiveDate,
    panel: &str,
    rates: &[Rate],
) -> ExpenseView {
    let due_on = expense.due_at.map(|at| local_day(at, offset));
    let next_after = match (expense.months, expense.due_at) {
        (Some(months), Some(due)) => Some(shift(
            due,
            u32::try_from(months).unwrap_or(1),
            anchor_for(expense.anchor_day, due, offset),
            offset,
        )),
        _ => None,
    };
    ExpenseView {
        due_on,
        days_left: due_on.map(|d| (d - today).num_days()),
        panel_minor: convert(expense.amount_minor, &expense.currency, panel, rates).map(|c| c.0),
        next_after,
        expense,
    }
}

#[derive(Debug, Serialize)]
struct AccountView {
    #[serde(flatten)]
    account: Account,
    hoster_title: &'static str,
    has_key: bool,
    available_minor: Option<i64>,
    hours_left_estimate: Option<i64>,
    panel_minor: Option<i64>,
    low: bool,
}

async fn account_view(
    ctx: &ModuleContext,
    account: Account,
    today: NaiveDate,
    panel: &str,
    rates: &[Rate],
) -> Result<AccountView, WebError> {
    let has_key = ctx
        .core
        .module_secret(ModuleId::ServerFinance, &token_field(account.provider_uuid))
        .await?
        .is_some();
    let estimate = if account.hours_left.is_some() {
        None
    } else {
        let mut conn = ctx.store.conn().await?;
        store::hours_left(&mut conn, &account, today).await?
    };
    let available = account.available();
    let panel_minor = match (available, account.currency.as_deref()) {
        (Some(value), Some(currency)) => convert(value, currency, panel, rates).map(|c| c.0),
        _ => None,
    };
    let low = matches!((available, account.threshold_minor), (Some(a), Some(t)) if a < t);
    Ok(AccountView {
        hoster_title: Hoster::parse(&account.hoster).map_or("—", Hoster::title),
        has_key,
        available_minor: available,
        hours_left_estimate: estimate,
        panel_minor,
        low,
        account,
    })
}

#[derive(Debug, Serialize)]
struct HosterView {
    id: &'static str,
    title: &'static str,
    key_hint: &'static str,
    currency: &'static str,
}

#[derive(Debug, Serialize)]
struct RatesView {
    auto: bool,
    list: Vec<Rate>,
}

fn rates_view(settings: &Settings, rates: &[Rate], used: &[String]) -> RatesView {
    RatesView {
        auto: settings.rates_auto,
        list: rates
            .iter()
            .filter(|r| SHOWN_RATES.contains(&r.currency.as_str()) || used.contains(&r.currency))
            .cloned()
            .collect(),
    }
}

#[derive(Debug, Serialize)]
struct MonthView {
    year: i32,
    month: u32,
    expenses_minor: i64,
    expenses_count: i64,
    expenses_unconverted: i64,
    expenses_paid_minor: i64,
    expenses_paid_count: i64,
    expenses_monthly_minor: i64,
}

#[derive(Debug, Serialize)]
struct SettingsView {
    remind_days: Vec<i64>,
    remind_hour: u32,
    overdue_daily: bool,
    balance_hours: i64,
}

#[derive(Debug, Serialize)]
struct View {
    currency: &'static str,
    today: NaiveDate,
    nodes: Vec<NodeView>,
    nodes_problem: Option<String>,
    expenses: Vec<ExpenseView>,
    accounts: Vec<AccountView>,
    hosters: Vec<HosterView>,
    rates: RatesView,
    payments: Vec<Payment>,
    payments_total: i64,
    spent_total_minor: i64,
    month: MonthView,
    settings: SettingsView,
}

async fn view(State(ctx): State<ModuleContext>, admin: Admin) -> Result<Json<View>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let settings = Settings::of(&ctx);
    let offset = offset_of(&ctx);
    let now = ctx.core.now();
    let today = local_day(now, offset);
    let panel = panel_code(ctx.currency);
    let (billing, nodes_problem) = match ctx.core.billing_nodes().await {
        Ok(nodes) => (nodes, None),
        Err(err) => (Vec::new(), Some(err.to_string())),
    };
    let (month_start, month_end) = month_bounds(today, offset);
    let (terms, expenses, accounts, rates, (payments, payments_total), spent, spent_total) = {
        let mut conn = ctx.store.conn().await?;
        (
            store::terms(&mut conn).await?,
            store::open_expenses(&mut conn).await?,
            store::accounts(&mut conn).await?,
            store::rates(&mut conn).await?,
            store::payments(&mut conn, 0, store::PAYMENTS_PAGE_MAX).await?,
            store::spent_between(&mut conn, month_start, month_end, panel).await?,
            store::spent_total(&mut conn, panel).await?,
        )
    };
    let nodes: Vec<NodeView> = billing
        .iter()
        .map(|node| {
            let term = terms.iter().find(|t| t.billing_uuid == node.uuid);
            node_view(node, term, offset, today)
        })
        .collect();
    let expenses: Vec<ExpenseView> = expenses
        .into_iter()
        .map(|e| expense_view(e, offset, today, panel, &rates))
        .collect();
    let in_month: Vec<&ExpenseView> = expenses
        .iter()
        .filter(|e| {
            e.due_on
                .is_some_and(|d| d.year() == today.year() && d.month() == today.month())
        })
        .collect();
    let monthly: i64 = expenses
        .iter()
        .filter_map(|e| {
            let months = i64::from(e.expense.months?);
            e.panel_minor.map(|minor| minor / months.max(1))
        })
        .sum();
    let mut used: Vec<String> = expenses
        .iter()
        .map(|e| e.expense.currency.clone())
        .chain(accounts.iter().filter_map(|a| a.currency.clone()))
        .collect();
    used.sort();
    used.dedup();
    let mut account_views = Vec::new();
    for account in accounts {
        account_views.push(account_view(&ctx, account, today, panel, &rates).await?);
    }
    Ok(Json(View {
        currency: panel,
        today,
        nodes,
        nodes_problem,
        month: MonthView {
            year: today.year(),
            month: today.month(),
            expenses_minor: in_month.iter().filter_map(|e| e.panel_minor).sum::<i64>()
                + spent.minor,
            expenses_count: in_month.len() as i64 + spent.count,
            expenses_unconverted: in_month.iter().filter(|e| e.panel_minor.is_none()).count()
                as i64
                + spent.unconverted,
            expenses_paid_minor: spent.minor,
            expenses_paid_count: spent.count,
            expenses_monthly_minor: monthly,
        },
        expenses,
        accounts: account_views,
        hosters: Hoster::ALL
            .into_iter()
            .map(|h| HosterView {
                id: h.as_str(),
                title: h.title(),
                key_hint: h.key_hint(),
                currency: h.default_currency(),
            })
            .collect(),
        rates: rates_view(&settings, &rates, &used),
        payments,
        payments_total,
        spent_total_minor: spent_total,
        settings: SettingsView {
            remind_days: settings.remind_days.clone(),
            remind_hour: settings.remind_hour,
            overdue_daily: settings.overdue_daily,
            balance_hours: settings.balance_hours,
        },
    }))
}

#[derive(Debug, Deserialize)]
struct PageQuery {
    #[serde(default)]
    offset: i64,
}

#[derive(Debug, Serialize)]
struct PaymentsPage {
    items: Vec<Payment>,
    total: i64,
}

async fn payments(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<PageQuery>,
) -> Result<Json<PaymentsPage>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let mut conn = ctx.store.conn().await?;
    let (items, total) = store::payments(&mut conn, query.offset, store::PAYMENTS_PAGE_MAX).await?;
    Ok(Json(PaymentsPage { items, total }))
}

async fn find_node(ctx: &ModuleContext, billing: Uuid) -> Result<BillingNode, WebError> {
    ctx.core
        .billing_nodes()
        .await?
        .into_iter()
        .find(|n| n.uuid == billing)
        .ok_or_else(|| ModuleError::NotFound("оплата ноды").into())
}

async fn node_term(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(billing): Path<Uuid>,
) -> Result<Json<NodeView>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let node = find_node(&ctx, billing).await?;
    let term = {
        let mut conn = ctx.store.conn().await?;
        store::term(&mut conn, billing).await?
    };
    let offset = offset_of(&ctx);
    let today = local_day(ctx.core.now(), offset);
    Ok(Json(node_view(&node, term.as_ref(), offset, today)))
}

#[derive(Debug, Deserialize)]
struct TermInput {
    months: i16,
    #[serde(default)]
    amount_minor: Option<i64>,
}

#[derive(Debug, Serialize)]
struct Moved {
    next_billing_at: DateTime<Utc>,
}

async fn save_term(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(billing): Path<Uuid>,
    Json(input): Json<TermInput>,
) -> Result<Json<NodeView>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let months = check_months(input.months)?;
    let amount = input.amount_minor.map(check_amount).transpose()?;
    let node = find_node(&ctx, billing).await?;
    let node_uuid = node
        .node_uuid
        .ok_or_else(|| invalid("у этой записи оплаты нет ноды — цену задать нельзя"))?;
    let span = i64::from(months);
    let monthly = amount.map(|a| (a + span / 2) / span);
    if monthly.is_some_and(|m| !(1..=PRICE_MAX).contains(&m)) {
        return Err(invalid("цена за месяц выходит за допустимые пределы"));
    }
    ctx.core
        .set_node_price(node_uuid, monthly, admin.0.admin_id)
        .await?;
    let mut tx = ctx.store.begin().await?;
    let term = store::save_term(&mut tx, billing, Some(node_uuid), months, amount).await?;
    tx.audit()
        .record(&journal_entry(
            &admin,
            "server_finance.term_saved",
            json!({
                "billing_node": billing,
                "node_name": node.name,
                "months": months,
                "amount_minor": amount,
                "monthly_minor": monthly,
            }),
        ))
        .await?;
    tx.commit().await?;
    let offset = offset_of(&ctx);
    let today = local_day(ctx.core.now(), offset);
    let node = BillingNode {
        monthly_minor: monthly,
        ..node
    };
    Ok(Json(node_view(&node, Some(&term), offset, today)))
}

#[derive(Debug, Default, Deserialize)]
struct PaidInput {
    #[serde(default)]
    amount_minor: Option<i64>,
}

async fn node_paid(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(billing): Path<Uuid>,
    Json(input): Json<PaidInput>,
) -> Result<Json<Moved>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let offset = offset_of(&ctx);
    let node = find_node(&ctx, billing).await?;
    let term = {
        let mut conn = ctx.store.conn().await?;
        store::term(&mut conn, billing).await?
    };
    let amount = match input.amount_minor {
        Some(amount) => check_amount(amount)?,
        None => node_amount(&node, term.as_ref())
            .ok_or_else(|| invalid("укажите сумму: цена ноды не задана"))?,
    };
    let anchor = anchor_for(
        term.as_ref().and_then(|t| t.anchor_day),
        node.next_billing_at,
        offset,
    );
    let next = shift(
        node.next_billing_at,
        months_of(term.as_ref()),
        anchor,
        offset,
    );
    ctx.core
        .pay_billing_node(billing, amount, next, Some(admin.0.admin_id))
        .await?;
    let mut tx = ctx.store.begin().await?;
    store::set_anchor(&mut tx, billing, node.node_uuid, anchor as i16).await?;
    tx.commit().await?;
    Ok(Json(Moved {
        next_billing_at: next,
    }))
}

async fn node_skip(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(billing): Path<Uuid>,
) -> Result<Json<Moved>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let offset = offset_of(&ctx);
    let node = find_node(&ctx, billing).await?;
    let term = {
        let mut conn = ctx.store.conn().await?;
        store::term(&mut conn, billing).await?
    };
    let months = months_of(term.as_ref());
    let anchor = anchor_for(
        term.as_ref().and_then(|t| t.anchor_day),
        node.next_billing_at,
        offset,
    );
    let next = shift(node.next_billing_at, months, anchor, offset);
    ctx.core
        .move_billing_node(billing, next, Some(admin.0.admin_id))
        .await?;
    let mut tx = ctx.store.begin().await?;
    store::set_anchor(&mut tx, billing, node.node_uuid, anchor as i16).await?;
    tx.audit()
        .record(&journal_entry(
            &admin,
            "server_finance.node_skipped",
            json!({
                "billing_node": billing,
                "node_name": node.name,
                "from": node.next_billing_at,
                "next_billing_at": next,
                "months": months,
            }),
        ))
        .await?;
    tx.commit().await?;
    Ok(Json(Moved {
        next_billing_at: next,
    }))
}

#[derive(Debug, Deserialize)]
struct ExpenseBody {
    title: String,
    #[serde(default)]
    payee: Option<String>,
    amount_minor: i64,
    currency: String,
    #[serde(default)]
    months: Option<i16>,
    #[serde(default)]
    due_on: Option<NaiveDate>,
}

fn expense_input(body: ExpenseBody, offset: FixedOffset) -> Result<ExpenseInput, WebError> {
    let title = body.title.trim().to_string();
    if title.is_empty() || title.chars().count() > TITLE_MAX {
        return Err(invalid(format!("название — от 1 до {TITLE_MAX} символов")));
    }
    let payee = body
        .payee
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty());
    if payee
        .as_ref()
        .is_some_and(|p| p.chars().count() > TITLE_MAX)
    {
        return Err(invalid(format!("«Кому» — не длиннее {TITLE_MAX} символов")));
    }
    Ok(ExpenseInput {
        title,
        payee,
        amount_minor: check_amount(body.amount_minor)?,
        currency: check_currency(&body.currency)?,
        months: body.months.map(check_months).transpose()?,
        due_at: body.due_on.map(|d| noon(d, offset)),
        anchor_day: body.due_on.and_then(|d| i16::try_from(d.day()).ok()),
    })
}

fn expense_details(expense: &Expense, offset: FixedOffset) -> serde_json::Value {
    json!({
        "id": expense.id,
        "title": expense.title,
        "payee": expense.payee,
        "amount_minor": expense.amount_minor,
        "currency": expense.currency,
        "months": expense.months,
        "due_on": expense.due_at.map(|at| local_day(at, offset)),
    })
}

async fn add_expense(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<ExpenseBody>,
) -> Result<Json<Expense>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let offset = offset_of(&ctx);
    let input = expense_input(body, offset)?;
    let mut tx = ctx.store.begin().await?;
    let expense = store::add_expense(&mut tx, &input).await?;
    tx.audit()
        .record(&journal_entry(
            &admin,
            "server_finance.expense_added",
            expense_details(&expense, offset),
        ))
        .await?;
    tx.commit().await?;
    Ok(Json(expense))
}

async fn change_expense(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<ExpenseBody>,
) -> Result<Json<Expense>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let offset = offset_of(&ctx);
    let input = expense_input(body, offset)?;
    let mut tx = ctx.store.begin().await?;
    let expense = store::update_expense(&mut tx, id, &input)
        .await?
        .ok_or(ModuleError::NotFound("расход"))?;
    tx.audit()
        .record(&journal_entry(
            &admin,
            "server_finance.expense_changed",
            expense_details(&expense, offset),
        ))
        .await?;
    tx.commit().await?;
    Ok(Json(expense))
}

async fn remove_expense(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Expense>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let offset = offset_of(&ctx);
    let mut tx = ctx.store.begin().await?;
    let expense = store::close_expense(&mut tx, id, ctx.core.now())
        .await?
        .ok_or(ModuleError::NotFound("расход"))?;
    tx.audit()
        .record(&journal_entry(
            &admin,
            "server_finance.expense_removed",
            expense_details(&expense, offset),
        ))
        .await?;
    tx.commit().await?;
    Ok(Json(expense))
}

#[derive(Debug, Serialize)]
struct ExpensePaidView {
    payment: Payment,
    next_due_at: Option<DateTime<Utc>>,
}

async fn expense_paid(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(input): Json<PaidInput>,
) -> Result<Json<ExpensePaidView>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let offset = offset_of(&ctx);
    let now = ctx.core.now();
    let today = local_day(now, offset);
    let panel = panel_code(ctx.currency);
    let mut tx = ctx.store.begin().await?;
    let expense = store::open_expense(&mut tx, id)
        .await?
        .ok_or(ModuleError::NotFound("расход"))?;
    let amount = check_amount(input.amount_minor.unwrap_or(expense.amount_minor))?;
    let rates = store::rates(&mut tx).await?;
    let converted = convert(amount, &expense.currency, panel, &rates);
    let payment = store::add_payment(
        &mut tx,
        &NewPayment {
            expense_id: Some(expense.id),
            title: &expense.title,
            payee: expense.payee.as_deref(),
            amount_minor: amount,
            currency: &expense.currency,
            rate_micro: converted.map(|c| c.1),
            panel_minor: converted.map(|c| c.0),
            panel_currency: panel,
            paid_at: now,
            admin_id: Some(admin.0.admin_id.0),
        },
    )
    .await?;
    let next = match expense.months {
        Some(months) => {
            let due = expense.due_at.unwrap_or_else(|| noon(today, offset));
            let anchor = anchor_for(expense.anchor_day, due, offset);
            let next = shift(due, u32::try_from(months).unwrap_or(1), anchor, offset);
            store::move_expense(&mut tx, expense.id, next, anchor as i16).await?;
            Some(next)
        }
        None => {
            store::close_expense(&mut tx, expense.id, now).await?;
            None
        }
    };
    tx.audit()
        .record(&journal_entry(
            &admin,
            "server_finance.expense_paid",
            json!({
                "id": expense.id,
                "title": expense.title,
                "amount_minor": amount,
                "currency": expense.currency,
                "panel_minor": payment.panel_minor,
                "next_due_on": next.map(|at| local_day(at, offset)),
            }),
        ))
        .await?;
    tx.commit().await?;
    Ok(Json(ExpensePaidView {
        payment,
        next_due_at: next,
    }))
}

#[derive(Debug, Serialize)]
struct ExpenseMoved {
    next_due_at: DateTime<Utc>,
}

async fn expense_skip(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<ExpenseMoved>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let offset = offset_of(&ctx);
    let mut tx = ctx.store.begin().await?;
    let expense = store::open_expense(&mut tx, id)
        .await?
        .ok_or(ModuleError::NotFound("расход"))?;
    let Some(months) = expense.months else {
        return Err(invalid(
            "разовый расход нельзя пропустить: отметьте оплату или удалите его",
        ));
    };
    let Some(due) = expense.due_at else {
        return Err(invalid("у расхода не указана дата оплаты"));
    };
    let anchor = anchor_for(expense.anchor_day, due, offset);
    let next = shift(due, u32::try_from(months).unwrap_or(1), anchor, offset);
    store::move_expense(&mut tx, expense.id, next, anchor as i16).await?;
    tx.audit()
        .record(&journal_entry(
            &admin,
            "server_finance.expense_skipped",
            json!({
                "id": expense.id,
                "title": expense.title,
                "from": local_day(due, offset),
                "next_due_on": local_day(next, offset),
            }),
        ))
        .await?;
    tx.commit().await?;
    Ok(Json(ExpenseMoved { next_due_at: next }))
}

#[derive(Debug, Deserialize)]
struct AccountBody {
    provider: String,
    hoster: String,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    threshold_minor: Option<i64>,
}

async fn save_account(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(provider_uuid): Path<Uuid>,
    Json(body): Json<AccountBody>,
) -> Result<Json<AccountView>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let name = body.provider.trim();
    if name.is_empty() || name.chars().count() > PROVIDER_MAX {
        return Err(invalid(format!(
            "название провайдера — от 1 до {PROVIDER_MAX} символов"
        )));
    }
    let hoster =
        Hoster::parse(&body.hoster).ok_or_else(|| invalid("выберите хостера из списка"))?;
    if body
        .threshold_minor
        .is_some_and(|t| !(0..=AMOUNT_MAX).contains(&t))
    {
        return Err(invalid("порог должен быть от нуля до миллиарда"));
    }
    let token = body
        .token
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    if token.is_some_and(|t| {
        t.len() > TOKEN_MAX || t.chars().any(|c| c.is_whitespace() || c.is_control())
    }) {
        return Err(invalid("ключ API — одна строка без пробелов"));
    }
    let before = {
        let mut conn = ctx.store.conn().await?;
        store::account(&mut conn, provider_uuid).await?
    };
    if let Some(token) = token {
        ctx.core
            .set_module_secret(
                ModuleId::ServerFinance,
                &token_field(provider_uuid),
                Some(token),
                Some(admin.0.admin_id),
            )
            .await?;
    }
    let mut tx = ctx.store.begin().await?;
    let saved = store::save_account(
        &mut tx,
        provider_uuid,
        name,
        hoster.as_str(),
        body.threshold_minor,
    )
    .await?;
    if token.is_some() {
        store::forget_check(&mut tx, provider_uuid).await?;
    }
    tx.audit()
        .record(&journal_entry(
            &admin,
            "server_finance.account_saved",
            json!({
                "provider": provider_uuid,
                "name": name,
                "hoster": hoster.as_str(),
                "threshold_minor": body.threshold_minor,
                "key_changed": token.is_some(),
            }),
        ))
        .await?;
    tx.commit().await?;
    let hoster_changed = before.as_ref().is_none_or(|b| b.hoster != hoster.as_str());
    let has_key = token.is_some()
        || ctx
            .core
            .module_secret(ModuleId::ServerFinance, &token_field(provider_uuid))
            .await?
            .is_some();
    let account = if has_key && (token.is_some() || hoster_changed) {
        check_account(&ctx, &saved).await?
    } else {
        saved
    };
    let offset = offset_of(&ctx);
    let today = local_day(ctx.core.now(), offset);
    let rates = {
        let mut conn = ctx.store.conn().await?;
        store::rates(&mut conn).await?
    };
    Ok(Json(
        account_view(&ctx, account, today, panel_code(ctx.currency), &rates).await?,
    ))
}

async fn remove_account(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(provider_uuid): Path<Uuid>,
) -> Result<Json<serde_json::Value>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let exists = {
        let mut conn = ctx.store.conn().await?;
        store::account(&mut conn, provider_uuid).await?
    };
    let Some(account) = exists else {
        return Err(ModuleError::NotFound("подключение баланса").into());
    };
    ctx.core
        .set_module_secret(
            ModuleId::ServerFinance,
            &token_field(provider_uuid),
            None,
            Some(admin.0.admin_id),
        )
        .await?;
    let mut tx = ctx.store.begin().await?;
    store::delete_account(&mut tx, provider_uuid).await?;
    tx.audit()
        .record(&journal_entry(
            &admin,
            "server_finance.account_removed",
            json!({
                "provider": provider_uuid,
                "name": account.provider,
                "hoster": account.hoster,
            }),
        ))
        .await?;
    tx.commit().await?;
    Ok(Json(json!({ "removed": true })))
}

async fn check_now(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(provider_uuid): Path<Uuid>,
) -> Result<Json<AccountView>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let now = ctx.core.now();
    let (account, rates) = {
        let mut conn = ctx.store.conn().await?;
        (
            store::account(&mut conn, provider_uuid)
                .await?
                .ok_or(ModuleError::NotFound("подключение баланса"))?,
            store::rates(&mut conn).await?,
        )
    };
    let recent = account
        .checked_at
        .is_some_and(|at| now - at < Duration::seconds(CHECK_GAP_SECONDS));
    let account = if recent {
        account
    } else {
        check_account(&ctx, &account).await?
    };
    let today = local_day(now, offset_of(&ctx));
    Ok(Json(
        account_view(&ctx, account, today, panel_code(ctx.currency), &rates).await?,
    ))
}

#[derive(Debug, Deserialize)]
struct RateBody {
    rub_micro: i64,
}

#[derive(Debug, Serialize)]
struct RatesReply {
    rates: RatesView,
    problem: Option<String>,
}

async fn rates_reply(
    ctx: &ModuleContext,
    problem: Option<String>,
) -> Result<Json<RatesReply>, WebError> {
    let settings = Settings::of(ctx);
    let mut conn = ctx.store.conn().await?;
    let rates = store::rates(&mut conn).await?;
    let used: Vec<String> = store::open_expenses(&mut conn)
        .await?
        .into_iter()
        .map(|e| e.currency)
        .chain(
            store::accounts(&mut conn)
                .await?
                .into_iter()
                .filter_map(|a| a.currency),
        )
        .collect();
    Ok(Json(RatesReply {
        rates: rates_view(&settings, &rates, &used),
        problem,
    }))
}

async fn set_rate(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(currency): Path<String>,
    Json(body): Json<RateBody>,
) -> Result<Json<RatesReply>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let code = check_currency(&currency)?;
    if code == "RUB" {
        return Err(invalid("курс рубля к рублю менять не нужно"));
    }
    if !(1..=RATE_MAX).contains(&body.rub_micro) {
        return Err(invalid("курс должен быть больше нуля"));
    }
    let mut tx = ctx.store.begin().await?;
    store::set_manual_rate(&mut tx, &code, body.rub_micro, ctx.core.now()).await?;
    tx.audit()
        .record(&journal_entry(
            &admin,
            "server_finance.rate_set",
            json!({ "currency": code, "rub_micro": body.rub_micro }),
        ))
        .await?;
    tx.commit().await?;
    rates_reply(&ctx, None).await
}

async fn clear_rate(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(currency): Path<String>,
) -> Result<Json<RatesReply>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let code = check_currency(&currency)?;
    let mut tx = ctx.store.begin().await?;
    if !store::clear_manual(&mut tx, &code).await? {
        return Err(ModuleError::NotFound("свой курс").into());
    }
    tx.audit()
        .record(&journal_entry(
            &admin,
            "server_finance.rate_cleared",
            json!({ "currency": code }),
        ))
        .await?;
    tx.commit().await?;
    let problem = if Settings::of(&ctx).rates_auto {
        refresh_rates(&ctx).await?.err()
    } else {
        None
    };
    rates_reply(&ctx, problem).await
}
