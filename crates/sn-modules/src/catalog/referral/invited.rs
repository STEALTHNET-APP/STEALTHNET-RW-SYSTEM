use super::rewards::own_money;
use super::store::{self, count};
use super::terms::{self, Model};
use super::{ensure_code, routes};
use crate::catalog::web::{Admin, Customer, WebError};
use crate::catalog::{analytics, installation_currency, module_config};
use crate::context::ModuleContext;
use crate::module::ModuleConfig;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::lang;
use sn_domain::module::ModuleId;
use sn_domain::money::{Currency, Money};
use sn_domain::settings::SettingField;
use sn_store::{
    ActorKind, AuditEntry, Db, StoreError, StoreResult, audit_entity, effective_status,
    referral_audit,
};

pub const VIEW_KEY: &str = "invited_view";
pub const OPENS_AT: u32 = 5;
pub const NAME_MAX: usize = 40;
const PAGE: u32 = 20;
const PAGE_MAX: u32 = 100;
const ALIAS_ROUNDS: usize = 40;
const VIEWS: [&str; 3] = ["none", "summary", "list"];
const VIEW_LABELS: [&str; 3] = ["Ничего нового", "Сводку", "Сводку и список"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    #[default]
    None,
    Summary,
    List,
}

impl View {
    pub const fn as_str(self) -> &'static str {
        match self {
            View::None => VIEWS[0],
            View::Summary => VIEWS[1],
            View::List => VIEWS[2],
        }
    }

    fn parse(value: &str) -> Option<Self> {
        [View::None, View::Summary, View::List]
            .into_iter()
            .find(|v| v.as_str() == value)
    }

    fn decode(value: Option<String>) -> StoreResult<Option<Self>> {
        value
            .map(|v| {
                View::parse(&v).ok_or_else(|| {
                    StoreError::Decode(format!("что пригласивший видит о приглашённых: {v}"))
                })
            })
            .transpose()
    }
}

pub(super) fn setting() -> SettingField {
    SettingField::select(
        VIEW_KEY,
        "Что пригласившие видят о приглашённых",
        "Сводка: сколько приглашённых оплатили и пользуются. Список: ещё и каждый приглашённый под случайным номером, \
         без почты, Telegram и номера клиента. Одному клиенту можно открыть больше или меньше в его карточке",
        &VIEWS,
    )
    .labels(&VIEW_LABELS)
    .with_default(VIEWS[0])
}

fn configured(config: &ModuleConfig) -> Option<View> {
    match config.get(VIEW_KEY) {
        None | Some(serde_json::Value::Null) => Some(View::None),
        Some(serde_json::Value::String(s)) if s.trim().is_empty() => Some(View::None),
        Some(value) => value.as_str().and_then(View::parse),
    }
}

pub(super) fn check(config: &ModuleConfig) -> Result<(), String> {
    configured(config)
        .map(|_| ())
        .ok_or_else(|| format!("{VIEW_KEY}: none, summary или list"))
}

async fn general_view(db: &mut impl Db) -> StoreResult<View> {
    Ok(configured(&module_config(db, ModuleId::Referral).await?).unwrap_or_default())
}

async fn personal_view(db: &mut impl Db, client_id: ClientId) -> StoreResult<Option<View>> {
    let found: Option<Option<String>> =
        sqlx::query_scalar("SELECT invited_view FROM referral_codes WHERE client_id = $1")
            .bind(client_id.0)
            .fetch_optional(db.conn())
            .await?;
    View::decode(found.flatten())
}

pub async fn view_of(db: &mut impl Db, client_id: ClientId) -> StoreResult<View> {
    match personal_view(db, client_id).await? {
        Some(own) => Ok(own),
        None => general_view(db).await,
    }
}

fn named(view: Option<View>) -> &'static str {
    view.map_or("general", View::as_str)
}

pub async fn set_view(
    ctx: &ModuleContext,
    client_id: ClientId,
    view: Option<View>,
    admin_id: AdminId,
) -> StoreResult<()> {
    let mut tx = ctx.store.begin().await?;
    tx.clients().get(client_id).await?;
    ensure_code(&mut tx, client_id).await?;
    let before: Option<String> = sqlx::query_scalar(
        "SELECT invited_view FROM referral_codes WHERE client_id = $1 FOR UPDATE",
    )
    .bind(client_id.0)
    .fetch_one(tx.conn())
    .await?;
    let before = View::decode(before)?;
    if before != view {
        sqlx::query("UPDATE referral_codes SET invited_view = $2 WHERE client_id = $1")
            .bind(client_id.0)
            .bind(view.map(View::as_str))
            .execute(tx.conn())
            .await?;
        tx.audit()
            .record(&AuditEntry {
                actor_kind: ActorKind::Admin,
                actor_id: Some(admin_id.0),
                action: referral_audit::INVITED_VIEW_CHANGED.into(),
                entity_kind: Some(audit_entity::CLIENT.into()),
                entity_id: Some(client_id.0),
                details: serde_json::json!({ "view_before": named(before), "view": named(view) }),
                ip: None,
            })
            .await?;
    }
    tx.commit().await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FriendStatus {
    Active,
    Unpaid,
    Trial,
    Expired,
    Nothing,
}

impl FriendStatus {
    const ALL: [FriendStatus; 5] = [
        FriendStatus::Active,
        FriendStatus::Unpaid,
        FriendStatus::Trial,
        FriendStatus::Expired,
        FriendStatus::Nothing,
    ];

    const fn as_str(self) -> &'static str {
        match self {
            FriendStatus::Active => "active",
            FriendStatus::Unpaid => "unpaid",
            FriendStatus::Trial => "trial",
            FriendStatus::Expired => "expired",
            FriendStatus::Nothing => "nothing",
        }
    }

    fn parse(value: &str) -> StoreResult<Self> {
        FriendStatus::ALL
            .into_iter()
            .find(|s| s.as_str() == value)
            .ok_or_else(|| StoreError::Decode(format!("подписка приглашённого: {value}")))
    }
}

fn friends_sql() -> String {
    format!(
        "WITH friends AS (SELECT l.client_id, c.deleted_at IS NOT NULL AS gone, c.created_at \
             FROM referral_links l JOIN clients c ON c.id = l.client_id WHERE l.referrer_id = $1), \
         pays AS (SELECT p.client_id, count(*) AS payments FROM friends f \
             JOIN payments p ON p.client_id = f.client_id JOIN orders o ON o.id = p.order_id \
             WHERE p.status IN ('paid', 'partially_refunded') AND o.status <> 'refunded' \
             AND p.amount_minor > 0 AND p.provider <> 'manual' AND o.kind IN ('new', 'renewal', 'change') \
             AND (p.provider <> 'balance' OR o.intent ->> 'type' = 'imported' OR {own}) \
             GROUP BY p.client_id), \
         subs AS (SELECT s.client_id, \
             bool_or(s.ended_at IS NULL AND s.kind <> 'trial' AND {status} IN ('active', 'limited')) AS live, \
             bool_or(s.ended_at IS NULL AND s.kind = 'trial' AND {status} IN ('active', 'limited')) AS trial \
             FROM friends f JOIN subscriptions s ON s.client_id = f.client_id GROUP BY s.client_id), \
         facts AS (SELECT f.client_id, f.gone, f.created_at, COALESCE(p.payments, 0) AS payments, \
             CASE WHEN s.live AND p.payments > 0 THEN 'active' WHEN s.live THEN 'unpaid' \
                 WHEN s.trial THEN 'trial' WHEN s.client_id IS NOT NULL THEN 'expired' ELSE 'nothing' END AS status \
             FROM friends f LEFT JOIN pays p ON p.client_id = f.client_id \
             LEFT JOIN subs s ON s.client_id = f.client_id) ",
        own = own_money("p"),
        status = effective_status("s", "now()"),
    )
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub invited: u32,
    pub paid: u32,
    pub active: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub active: u32,
    pub unpaid: u32,
    pub trial: u32,
    pub expired: u32,
    pub nothing: u32,
    pub deleted: u32,
}

impl Counts {
    pub const fn listed(&self) -> u32 {
        self.active + self.unpaid + self.trial + self.expired + self.nothing
    }
}

async fn tally(db: &mut impl Db, referrer: ClientId) -> StoreResult<(Summary, Counts)> {
    let rows: Vec<(bool, String, i64, i64)> = sqlx::query_as(&format!(
        "{} SELECT gone, status, count(*), count(*) FILTER (WHERE payments > 0) FROM facts GROUP BY gone, status",
        friends_sql()
    ))
    .bind(referrer.0)
    .fetch_all(db.conn())
    .await?;
    let mut counts = Counts::default();
    let mut paid = 0;
    for (gone, status, people, payers) in rows {
        let people = count(people);
        paid += count(payers);
        if gone {
            counts.deleted += people;
            continue;
        }
        *match FriendStatus::parse(&status)? {
            FriendStatus::Active => &mut counts.active,
            FriendStatus::Unpaid => &mut counts.unpaid,
            FriendStatus::Trial => &mut counts.trial,
            FriendStatus::Expired => &mut counts.expired,
            FriendStatus::Nothing => &mut counts.nothing,
        } = people;
    }
    let summary = Summary {
        invited: counts.listed() + counts.deleted,
        paid,
        active: counts.active,
    };
    Ok((summary, counts))
}

const fn alias_range(people: i64) -> (i32, i32) {
    match people {
        ..=2_000 => (1_000, 9_000),
        2_001..=20_000 => (10_000, 90_000),
        20_001..=200_000 => (100_000, 900_000),
        _ => (100_000_000, 900_000_000),
    }
}

async fn ensure_aliases(
    db: &mut impl Db,
    referrer: ClientId,
    only: Option<ClientId>,
) -> StoreResult<()> {
    let known: i64 = sqlx::query_scalar(
        "SELECT GREATEST((SELECT count(*) FROM referral_links WHERE referrer_id = $1), \
             (SELECT count(*) FROM referral_aliases WHERE referrer_id = $1))",
    )
    .bind(referrer.0)
    .fetch_one(db.conn())
    .await?;
    let (from, span) = alias_range(known);
    for _ in 0..ALIAS_ROUNDS {
        let missing: i64 = sqlx::query_scalar(
            "WITH missing AS (SELECT l.client_id FROM referral_links l WHERE l.referrer_id = $1 \
                 AND ($4::bigint IS NULL OR l.client_id = $4) \
                 AND NOT EXISTS (SELECT 1 FROM referral_aliases a WHERE a.client_id = l.client_id AND a.referrer_id = $1)), \
             added AS (INSERT INTO referral_aliases (client_id, referrer_id, alias) \
                 SELECT client_id, $1, $2 + floor(random() * $3)::integer FROM missing \
                 ON CONFLICT DO NOTHING RETURNING 1) \
             SELECT (SELECT count(*) FROM missing) - (SELECT count(*) FROM added)",
        )
        .bind(referrer.0)
        .bind(from)
        .bind(span)
        .bind(only.map(|id| id.0))
        .fetch_one(db.conn())
        .await?;
        if missing == 0 {
            return Ok(());
        }
    }
    Err(StoreError::Conflict {
        constraint: Some("referral_aliases_alias_key".into()),
        message: "не удалось подобрать номер приглашённого".into(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Consent {
    pub alias: i32,
    pub name: Option<String>,
}

async fn curious_referrer(db: &mut impl Db, client_id: ClientId) -> StoreResult<Option<ClientId>> {
    let Some(referrer) = store::referrer_of(db, client_id).await? else {
        return Ok(None);
    };
    if super::rewards::blocked(db, referrer).await? || view_of(db, referrer).await? != View::List {
        return Ok(None);
    }
    Ok(Some(referrer))
}

async fn consent(db: &mut impl Db, client_id: ClientId) -> StoreResult<Option<Consent>> {
    let Some(referrer) = curious_referrer(db, client_id).await? else {
        return Ok(None);
    };
    ensure_aliases(db, referrer, Some(client_id)).await?;
    let row: Option<(i32, Option<String>)> = sqlx::query_as(
        "SELECT alias, shown_name FROM referral_aliases WHERE client_id = $1 AND referrer_id = $2",
    )
    .bind(client_id.0)
    .bind(referrer.0)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.map(|(alias, name)| Consent { alias, name }))
}

pub fn clean_name(raw: &str) -> Option<String> {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let name = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !hidden(*c))
        .collect::<String>()
        .trim()
        .to_string();
    (name.chars().count() <= NAME_MAX && name.chars().any(char::is_alphanumeric)).then_some(name)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListState {
    pub open: bool,
    pub opens_at: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Glance {
    pub summary: Option<Summary>,
    pub list: Option<ListState>,
    pub consent: Option<Consent>,
}

pub async fn glance(ctx: &ModuleContext, client_id: ClientId) -> StoreResult<Glance> {
    let mut conn = ctx.store.conn().await?;
    let consent = consent(&mut conn, client_id).await?;
    let view = view_of(&mut conn, client_id).await?;
    if view == View::None {
        return Ok(Glance {
            summary: None,
            list: None,
            consent,
        });
    }
    let (summary, counts) = tally(&mut conn, client_id).await?;
    Ok(Glance {
        summary: Some(summary),
        list: (view == View::List).then(|| ListState {
            open: counts.listed() >= OPENS_AT,
            opens_at: OPENS_AT,
        }),
        consent,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FriendGift {
    pub days: u32,
    pub plan: Option<String>,
    pub waiting: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Friend {
    pub alias: i32,
    pub name: Option<String>,
    pub month: String,
    pub status: FriendStatus,
    pub payments: u32,
    pub earned: Money,
    pub gift: Option<FriendGift>,
}

#[derive(sqlx::FromRow)]
struct FriendRow {
    alias: i32,
    shown_name: Option<String>,
    month: String,
    status: String,
    payments: i64,
    earned: i64,
    gift: Option<sqlx::types::Json<terms::Gift>>,
    gift_status: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rest {
    pub deeper: Money,
    pub other: Money,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FriendsPage {
    pub items: Vec<Friend>,
    pub next: Option<String>,
    pub gifts: bool,
    pub counts: Counts,
    pub rest: Rest,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct FriendsQuery {
    #[serde(default)]
    pub status: Option<FriendStatus>,
    #[serde(default)]
    pub after: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
}

fn cursor(raw: &str) -> Option<(String, i32)> {
    let (month, alias) = raw.split_once('.')?;
    let shaped = month.len() == 7
        && month.bytes().enumerate().all(|(i, b)| {
            if i == 4 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    shaped
        .then(|| alias.parse().ok())
        .flatten()
        .map(|alias| (month.to_string(), alias))
}

const CREDITS: &str = "credits AS (SELECT referral_id, level, amount_minor - reversed_minor AS minor \
         FROM referral_credits WHERE referrer_id = $1 AND currency = $2 AND credited_at IS NOT NULL \
     UNION ALL SELECT referral_id, level, amount_minor FROM legacy_referral_credits \
         WHERE referrer_id = $1 AND currency = $2)";

async fn rest(db: &mut impl Db, referrer: ClientId, currency: Currency) -> StoreResult<Rest> {
    let (deeper, other): (i64, i64) = sqlx::query_as(&format!(
        "WITH {CREDITS} SELECT COALESCE(sum(c.minor) FILTER (WHERE c.level > 1), 0)::bigint, \
             COALESCE(sum(c.minor) FILTER (WHERE c.level = 1 AND f.client_id IS NULL), 0)::bigint \
         FROM credits c LEFT JOIN (SELECT l.client_id FROM referral_links l JOIN clients k ON k.id = l.client_id \
             WHERE l.referrer_id = $1 AND k.deleted_at IS NULL) f ON f.client_id = c.referral_id"
    ))
    .bind(referrer.0)
    .bind(currency.code())
    .fetch_one(db.conn())
    .await?;
    Ok(Rest {
        deeper: Money::new(deeper, currency),
        other: Money::new(other, currency),
    })
}

pub async fn friends(
    ctx: &ModuleContext,
    referrer: ClientId,
    query: &FriendsQuery,
) -> Result<FriendsPage, WebError> {
    let after = match query.after.as_deref() {
        None => None,
        Some(raw) => Some(cursor(raw).ok_or_else(|| {
            WebError::rejected("validation.invalid_value", "after: неверное место в списке")
        })?),
    };
    let mut conn = ctx.store.conn().await?;
    let closed = || {
        WebError::new(
            StatusCode::FORBIDDEN,
            "referral.list_closed",
            lang::pick(
                "Список приглашённых закрыт",
                "The list of invited friends is closed",
            ),
        )
    };
    if view_of(&mut conn, referrer).await? != View::List {
        return Err(closed());
    }
    let (_, counts) = tally(&mut conn, referrer).await?;
    if counts.listed() < OPENS_AT {
        return Err(closed());
    }
    ensure_aliases(&mut conn, referrer, None).await?;
    let currency = installation_currency(&mut conn).await?;
    let gifts = terms::current(&mut conn).await?.model == Model::Gift;
    let minutes = analytics::offset(&mut conn).await?.local_minus_utc() / 60;
    let limit = query.limit.unwrap_or(PAGE).clamp(1, PAGE_MAX);
    let (month, alias) = after.unzip();
    let rows: Vec<FriendRow> = sqlx::query_as(&format!(
        "{friends}, {CREDITS}, \
         sums AS (SELECT referral_id, sum(minor)::bigint AS minor FROM credits WHERE level = 1 GROUP BY referral_id), \
         listed AS (SELECT f.client_id, f.status, f.payments, a.alias, a.shown_name, \
             to_char((f.created_at AT TIME ZONE 'UTC') + make_interval(mins => $3), 'YYYY-MM') AS month \
             FROM facts f JOIN referral_aliases a ON a.client_id = f.client_id AND a.referrer_id = $1 \
             WHERE NOT f.gone AND ($4::text IS NULL OR f.status = $4)) \
         SELECT l.alias, l.shown_name, l.month, l.status, l.payments, COALESCE(s.minor, 0) AS earned, \
             r.gift, r.status AS gift_status \
         FROM listed l LEFT JOIN sums s ON s.referral_id = l.client_id \
         LEFT JOIN referral_rewards r ON r.referral_id = l.client_id AND r.referrer_id = $1 \
             AND NOT r.for_friend AND r.status <> 'canceled' \
         WHERE $5::text IS NULL OR l.month < $5 OR (l.month = $5 AND l.alias > $6) \
         ORDER BY l.month DESC, l.alias LIMIT $7",
        friends = friends_sql(),
    ))
    .bind(referrer.0)
    .bind(currency.code())
    .bind(minutes)
    .bind(query.status.map(FriendStatus::as_str))
    .bind(month)
    .bind(alias)
    .bind(i64::from(limit) + 1)
    .fetch_all(conn.conn())
    .await
    .map_err(StoreError::from)?;
    let more = rows.len() > limit as usize;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows.into_iter().take(limit as usize) {
        items.push(Friend {
            alias: row.alias,
            name: row.shown_name,
            month: row.month,
            status: FriendStatus::parse(&row.status)?,
            payments: count(row.payments),
            earned: Money::new(row.earned, currency),
            gift: row.gift.map(|gift| FriendGift {
                days: gift.0.days(),
                plan: gift.0.plan().map(str::to_string),
                waiting: row.gift_status.as_deref() != Some("issued"),
            }),
        });
    }
    let next = more
        .then(|| items.last().map(|f| format!("{}.{}", f.month, f.alias)))
        .flatten();
    Ok(FriendsPage {
        items,
        next,
        gifts,
        counts,
        rest: rest(&mut conn, referrer, currency).await?,
    })
}

pub async fn set_consent(
    ctx: &ModuleContext,
    client_id: ClientId,
    name: Option<&str>,
) -> Result<Option<Consent>, WebError> {
    let mut tx = ctx.store.begin().await?;
    let Some(name) = name else {
        sqlx::query("UPDATE referral_aliases SET shown_name = NULL WHERE client_id = $1 AND shown_name IS NOT NULL")
            .bind(client_id.0)
            .execute(tx.conn())
            .await
            .map_err(StoreError::from)?;
        let now = consent(&mut tx, client_id).await?;
        tx.commit().await?;
        return Ok(now);
    };
    let name = clean_name(name).ok_or_else(|| {
        WebError::rejected(
            "referral.bad_name",
            lang::pick(
                "Укажите имя: до 40 знаков, хотя бы одна буква или цифра",
                "Enter a name: up to 40 characters with at least one letter or digit",
            ),
        )
    })?;
    if consent(&mut tx, client_id).await?.is_none() {
        return Err(WebError::rejected(
            "referral.name_not_needed",
            lang::pick(
                "Список сейчас закрыт, имя никому не видно",
                "The list is closed now, nobody can see your name",
            ),
        ));
    }
    sqlx::query(
        "UPDATE referral_aliases a SET shown_name = $2 FROM referral_links l \
         WHERE l.client_id = $1 AND a.client_id = $1 AND a.referrer_id = l.referrer_id",
    )
    .bind(client_id.0)
    .bind(name)
    .execute(tx.conn())
    .await
    .map_err(StoreError::from)?;
    let now = consent(&mut tx, client_id).await?;
    tx.commit().await?;
    Ok(now)
}

pub(super) fn admin() -> Router<ModuleContext> {
    Router::new()
        .route("/invited-view", get(general))
        .route("/clients/{client_id}/invited-view", get(personal))
        .route("/clients/{client_id}/invited-view", put(save_personal))
}

pub(super) fn client() -> Router<ModuleContext> {
    Router::new()
        .route("/invited", get(my_glance))
        .route("/invited/people", get(my_friends))
        .route("/invited/name", put(save_name))
}

#[derive(Serialize)]
struct GeneralView {
    general: View,
    personal_count: u32,
    reveals: Vec<routes::Reveal>,
}

async fn general(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<GeneralView>, WebError> {
    admin.require(Permission::Money)?;
    let mut conn = ctx.store.conn().await?;
    let personal: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM referral_codes r JOIN clients c ON c.id = r.client_id \
         WHERE r.invited_view IS NOT NULL AND c.deleted_at IS NULL",
    )
    .fetch_one(conn.conn())
    .await
    .map_err(StoreError::from)?;
    Ok(Json(GeneralView {
        general: general_view(&mut conn).await?,
        personal_count: count(personal),
        reveals: routes::reveals(&ctx, &mut conn).await?,
    }))
}

#[derive(Serialize)]
struct PersonalView {
    personal: Option<View>,
    general: View,
    reveals: Vec<routes::Reveal>,
}

async fn personal_answer(
    ctx: &ModuleContext,
    client_id: ClientId,
) -> Result<Json<PersonalView>, WebError> {
    let mut conn = ctx.store.conn().await?;
    conn.clients().get(client_id).await?;
    Ok(Json(PersonalView {
        personal: personal_view(&mut conn, client_id).await?,
        general: general_view(&mut conn).await?,
        reveals: routes::reveals(ctx, &mut conn).await?,
    }))
}

async fn personal(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(client_id): Path<ClientId>,
) -> Result<Json<PersonalView>, WebError> {
    admin.require(Permission::Money)?;
    personal_answer(&ctx, client_id).await
}

#[derive(Deserialize)]
struct ViewBody {
    view: Option<View>,
}

async fn save_personal(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(client_id): Path<ClientId>,
    Json(body): Json<ViewBody>,
) -> Result<Json<PersonalView>, WebError> {
    admin.require(Permission::Money)?;
    set_view(&ctx, client_id, body.view, admin.0.admin_id).await?;
    personal_answer(&ctx, client_id).await
}

async fn my_glance(
    State(ctx): State<ModuleContext>,
    customer: Customer,
) -> Result<Json<Glance>, WebError> {
    Ok(Json(glance(&ctx, customer.0.client_id).await?))
}

async fn my_friends(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Query(query): Query<FriendsQuery>,
) -> Result<Json<FriendsPage>, WebError> {
    Ok(Json(friends(&ctx, customer.0.client_id, &query).await?))
}

#[derive(Deserialize)]
struct NameBody {
    name: Option<String>,
}

#[derive(Serialize)]
struct NameSaved {
    consent: Option<Consent>,
}

async fn save_name(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Json(body): Json<NameBody>,
) -> Result<Json<NameSaved>, WebError> {
    customer.require_full()?;
    Ok(Json(NameSaved {
        consent: set_consent(&ctx, customer.0.client_id, body.name.as_deref()).await?,
    }))
}
