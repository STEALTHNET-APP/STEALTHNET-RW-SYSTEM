use super::auto_promo::{self, Coupon, Discount, Words};
use super::store::{audience_from, bound, filter_from};
use super::{
    Audience, BotSection, Broadcast, BroadcastError, ButtonSpec, Channel, Lane, Status, audit,
    auto_tariff, invalid, notices, rejected, store,
};
use crate::catalog::leaving::surveys::store as surveys;
use crate::catalog::web::{Admin, Customer, WebError};
use crate::catalog::{db_now, installation_currency};
use crate::context::ModuleContext;
use axum::extract::{Path, Query, State as Ctx};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Duration as Span, FixedOffset, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::client::Locale;
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::money::{Currency, Money};
use sn_domain::settings::keys;
use sn_store::{Db, SqlArg, SqlArgs, StoreError, StoreResult};
use uuid::Uuid;

pub const SETTING: &str = "broadcast.site";
pub const FEED_DAYS: i64 = 90;
pub const PAST_DAYS: i64 = 30;
pub const UNTIL_DAYS_MAX: i64 = 365;
pub const CARD_DAYS_MAX: u16 = 90;
const CARD_DAYS: u16 = 3;
const PAGE: usize = 20;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub since: Option<DateTime<Utc>>,
}

impl Setting {
    fn live(self) -> Option<DateTime<Utc>> {
        self.since.filter(|_| self.enabled)
    }
}

pub async fn setting(db: &mut impl Db) -> StoreResult<Setting> {
    Ok(db
        .settings()
        .get(SETTING)
        .await?
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default())
}

pub async fn on(db: &mut impl Db) -> StoreResult<bool> {
    Ok(setting(db).await?.live().is_some())
}

pub async fn switch(
    ctx: &ModuleContext,
    enabled: bool,
    admin: Option<AdminId>,
) -> Result<Setting, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let current = setting(&mut tx).await?;
    if current.live().is_some() == enabled {
        return Ok(current);
    }
    let next = Setting {
        enabled,
        since: if enabled {
            Some(db_now(&mut tx).await?)
        } else {
            current.since
        },
    };
    tx.settings().set_as(SETTING, &next, admin).await?;
    tx.audit()
        .record(&audit(
            if enabled {
                "broadcast.site_on"
            } else {
                "broadcast.site_off"
            },
            admin,
            None,
            serde_json::json!({}),
        ))
        .await?;
    tx.commit().await?;
    Ok(next)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Show {
    #[serde(default)]
    pub shown: bool,
    #[serde(default)]
    pub card: bool,
    #[serde(default)]
    pub until: Option<DateTime<Utc>>,
}

impl Show {
    pub fn clean(draft: Option<Show>, channel: Channel) -> Option<Show> {
        let only = channel == Channel::Site;
        let show = draft.or_else(|| only.then(Show::default))?;
        let shown = show.shown || only;
        Some(Show {
            shown,
            card: show.card && shown,
            until: show.until.filter(|_| shown),
        })
    }

    pub fn again(view: &View, now: DateTime<Utc>) -> Show {
        Show {
            shown: view.shown,
            card: view.card,
            until: view.until.filter(|until| *until > now),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleShow {
    pub shown: bool,
    pub card: bool,
    pub days: u16,
}

impl Default for RuleShow {
    fn default() -> Self {
        RuleShow {
            shown: true,
            card: false,
            days: CARD_DAYS,
        }
    }
}

impl RuleShow {
    pub fn checked(self) -> Result<Self, BroadcastError> {
        if !(1..=CARD_DAYS_MAX).contains(&self.days) {
            return Err(invalid(format!(
                "На сайте: карточка всплывает от 1 до {CARD_DAYS_MAX} дней"
            )));
        }
        Ok(RuleShow {
            card: self.card && self.shown,
            ..self
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct RuleMarks {
    pub seen: i64,
    pub closed: i64,
    pub clicked: i64,
}

pub async fn rule_marks(db: &mut impl Db, rule: i64) -> StoreResult<RuleMarks> {
    Ok(sqlx::query_as(
        "SELECT count(*) AS seen, count(m.closed_at) AS closed, count(m.clicked_at) AS clicked \
         FROM broadcasts b JOIN broadcast_site_marks m ON m.broadcast_id = b.id WHERE b.rule_id = $1",
    )
    .bind(rule)
    .fetch_one(db.conn())
    .await?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct View {
    pub shown: bool,
    pub card: bool,
    pub until: Option<DateTime<Utc>>,
    pub total: i64,
    pub seen: i64,
    pub closed: i64,
    pub clicked: i64,
}

pub async fn view(db: &mut impl Db, id: i64) -> StoreResult<Option<View>> {
    Ok(sqlx::query_as(
        "SELECT b.on_site AS shown, b.site_card AS card, b.site_until AS until, b.site_total::bigint AS total, \
             k.seen, k.closed, k.clicked \
         FROM broadcasts b, LATERAL ( \
             SELECT count(*) AS seen, count(m.closed_at) AS closed, count(m.clicked_at) AS clicked \
             FROM broadcast_site_marks m WHERE m.broadcast_id = b.id) k \
         WHERE b.id = $1 AND b.on_site IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(db.conn())
    .await?)
}

fn check_until(until: Option<DateTime<Utc>>, from: DateTime<Utc>) -> Result<(), BroadcastError> {
    match until {
        Some(until) if until <= from => Err(invalid(
            "Показывать до: выберите время позже, чем начнётся показ",
        )),
        Some(until) if until > from + Span::days(UNTIL_DAYS_MAX) => Err(invalid(format!(
            "Показывать до: не дальше чем на {UNTIL_DAYS_MAX} дней вперёд"
        ))),
        _ => Ok(()),
    }
}

pub async fn check(
    db: &mut impl Db,
    broadcast: &Broadcast,
    from: DateTime<Utc>,
) -> Result<(), BroadcastError> {
    if setting(db).await?.live().is_none() {
        return if broadcast.channel == Channel::Site {
            Err(rejected(
                "broadcast.site_off",
                "Показ рассылок на сайте выключен: включите его на вкладке «На сайте»",
            ))
        } else {
            Ok(())
        };
    }
    check_until(
        broadcast
            .site
            .filter(|site| site.shown)
            .and_then(|site| site.until),
        from,
    )
}

async fn count(db: &mut impl Db, audience: &Audience, now: DateTime<Utc>) -> StoreResult<i64> {
    let (total,): (i64,) = match audience {
        Audience::Filter(conditions) => {
            let currency = installation_currency(db).await?;
            let mut args = SqlArgs::with_clock(now)?;
            let from = filter_from(conditions, None::<Lane>, false, &mut args, now, currency)?;
            let sql = format!("SELECT count(*) {from}");
            args.bind_as(sqlx::query_as(&sql).persistent(false))
                .fetch_one(db.conn())
                .await?
        }
        _ => {
            let from = audience_from(audience, None::<Lane>, false);
            sqlx::query_as(&format!("SELECT count(*) {from}"))
                .bind(now)
                .bind(bound(audience, now))
                .bind(audience.subject())
                .fetch_one(db.conn())
                .await?
        }
    };
    Ok(total)
}

pub async fn reach(
    db: &mut impl Db,
    audience: &Audience,
    now: DateTime<Utc>,
) -> StoreResult<Option<i64>> {
    if setting(db).await?.live().is_none() {
        return Ok(None);
    }
    Ok(Some(count(db, audience, now).await?))
}

async fn address(
    db: &mut impl Db,
    id: i64,
    audience: &Audience,
    now: DateTime<Utc>,
) -> StoreResult<i64> {
    const INTO: &str = "INSERT INTO broadcast_site_clients (client_id, broadcast_id, added_at)";
    let done = match audience {
        Audience::Filter(conditions) => {
            let currency = installation_currency(db).await?;
            let mut args = SqlArgs::with_clock(now)?;
            let id = args.push(SqlArg::Int(id));
            let from = filter_from(conditions, None::<Lane>, false, &mut args, now, currency)?;
            let sql = format!("{INTO} SELECT c.id, {id}::bigint, $1 {from} ON CONFLICT DO NOTHING");
            args.bind(sqlx::query(&sql).persistent(false))
                .execute(db.conn())
                .await?
        }
        _ => {
            let from = audience_from(audience, None::<Lane>, false);
            sqlx::query(&format!(
                "{INTO} SELECT c.id, $4, $1 {from} ON CONFLICT DO NOTHING"
            ))
            .bind(now)
            .bind(bound(audience, now))
            .bind(audience.subject())
            .bind(id)
            .execute(db.conn())
            .await?
        }
    };
    Ok(i64::try_from(done.rows_affected()).unwrap_or(i64::MAX))
}

pub async fn publish(
    db: &mut impl Db,
    id: i64,
    audience: &Audience,
    channel: Channel,
    now: DateTime<Utc>,
) -> StoreResult<i64> {
    let wanted: Option<bool> = sqlx::query_scalar("SELECT on_site FROM broadcasts WHERE id = $1")
        .bind(id)
        .fetch_one(db.conn())
        .await?;
    if wanted != Some(true) {
        return Ok(0);
    }
    if setting(db).await?.live().is_none() {
        if channel != Channel::Site {
            sqlx::query(
                "UPDATE broadcasts SET on_site = NULL, site_card = false, site_until = NULL WHERE id = $1",
            )
            .bind(id)
            .execute(db.conn())
            .await?;
        }
        return Ok(0);
    }
    let everyone = match audience {
        Audience::All => true,
        Audience::Filter(conditions) => conditions.is_empty(),
        _ => false,
    };
    let fits = surveys::fits(db, id, "w.client_id").await?;
    let everyone = everyone && fits.is_none();
    let total = if everyone {
        count(db, audience, now).await?
    } else {
        address(db, id, audience, now).await?
    };
    let total = match fits {
        Some(fits) => {
            let dropped = sqlx::query(&format!(
                "DELETE FROM broadcast_site_clients w WHERE w.broadcast_id = $1 AND NOT {fits}"
            ))
            .bind(id)
            .execute(db.conn())
            .await?
            .rows_affected();
            total - i64::try_from(dropped).unwrap_or(i64::MAX)
        }
        None => total,
    };
    sqlx::query("UPDATE broadcasts SET site_everyone = $2, site_total = $3 WHERE id = $1")
        .bind(id)
        .bind(everyone)
        .bind(i32::try_from(total).unwrap_or(i32::MAX))
        .execute(db.conn())
        .await?;
    Ok(total)
}

pub async fn place(
    db: &mut impl Db,
    id: i64,
    clients: &[i64],
    now: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO broadcast_site_clients (client_id, broadcast_id, added_at) \
         SELECT t.c, $1, $3 FROM unnest($2::bigint[]) AS t(c) ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(clients)
    .bind(now)
    .execute(db.conn())
    .await?;
    sqlx::query("UPDATE broadcasts SET started_at = $2 WHERE id = $1 AND started_at IS NULL")
        .bind(id)
        .bind(now)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn settle(db: &mut impl Db, id: i64, channel: Channel, clients: i64) -> StoreResult<()> {
    if clients > 0 {
        sqlx::query("UPDATE broadcasts SET status = 'done', finished_at = now() WHERE id = $1")
            .bind(id)
            .execute(db.conn())
            .await?;
        return Ok(());
    }
    store::finish_empty(db, id).await?;
    if channel == Channel::Site && setting(db).await?.live().is_none() {
        sqlx::query(
            "UPDATE broadcasts SET notice = 'Показ рассылок на сайте выключен: сообщение никому не показано' \
             WHERE id = $1",
        )
        .bind(id)
        .execute(db.conn())
        .await?;
    }
    Ok(())
}

pub async fn prune(db: &mut impl Db) -> StoreResult<u64> {
    Ok(sqlx::query(&format!(
        "DELETE FROM broadcast_site_clients s USING broadcasts b WHERE b.id = s.broadcast_id \
         AND b.started_at < now() - interval '{FEED_DAYS} days' \
         AND s.added_at < now() - interval '{FEED_DAYS} days' \
         AND (b.site_until IS NULL OR b.site_until <= now())"
    ))
    .execute(db.conn())
    .await?
    .rows_affected())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Change {
    #[serde(default)]
    pub card: bool,
    #[serde(default)]
    pub until: Option<DateTime<Utc>>,
}

async fn shown(db: &mut impl Db, id: i64, now: DateTime<Utc>) -> Result<Broadcast, BroadcastError> {
    let status = store::lock(db, id).await?;
    let current = store::view(db, id).await?;
    let Some(site) = current.site.filter(|site| site.shown) else {
        return Err(rejected(
            "broadcast.state",
            "Эта рассылка на сайте не показывается",
        ));
    };
    if !matches!(status, Status::Sending | Status::Done) {
        return Err(rejected(
            "broadcast.state",
            "Показ на сайте меняется у отправленной рассылки",
        ));
    }
    let old = current
        .started_at
        .is_none_or(|at| at <= now - Span::days(FEED_DAYS));
    if old && site.until.is_none_or(|until| until <= now) {
        return Err(rejected(
            "broadcast.state",
            format!(
                "Прошло больше {FEED_DAYS} дней, на сайте этой рассылки уже нет: повторите её как новую"
            ),
        ));
    }
    Ok(current)
}

pub async fn change(
    ctx: &ModuleContext,
    id: i64,
    change: Change,
    admin: Option<AdminId>,
) -> Result<Broadcast, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let now = db_now(&mut tx).await?;
    shown(&mut tx, id, now).await?;
    check_until(change.until, now)?;
    sqlx::query("UPDATE broadcasts SET site_card = $2, site_until = $3 WHERE id = $1")
        .bind(id)
        .bind(change.card)
        .bind(change.until)
        .execute(tx.conn())
        .await
        .map_err(StoreError::from)?;
    tx.audit()
        .record(&audit(
            "broadcast.site_changed",
            admin,
            Some(id),
            serde_json::json!({ "site_card": change.card, "site_until": change.until }),
        ))
        .await?;
    let view = store::view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

pub async fn hide(
    ctx: &ModuleContext,
    id: i64,
    admin: Option<AdminId>,
) -> Result<Broadcast, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let now = db_now(&mut tx).await?;
    shown(&mut tx, id, now).await?;
    sqlx::query("UPDATE broadcasts SET site_until = $2 WHERE id = $1")
        .bind(id)
        .bind(now)
        .execute(tx.conn())
        .await
        .map_err(StoreError::from)?;
    tx.audit()
        .record(&audit(
            "broadcast.site_hidden",
            admin,
            Some(id),
            serde_json::json!({}),
        ))
        .await?;
    let view = store::view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

fn entries() -> String {
    format!(
        "WITH entries AS ( \
             SELECT b.id, b.started_at AS at, true AS fresh, b.site_card AS card, true AS counted, \
                 false AS shut \
             FROM broadcasts b JOIN clients c ON c.id = $1 AND c.created_at <= b.started_at \
             WHERE b.on_site AND b.site_everyone AND b.status IN ('sending', 'done') \
                 AND (b.site_until > $2 \
                     OR (b.site_until IS NULL AND b.started_at > $2 - interval '{FEED_DAYS} days')) \
             UNION ALL \
             SELECT b.id, s.added_at, true, b.site_card, true, false \
             FROM broadcast_site_clients s JOIN broadcasts b ON b.id = s.broadcast_id \
             WHERE s.client_id = $1 AND b.on_site AND NOT b.site_everyone AND b.status IN ('sending', 'done') \
                 AND (b.site_until > $2 \
                     OR (b.site_until IS NULL AND s.added_at > $2 - interval '{FEED_DAYS} days')) \
             UNION ALL \
             SELECT b.id, got.at, got.at > $3, \
                 COALESCE(a.enabled AND a.site_card AND got.at > $3 \
                     AND got.at > $2 - make_interval(days => a.site_card_days::int) \
                     AND NOT EXISTS (SELECT 1 FROM orders o WHERE o.client_id = $1 AND o.paid_at >= got.at \
                         AND o.kind <> 'topup' AND NOT {elsewhere} \
                         AND (o.kind <> 'module' OR a.trigger IN ('devices_full', 'traffic_low'))) \
                     AND NOT {spent}, false), \
                 a.id IS NOT NULL, false \
             FROM (SELECT g.broadcast_id, min(g.at) AS at FROM ( \
                     SELECT r.broadcast_id, r.done_at AS at FROM broadcast_recipients r \
                     WHERE r.client_id = $1 AND r.state IN ('sent', 'failed', 'blocked') \
                     UNION ALL \
                     SELECT s.broadcast_id, s.added_at FROM broadcast_site_clients s WHERE s.client_id = $1) g \
                 GROUP BY g.broadcast_id) got \
             JOIN broadcasts b ON b.id = got.broadcast_id \
             LEFT JOIN auto_broadcasts a ON a.id = b.rule_id \
             LEFT JOIN auto_broadcast_tariffs t ON t.broadcast_id = b.id AND t.client_id = $1 \
             WHERE b.on_site IS NULL AND COALESCE(a.on_site, true) AND b.status IN ('sending', 'done') \
                 AND got.at > GREATEST($2 - interval '{FEED_DAYS} days', $3 - interval '{PAST_DAYS} days') \
                 AND (b.rule_part = 0 OR strpos(b.text, '{{tariff}}') > 0) \
                 AND NOT EXISTS (SELECT 1 FROM question_batches l WHERE l.broadcast_id = b.id) \
                 AND NOT EXISTS (SELECT 1 FROM auto_broadcast_codes k \
                     WHERE k.broadcast_id = COALESCE(t.code_broadcast_id, b.id) \
                     AND k.client_id = $1 \
                     AND (k.state = 'dropped' OR (k.promo_id IS NULL AND k.discount_id IS NULL))) \
             UNION ALL \
             SELECT -n.id, n.created_at, true, n.card, false, \
                 n.closed_at IS NOT NULL OR n.clicked_at IS NOT NULL \
             FROM client_site_notices n \
             WHERE n.client_id = $1 AND n.created_at > $2 - interval '{FEED_DAYS} days')",
        elsewhere = auto_tariff::elsewhere("o", "t.subscription_id"),
        spent = auto_promo::spent("COALESCE(t.code_broadcast_id, b.id)", "$1", "$2")
    )
}

const MARKS: &str = "LEFT JOIN client_news_reads r ON r.client_id = $1 \
                     LEFT JOIN broadcast_site_marks m ON m.client_id = $1 AND m.broadcast_id = e.id";

const OPEN: &str = "(NOT e.shut AND m.closed_at IS NULL AND m.clicked_at IS NULL \
                    AND e.at > COALESCE(r.read_until, '-infinity'::timestamptz))";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Picture {
    pub url: String,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Clip {
    pub url: String,
    pub poster: Option<String>,
    pub width: i32,
    pub height: i32,
    pub duration: i32,
    pub missing: bool,
    #[serde(skip)]
    pub disk: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Button {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    pub id: i64,
    pub at: DateTime<Utc>,
    pub text: String,
    pub image: Option<Picture>,
    pub video: Option<Clip>,
    pub buttons: Vec<Button>,
    pub unread: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<Notice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Notice {
    pub kind: String,
    pub icon: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct News {
    pub unread: i64,
    pub card: Option<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Feed {
    pub items: Vec<Item>,
    pub next: Option<String>,
    pub now: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    at: DateTime<Utc>,
    text: String,
    buttons: serde_json::Value,
    rule_locale: Option<String>,
    media_kind: Option<String>,
    media_key: Option<Uuid>,
    media_width: Option<i32>,
    media_height: Option<i32>,
    media_duration: Option<i32>,
    media_telegram: Option<bool>,
    media_disk: Option<String>,
    poster_key: Option<Uuid>,
    site_video: bool,
    code: Option<String>,
    valid_until: Option<DateTime<Utc>>,
    percent: Option<i16>,
    amount_minor: Option<i64>,
    currency: Option<String>,
    once: bool,
    tariff: Option<String>,
    unread: bool,
    notice_kind: Option<String>,
    notice_button: Option<String>,
    notice_path: Option<String>,
}

fn cabinet_path(section: &BotSection) -> Option<String> {
    let path = match section {
        BotSection::Survey(_) => return Some(section.web_link()),
        BotSection::Menu
        | BotSection::Subscriptions
        | BotSection::Trial
        | BotSection::Documents => "/cabinet",
        BotSection::Buy | BotSection::Promo => "/cabinet/pay",
        BotSection::Balance => "/cabinet/topup",
        BotSection::Support => "/cabinet/help",
        BotSection::Referral => "/cabinet/friends",
        BotSection::Options => "/cabinet/addons",
        BotSection::Gifts => "/cabinet/gifts",
        BotSection::Contests | BotSection::External(_) | BotSection::Screen(_) => return None,
    };
    Some(path.to_string())
}

struct Links {
    modules: Vec<String>,
    bot: Option<String>,
}

impl Links {
    async fn load(db: &mut impl Db) -> StoreResult<Self> {
        Ok(Links {
            modules: store::enabled_modules(db).await?,
            bot: db
                .settings()
                .get(keys::BOT_USERNAME)
                .await?
                .and_then(|value| {
                    value
                        .as_str()
                        .map(|name| name.trim_matches('@').to_string())
                })
                .filter(|name| !name.trim().is_empty()),
        })
    }

    fn button(&self, spec: ButtonSpec) -> Option<Button> {
        let mut button = Button {
            text: spec.text,
            url: spec.url,
            path: None,
        };
        if button.url.is_some() {
            return Some(button);
        }
        let section = spec.section.as_ref()?;
        if section.bot_only() {
            return None;
        }
        let works = section
            .module()
            .is_none_or(|module| self.modules.iter().any(|name| name == module.as_str()));
        button.path = if works {
            cabinet_path(section)
        } else {
            Some("/cabinet".to_string())
        };
        if button.path.is_none() {
            button.url = Some(format!("https://t.me/{}", self.bot.as_deref()?));
        }
        Some(button)
    }

    fn notice(&self, text: Option<String>, path: Option<String>) -> Option<Button> {
        let (text, path) = (text?, path?);
        let works = notices::path_module(&path)
            .is_none_or(|module| self.modules.iter().any(|name| name == module.as_str()));
        works.then_some(Button {
            text,
            url: None,
            path: Some(path),
        })
    }
}

const PUBLIC: &str = "/api/public/m/broadcast";

impl Row {
    fn media(&self) -> (Option<Picture>, Option<Clip>) {
        let (Some(kind), Some(key), Some(width), Some(height)) = (
            self.media_kind.as_deref(),
            self.media_key,
            self.media_width,
            self.media_height,
        ) else {
            return (None, None);
        };
        let poster = self
            .poster_key
            .map(|poster| format!("{PUBLIC}/posters/{poster}"));
        match kind {
            "photo" => (
                Some(Picture {
                    url: format!("{PUBLIC}/images/{key}"),
                    width,
                    height,
                }),
                None,
            ),
            "video" if self.site_video && self.media_telegram == Some(true) => {
                (poster.map(|url| Picture { url, width, height }), None)
            }
            "video" if self.site_video => (
                None,
                Some(Clip {
                    url: format!("{PUBLIC}/videos/{key}"),
                    poster,
                    width,
                    height,
                    duration: self.media_duration.unwrap_or(0),
                    missing: false,
                    disk: self.media_disk.clone(),
                }),
            ),
            _ => (None, None),
        }
    }

    fn words(&self, offset: FixedOffset, now: DateTime<Utc>) -> StoreResult<Option<Words>> {
        let Some(percent) = self.percent else {
            return Ok(None);
        };
        let amount = match (self.amount_minor, self.currency.as_deref()) {
            (Some(minor), Some(currency)) => Some(Money::new(minor, Currency::parse(currency)?)),
            _ => None,
        };
        let locale = self
            .rule_locale
            .as_deref()
            .and_then(|locale| Locale::parse(locale).ok())
            .unwrap_or_default();
        let coupon = Coupon {
            code: self.code.clone(),
            discount: Discount::of(u16::try_from(percent).unwrap_or_default(), amount),
            until: self.valid_until,
            once: self.once,
        };
        Ok(Some(Words::new(&coupon, locale, offset, now)))
    }

    fn item(self, links: &Links, offset: FixedOffset, now: DateTime<Utc>) -> StoreResult<Item> {
        if let Some(kind) = self.notice_kind {
            let icon = notices::find(&kind).map_or("bell", |found| found.group.icon());
            return Ok(Item {
                id: self.id,
                at: self.at,
                buttons: links
                    .notice(self.notice_button, self.notice_path)
                    .into_iter()
                    .collect(),
                text: self.text,
                image: None,
                video: None,
                unread: self.unread,
                notice: Some(Notice { kind, icon }),
            });
        }
        let (image, video) = self.media();
        let text = match self.words(offset, now)? {
            Some(words) => words.html(&self.text),
            None => self.text,
        };
        let text = match &self.tariff {
            Some(tariff) => auto_tariff::html(&text, tariff),
            None => text,
        };
        let buttons: Vec<ButtonSpec> = serde_json::from_value(self.buttons).unwrap_or_default();
        Ok(Item {
            id: self.id,
            at: self.at,
            text,
            image,
            video,
            buttons: buttons
                .into_iter()
                .filter_map(|button| links.button(button))
                .collect(),
            unread: self.unread,
            notice: None,
        })
    }
}

struct Reader {
    client: ClientId,
    now: DateTime<Utc>,
    since: DateTime<Utc>,
}

impl Reader {
    async fn new(db: &mut impl Db, client: ClientId) -> StoreResult<Option<Self>> {
        let Some(since) = setting(db).await?.live() else {
            return Ok(None);
        };
        Ok(Some(Reader {
            client,
            now: db_now(db).await?,
            since,
        }))
    }

    async fn rows(
        &self,
        db: &mut impl Db,
        tail: &str,
        at: Option<DateTime<Utc>>,
        id: Option<i64>,
    ) -> StoreResult<Vec<Row>> {
        Ok(sqlx::query_as(&format!(
            "{entries} SELECT e.id, e.at, COALESCE(b.text, n.text) AS text, \
                 COALESCE(b.buttons, '[]'::jsonb) AS buttons, b.rule_locale, i.kind AS media_kind, \
                 i.public_key AS media_key, i.width AS media_width, i.height AS media_height, \
                 i.duration AS media_duration, i.in_telegram AS media_telegram, i.disk_name AS media_disk, \
                 COALESCE(v.key, i.poster_key) AS poster_key, COALESCE(b.site_video, false) AS site_video, \
                 p.code, \
                 COALESCE(p.valid_until, d.ends_at) AS valid_until, k.percent, k.amount_minor, k.currency, \
                 COALESCE(k.once, true) AS once, t.title AS tariff, e.fresh AND {OPEN} AS unread, \
                 n.kind AS notice_kind, n.button_text AS notice_button, n.button_path AS notice_path \
             FROM entries e LEFT JOIN broadcasts b ON b.id = e.id \
             LEFT JOIN client_site_notices n ON e.id < 0 AND n.id = -e.id AND n.client_id = $1 \
             LEFT JOIN broadcast_images i ON i.id = b.image_id \
             LEFT JOIN broadcast_posters v ON v.id = b.poster_id AND v.image_id = b.image_id \
             LEFT JOIN auto_broadcast_tariffs t ON t.broadcast_id = e.id AND t.client_id = $1 \
             LEFT JOIN auto_broadcast_codes k ON k.broadcast_id = COALESCE(t.code_broadcast_id, e.id) \
                 AND k.client_id = $1 \
             LEFT JOIN promo_codes p ON p.id = k.promo_id \
             LEFT JOIN client_discounts d ON d.id = k.discount_id {MARKS} {tail}",
            entries = entries()
        ))
        .bind(self.client.0)
        .bind(self.now)
        .bind(self.since)
        .bind(at)
        .bind(id)
        .fetch_all(db.conn())
        .await?)
    }

    async fn news(&self, db: &mut impl Db, offset: FixedOffset) -> StoreResult<News> {
        let (unread, card): (i64, Option<i64>) = sqlx::query_as(&format!(
            "{entries} SELECT count(*) FILTER (WHERE e.fresh AND {OPEN}), \
                 (array_agg(e.id ORDER BY e.at DESC, e.id DESC) FILTER (WHERE e.card AND {OPEN}))[1] \
             FROM entries e {MARKS}",
            entries = entries()
        ))
        .bind(self.client.0)
        .bind(self.now)
        .bind(self.since)
        .fetch_one(db.conn())
        .await?;
        let card = match card {
            Some(id) => {
                let found = self
                    .rows(
                        db,
                        "WHERE $4::timestamptz IS NULL AND e.id = $5",
                        None,
                        Some(id),
                    )
                    .await?;
                match found.into_iter().next() {
                    Some(row) => Some(row.item(&Links::load(db).await?, offset, self.now)?),
                    None => None,
                }
            }
            None => None,
        };
        Ok(News { unread, card })
    }

    async fn unread(&self, db: &mut impl Db) -> StoreResult<i64> {
        Ok(sqlx::query_scalar(&format!(
            "{entries} SELECT count(*) FILTER (WHERE e.fresh AND {OPEN}) FROM entries e {MARKS}",
            entries = entries()
        ))
        .bind(self.client.0)
        .bind(self.now)
        .bind(self.since)
        .fetch_one(db.conn())
        .await?)
    }
}

pub async fn news(ctx: &ModuleContext, client: ClientId) -> StoreResult<Option<News>> {
    let mut conn = ctx.store.conn().await?;
    let Some(reader) = Reader::new(&mut conn, client).await? else {
        return Ok(None);
    };
    let offset = ctx.core.core_settings().remna_offset();
    let mut news = reader.news(&mut conn, offset).await?;
    if let Some(card) = news.card.as_mut() {
        mark_clip(ctx, card);
    }
    Ok(Some(news))
}

fn mark_clip(ctx: &ModuleContext, item: &mut Item) {
    if let Some(clip) = item.video.as_mut()
        && let Some(name) = clip.disk.as_deref()
    {
        clip.missing = super::disk::located(ctx, name).is_none_or(|path| !path.is_file());
    }
}

fn cursor(raw: &str) -> Option<(DateTime<Utc>, i64)> {
    let (at, id) = raw.split_once('.')?;
    Some((
        DateTime::from_timestamp_micros(at.parse().ok()?)?,
        id.parse().ok()?,
    ))
}

pub async fn feed(
    ctx: &ModuleContext,
    client: ClientId,
    after: Option<&str>,
) -> StoreResult<Option<Feed>> {
    let mut conn = ctx.store.conn().await?;
    let Some(reader) = Reader::new(&mut conn, client).await? else {
        return Ok(None);
    };
    let (at, id) = after.and_then(cursor).unzip();
    let mut rows = reader
        .rows(
            &mut conn,
            &format!(
                "WHERE $4::timestamptz IS NULL OR (e.at, e.id) < ($4, $5) \
                 ORDER BY e.at DESC, e.id DESC LIMIT {}",
                PAGE + 1
            ),
            at,
            id,
        )
        .await?;
    let more = rows.len() > PAGE;
    rows.truncate(PAGE);
    let next = rows
        .last()
        .filter(|_| more)
        .map(|row| format!("{}.{}", row.at.timestamp_micros(), row.id));
    let links = Links::load(&mut conn).await?;
    let offset = ctx.core.core_settings().remna_offset();
    let mut items: Vec<Item> = rows
        .into_iter()
        .map(|row| row.item(&links, offset, reader.now))
        .collect::<StoreResult<_>>()?;
    for item in &mut items {
        mark_clip(ctx, item);
    }
    Ok(Some(Feed {
        items,
        next,
        now: reader.now,
    }))
}

pub async fn read(
    ctx: &ModuleContext,
    client: ClientId,
    at: Option<DateTime<Utc>>,
) -> StoreResult<Option<i64>> {
    let mut tx = ctx.store.begin().await?;
    let Some(reader) = Reader::new(&mut tx, client).await? else {
        return Ok(None);
    };
    let until = at.map_or(reader.now, |at| at.min(reader.now));
    sqlx::query(
        "INSERT INTO client_news_reads (client_id, read_until) VALUES ($1, $2) ON CONFLICT (client_id) \
         DO UPDATE SET read_until = GREATEST(client_news_reads.read_until, EXCLUDED.read_until)",
    )
    .bind(client.0)
    .bind(until)
    .execute(tx.conn())
    .await?;
    sqlx::query(&format!(
        "{entries} INSERT INTO broadcast_site_marks (client_id, broadcast_id, seen_at) \
         SELECT $1, e.id, $2 FROM entries e WHERE e.counted AND e.at <= $4 ON CONFLICT DO NOTHING",
        entries = entries()
    ))
    .bind(client.0)
    .bind(reader.now)
    .bind(reader.since)
    .bind(until)
    .execute(tx.conn())
    .await?;
    notices::seen_until(&mut tx, client, reader.now, until).await?;
    let unread = reader.unread(&mut tx).await?;
    tx.commit().await?;
    Ok(Some(unread))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Seen,
    Closed,
    Clicked,
}

impl Mark {
    const fn columns(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Mark::Seen => ("", "", "NOTHING"),
            Mark::Closed => (
                ", closed_at",
                ", $2",
                "UPDATE SET closed_at = COALESCE(broadcast_site_marks.closed_at, EXCLUDED.closed_at)",
            ),
            Mark::Clicked => (
                ", clicked_at",
                ", $2",
                "UPDATE SET clicked_at = COALESCE(broadcast_site_marks.clicked_at, EXCLUDED.clicked_at)",
            ),
        }
    }
}

pub async fn mark(
    ctx: &ModuleContext,
    client: ClientId,
    id: i64,
    mark: Mark,
) -> StoreResult<Option<i64>> {
    let mut conn = ctx.store.conn().await?;
    let Some(reader) = Reader::new(&mut conn, client).await? else {
        return Ok(None);
    };
    if id < 0 {
        notices::mark(&mut conn, client, -id, reader.now, mark).await?;
        return Ok(Some(reader.unread(&mut conn).await?));
    }
    let (column, value, then) = mark.columns();
    sqlx::query(&format!(
        "{entries} INSERT INTO broadcast_site_marks (client_id, broadcast_id, seen_at{column}) \
         SELECT $1, e.id, $2{value} FROM entries e WHERE e.counted AND e.id = $4 \
         ON CONFLICT (client_id, broadcast_id) DO {then}",
        entries = entries()
    ))
    .bind(client.0)
    .bind(reader.now)
    .bind(reader.since)
    .bind(id)
    .execute(conn.conn())
    .await?;
    Ok(Some(reader.unread(&mut conn).await?))
}

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/site", put(admin_switch))
        .route(
            "/broadcasts/{id}/site",
            put(admin_change).delete(admin_hide),
        )
        .with_state(ctx)
}

#[derive(Deserialize)]
struct SwitchBody {
    enabled: bool,
}

async fn admin_switch(
    Ctx(ctx): Ctx<ModuleContext>,
    admin: Admin,
    Json(body): Json<SwitchBody>,
) -> Result<Json<Setting>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(
        switch(&ctx, body.enabled, Some(admin.0.admin_id)).await?,
    ))
}

async fn admin_change(
    Ctx(ctx): Ctx<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<Change>,
) -> Result<Json<Broadcast>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(change(&ctx, id, body, Some(admin.0.admin_id)).await?))
}

async fn admin_hide(
    Ctx(ctx): Ctx<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Broadcast>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(hide(&ctx, id, Some(admin.0.admin_id)).await?))
}

pub fn client(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/news", get(client_feed))
        .route("/news/state", get(client_state))
        .route("/news/read", post(client_read))
        .route("/news/{id}/seen", post(client_seen))
        .route("/news/{id}/close", post(client_close))
        .route("/news/{id}/click", post(client_click))
        .with_state(ctx)
}

fn off() -> WebError {
    WebError::new(
        StatusCode::NOT_FOUND,
        "news.off",
        "Уведомления на сайте выключены",
    )
}

#[derive(Serialize)]
struct Unread {
    unread: i64,
}

fn left(unread: Option<i64>) -> Result<Json<Unread>, WebError> {
    Ok(Json(Unread {
        unread: unread.ok_or_else(off)?,
    }))
}

#[derive(Deserialize)]
struct FeedQuery {
    #[serde(default)]
    after: Option<String>,
}

async fn client_feed(
    Ctx(ctx): Ctx<ModuleContext>,
    customer: Customer,
    Query(query): Query<FeedQuery>,
) -> Result<Json<Feed>, WebError> {
    customer.require_full()?;
    let found = feed(&ctx, customer.0.client_id, query.after.as_deref()).await?;
    Ok(Json(found.ok_or_else(off)?))
}

async fn client_state(
    Ctx(ctx): Ctx<ModuleContext>,
    customer: Customer,
) -> Result<Json<News>, WebError> {
    customer.require_full()?;
    let found = news(&ctx, customer.0.client_id).await?;
    Ok(Json(found.ok_or_else(off)?))
}

#[derive(Deserialize)]
struct ReadBody {
    #[serde(default)]
    at: Option<DateTime<Utc>>,
}

async fn client_read(
    Ctx(ctx): Ctx<ModuleContext>,
    customer: Customer,
    Json(body): Json<ReadBody>,
) -> Result<Json<Unread>, WebError> {
    customer.require_full()?;
    left(read(&ctx, customer.0.client_id, body.at).await?)
}

async fn client_seen(
    Ctx(ctx): Ctx<ModuleContext>,
    customer: Customer,
    Path(id): Path<i64>,
) -> Result<Json<Unread>, WebError> {
    customer.require_full()?;
    left(mark(&ctx, customer.0.client_id, id, Mark::Seen).await?)
}

async fn client_close(
    Ctx(ctx): Ctx<ModuleContext>,
    customer: Customer,
    Path(id): Path<i64>,
) -> Result<Json<Unread>, WebError> {
    customer.require_full()?;
    left(mark(&ctx, customer.0.client_id, id, Mark::Closed).await?)
}

async fn client_click(
    Ctx(ctx): Ctx<ModuleContext>,
    customer: Customer,
    Path(id): Path<i64>,
) -> Result<Json<Unread>, WebError> {
    customer.require_full()?;
    left(mark(&ctx, customer.0.client_id, id, Mark::Clicked).await?)
}
