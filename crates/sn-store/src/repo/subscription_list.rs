use super::client_filter::{SqlArg, SqlArgs};
use super::client_name::{NAME_COLUMNS, NameRow};
use super::client_search::{Needle, needle, needle_condition};
use super::events::EventsRepo;
use super::subscriptions::{SubscriptionsRepo, effective_status};
use crate::error::{StoreError, StoreResult};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::events::{DomainEvent, SubscriptionEndReason};
use sn_domain::ids::{ClientId, SubscriptionId, TariffId};
use sn_domain::subscription::{Subscription, SubscriptionKind};
use std::collections::HashMap;

pub const SUBSCRIPTION_DAYS_MAX: u16 = 365;
const LIVE_LINK: &str = "('active', 'cancelling')";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionState {
    Active,
    Expiring,
    Limited,
    Expired,
    Disabled,
    Missing,
    Unknown,
}

impl SubscriptionState {
    pub const ALL: [SubscriptionState; 7] = [
        SubscriptionState::Active,
        SubscriptionState::Expiring,
        SubscriptionState::Limited,
        SubscriptionState::Expired,
        SubscriptionState::Disabled,
        SubscriptionState::Missing,
        SubscriptionState::Unknown,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            SubscriptionState::Active => "active",
            SubscriptionState::Expiring => "expiring",
            SubscriptionState::Limited => "limited",
            SubscriptionState::Expired => "expired",
            SubscriptionState::Disabled => "disabled",
            SubscriptionState::Missing => "missing",
            SubscriptionState::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        SubscriptionState::ALL
            .into_iter()
            .find(|s| s.as_str() == value)
    }

    fn condition(self) -> String {
        match self {
            SubscriptionState::Active => format!("{} IN ('active', 'expiring')", state_sql()),
            other => format!("{} = '{}'", state_sql(), other.as_str()),
        }
    }
}

fn state_sql() -> String {
    let est = effective_status("s", "$1");
    format!(
        "(CASE WHEN s.remna_missing_at IS NOT NULL THEN 'missing' \
         WHEN c.status = 'blocked' OR {est} = 'disabled' THEN 'disabled' \
         WHEN {est} IS NULL THEN 'unknown' \
         WHEN {est} = 'active' AND s.expire_at <= $2 THEN 'expiring' \
         ELSE {est} END)"
    )
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SubscriptionOrder {
    Newest,
    Oldest,
    #[default]
    EndsFirst,
    EndsLast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Span {
    Any,
    Ahead,
    Past,
    Undated,
}

impl Span {
    fn holds(self, cursor: &SubscriptionCursor) -> bool {
        match self {
            Span::Any => true,
            Span::Ahead => cursor.expire_at.is_some_and(|at| at > cursor.pivot),
            Span::Past => cursor.expire_at.is_some_and(|at| at <= cursor.pivot),
            Span::Undated => cursor.expire_at.is_none(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Part {
    span: Span,
    descending: bool,
}

fn part(span: Span, descending: bool) -> Part {
    Part { span, descending }
}

impl SubscriptionOrder {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "-created" => SubscriptionOrder::Newest,
            "created" => SubscriptionOrder::Oldest,
            "expire" => SubscriptionOrder::EndsFirst,
            "-expire" => SubscriptionOrder::EndsLast,
            _ => return None,
        })
    }

    fn parts(self) -> Vec<Part> {
        match self {
            SubscriptionOrder::Newest => vec![part(Span::Any, true)],
            SubscriptionOrder::Oldest => vec![part(Span::Any, false)],
            SubscriptionOrder::EndsFirst => vec![
                part(Span::Ahead, false),
                part(Span::Past, true),
                part(Span::Undated, false),
            ],
            SubscriptionOrder::EndsLast => vec![
                part(Span::Past, false),
                part(Span::Ahead, true),
                part(Span::Undated, true),
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubscriptionCursor {
    pub pivot: DateTime<Utc>,
    pub expire_at: Option<DateTime<Utc>>,
    pub id: SubscriptionId,
}

fn micros(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_micros(raw.parse().ok()?)
}

impl SubscriptionCursor {
    pub fn parse(raw: &str) -> Option<Self> {
        let mut parts = raw.trim().splitn(3, '_');
        let pivot = micros(parts.next()?)?;
        let expire_at = match parts.next()? {
            "none" => None,
            at => Some(micros(at)?),
        };
        Some(SubscriptionCursor {
            pivot,
            expire_at,
            id: SubscriptionId(parts.next()?.parse().ok()?),
        })
    }
}

impl std::fmt::Display for SubscriptionCursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let pivot = self.pivot.timestamp_micros();
        match self.expire_at {
            Some(at) => write!(f, "{pivot}_{}_{}", at.timestamp_micros(), self.id.0),
            None => write!(f, "{pivot}_none_{}", self.id.0),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubscriptionFilter {
    pub query: Option<String>,
    pub tariff: Vec<TariffId>,
    pub without_tariff: bool,
    pub kind: Vec<SubscriptionKind>,
    pub state: Option<SubscriptionState>,
    pub ends: Option<u16>,
    pub ended: Option<u16>,
    pub autorenew: Option<bool>,
}

fn parts(value: &str) -> impl Iterator<Item = &str> {
    value.split(',').map(str::trim).filter(|p| !p.is_empty())
}

fn days(key: &str, value: &str) -> Result<u16, String> {
    value
        .parse::<u16>()
        .ok()
        .filter(|n| (1..=SUBSCRIPTION_DAYS_MAX).contains(n))
        .ok_or_else(|| format!("{key}: ожидается от 1 до {SUBSCRIPTION_DAYS_MAX} дней"))
}

impl SubscriptionFilter {
    pub fn from_query<'a>(
        pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<Self, String> {
        let mut out = SubscriptionFilter::default();
        for (key, value) in pairs {
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            match key {
                "q" => out.query = Some(value.chars().take(200).collect()),
                "tariff" => {
                    for part in parts(value) {
                        if part == "none" {
                            out.without_tariff = true;
                            continue;
                        }
                        let id = part
                            .parse()
                            .map(TariffId)
                            .map_err(|_| format!("{key}: ожидаются номера через запятую"))?;
                        if !out.tariff.contains(&id) {
                            out.tariff.push(id);
                        }
                    }
                }
                "kind" => {
                    for part in parts(value) {
                        let kind = SubscriptionKind::parse(part)
                            .map_err(|_| format!("{key}: неизвестный вид подписки"))?;
                        if !out.kind.contains(&kind) {
                            out.kind.push(kind);
                        }
                    }
                }
                "status" if value != "all" => {
                    out.state = Some(
                        SubscriptionState::parse(value)
                            .ok_or_else(|| format!("{key}: неизвестный статус"))?,
                    );
                }
                "ends" => out.ends = Some(days(key, value)?),
                "ended" => out.ended = Some(days(key, value)?),
                "autorenew" => {
                    out.autorenew = Some(match value {
                        "yes" => true,
                        "no" => false,
                        _ => return Err(format!("{key}: ожидается yes или no")),
                    });
                }
                _ => {}
            }
        }
        if out.ends.is_some() && out.ended.is_some() {
            return Err("ends и ended вместе не работают".into());
        }
        Ok(out)
    }

    fn conditions(&self, args: &mut SqlArgs, now: DateTime<Utc>) -> StoreResult<Vec<String>> {
        let shift = |by: Duration| {
            now.checked_add_signed(by)
                .ok_or_else(|| StoreError::Invalid("дата вне допустимого диапазона".into()))
        };
        let mut out = vec![
            "s.ended_at IS NULL".to_string(),
            "c.deleted_at IS NULL".to_string(),
        ];
        match self.query.as_deref().and_then(needle) {
            Some(Needle::ShortUuid(link)) => {
                let value = args.push(SqlArg::Text(link));
                out.push(format!("s.short_uuid = {value}"));
            }
            Some(found) => out.push(needle_condition(&found, args)),
            None => {}
        }
        if !self.tariff.is_empty() || self.without_tariff {
            let mut any = Vec::new();
            if !self.tariff.is_empty() {
                let list = args.push(SqlArg::Ints(self.tariff.iter().map(|t| t.0).collect()));
                any.push(format!("s.tariff_id = ANY({list})"));
            }
            if self.without_tariff {
                any.push("s.tariff_id IS NULL".into());
            }
            out.push(format!("({})", any.join(" OR ")));
        }
        if !self.kind.is_empty() {
            let list = args.push(SqlArg::Texts(
                self.kind.iter().map(|k| k.as_str().to_string()).collect(),
            ));
            out.push(format!("s.kind = ANY({list})"));
        }
        if let Some(state) = self.state {
            out.push(state.condition());
        }
        if let Some(n) = self.ends {
            let until = args.push(SqlArg::Time(shift(Duration::days(i64::from(n)))?));
            out.push(format!("s.expire_at > $1 AND s.expire_at <= {until}"));
        }
        if let Some(n) = self.ended {
            let since = args.push(SqlArg::Time(shift(-Duration::days(i64::from(n)))?));
            out.push(format!("s.expire_at <= $1 AND s.expire_at > {since}"));
        }
        if let Some(on) = self.autorenew {
            let live = format!(
                "(s.autorenew_enabled OR EXISTS (SELECT 1 FROM provider_subscriptions l \
                 WHERE l.subscription_id = s.id AND l.status IN {LIVE_LINK}))"
            );
            out.push(if on { live } else { format!("NOT {live}") });
        }
        Ok(out)
    }
}

#[derive(Debug, Clone)]
pub struct SubscriptionListItem {
    pub subscription: Subscription,
    pub state: SubscriptionState,
    pub client_id: ClientId,
    pub name: Option<String>,
    pub telegram_id: Option<String>,
    pub telegram_username: Option<String>,
    pub email: Option<String>,
    pub tariff_name: Option<String>,
    pub renewal_provider: Option<String>,
    pub renewal_cancelling: bool,
}

#[derive(Debug, Clone)]
pub struct SubscriptionListPage {
    pub items: Vec<SubscriptionListItem>,
    pub next: Option<SubscriptionCursor>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubscriptionDeleteSummary {
    pub found: Vec<SubscriptionId>,
    pub active: i64,
    pub paid: i64,
    pub paid_active: i64,
    pub autorenew: i64,
    pub clients: i64,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    state: String,
    #[sqlx(flatten)]
    person: NameRow,
    tariff_name: Option<String>,
    renewal_provider: Option<String>,
    renewal_status: Option<String>,
}

#[derive(sqlx::FromRow)]
struct SummaryRow {
    found: Vec<i64>,
    active: i64,
    paid: i64,
    paid_active: i64,
    autorenew: i64,
    clients: i64,
}

impl SubscriptionsRepo<'_> {
    async fn list_ids(
        &mut self,
        filter: &SubscriptionFilter,
        part: Part,
        after: Option<SubscriptionCursor>,
        pivot: DateTime<Utc>,
        limit: i64,
        now: DateTime<Utc>,
    ) -> StoreResult<Vec<i64>> {
        let mut args = SqlArgs::with_clock(now)?;
        let mut conditions = vec!["$2::timestamptz IS NOT NULL".to_string()];
        conditions.extend(filter.conditions(&mut args, now)?);
        let (cmp, dir) = if part.descending {
            ("<", "DESC")
        } else {
            (">", "ASC")
        };
        let dated = match part.span {
            Span::Any => false,
            Span::Undated => {
                conditions.push("s.expire_at IS NULL".into());
                false
            }
            Span::Ahead | Span::Past => {
                let pivot = args.push(SqlArg::Time(pivot));
                let side = if part.span == Span::Ahead { ">" } else { "<=" };
                conditions.push(format!("s.expire_at {side} {pivot}"));
                true
            }
        };
        if let Some(after) = after {
            let id = args.push(SqlArg::Int(after.id.0));
            conditions.push(match after.expire_at.filter(|_| dated) {
                Some(at) => {
                    let at = args.push(SqlArg::Time(at));
                    format!("(s.expire_at, s.id) {cmp} ({at}, {id})")
                }
                None => format!("s.id {cmp} {id}"),
            });
        }
        let limit = args.push(SqlArg::Int(limit));
        let sorting = if dated {
            format!("s.expire_at {dir}, s.id {dir}")
        } else {
            format!("s.id {dir}")
        };
        let sql = format!(
            "SELECT s.id FROM subscriptions s JOIN clients c ON c.id = s.client_id \
             WHERE {} ORDER BY {sorting} LIMIT {limit}",
            conditions.join(" AND ")
        );
        Ok(args
            .bind_scalar(sqlx::query_scalar(&sql).persistent(false))
            .fetch_all(&mut *self.conn)
            .await?)
    }

    pub async fn list_page(
        &mut self,
        filter: &SubscriptionFilter,
        order: SubscriptionOrder,
        after: Option<SubscriptionCursor>,
        limit: u32,
        now: DateTime<Utc>,
    ) -> StoreResult<SubscriptionListPage> {
        let want = i64::from(limit) + 1;
        let pivot = after.map_or(now, |a| a.pivot);
        let parts = order.parts();
        let first = after
            .and_then(|a| parts.iter().position(|part| part.span.holds(&a)))
            .unwrap_or(0);
        let mut ids: Vec<i64> = Vec::new();
        for (n, part) in parts.iter().enumerate().skip(first) {
            let left = want - i64::try_from(ids.len()).unwrap_or(want);
            if left <= 0 {
                break;
            }
            let after = after.filter(|_| n == first);
            ids.extend(
                self.list_ids(filter, *part, after, pivot, left, now)
                    .await?,
            );
        }
        let more = ids.len() > limit as usize;
        ids.truncate(limit as usize);
        let items = self.list_rows(&ids, now).await?;
        let next = items
            .last()
            .filter(|_| more)
            .map(|item| SubscriptionCursor {
                pivot,
                expire_at: item.subscription.mirror.expire_at,
                id: item.subscription.id,
            });
        Ok(SubscriptionListPage { items, next })
    }

    async fn list_rows(
        &mut self,
        ids: &[i64],
        now: DateTime<Utc>,
    ) -> StoreResult<Vec<SubscriptionListItem>> {
        let mut args = SqlArgs::with_clock(now)?;
        let list = args.push(SqlArg::Ints(ids.to_vec()));
        let sql = format!(
            "SELECT s.id, {state} AS state, {NAME_COLUMNS}, \
                 t.name AS tariff_name, l.provider AS renewal_provider, l.status AS renewal_status \
             FROM subscriptions s JOIN clients c ON c.id = s.client_id \
             LEFT JOIN tariffs t ON t.id = s.tariff_id \
             LEFT JOIN provider_subscriptions l ON l.subscription_id = s.id AND l.status IN {LIVE_LINK} \
             {joins} WHERE s.id = ANY({list})",
            joins = crate::client_name_joins!("c.id"),
            state = state_sql(),
        );
        let mut rows: HashMap<i64, Row> = args
            .bind_as(sqlx::query_as::<_, Row>(&sql).persistent(false))
            .fetch_all(&mut *self.conn)
            .await?
            .into_iter()
            .map(|row| (row.id, row))
            .collect();
        let wanted: Vec<SubscriptionId> = ids.iter().copied().map(SubscriptionId).collect();
        let mut full: HashMap<i64, Subscription> = self
            .by_ids(&wanted)
            .await?
            .into_iter()
            .map(|s| (s.id.0, s))
            .collect();
        Ok(ids
            .iter()
            .filter_map(|id| Some((rows.remove(id)?, full.remove(id)?)))
            .map(|(row, subscription)| SubscriptionListItem {
                client_id: subscription.client_id,
                subscription,
                state: SubscriptionState::parse(&row.state).unwrap_or(SubscriptionState::Unknown),
                name: row.person.name(),
                telegram_id: row.person.telegram_id,
                telegram_username: row.person.telegram_username,
                email: row.person.email,
                tariff_name: row.tariff_name,
                renewal_cancelling: row.renewal_status.as_deref() == Some("cancelling"),
                renewal_provider: row.renewal_provider,
            })
            .collect())
    }

    pub async fn delete_summary(
        &mut self,
        ids: &[SubscriptionId],
        now: DateTime<Utc>,
    ) -> StoreResult<SubscriptionDeleteSummary> {
        let mut args = SqlArgs::with_clock(now)?;
        let list = args.push(SqlArg::Ints(ids.iter().map(|id| id.0).collect()));
        let sql = format!(
            "WITH picked AS (SELECT s.id, s.client_id, s.kind = 'paid' AS paid, \
                 {state} IN ('active', 'expiring', 'limited') AS active, \
                 (s.autorenew_enabled OR l.id IS NOT NULL) AS autorenew \
                 FROM subscriptions s JOIN clients c ON c.id = s.client_id \
                 LEFT JOIN provider_subscriptions l ON l.subscription_id = s.id AND l.status IN {LIVE_LINK} \
                 WHERE s.id = ANY({list}) AND s.ended_at IS NULL AND c.deleted_at IS NULL) \
             SELECT COALESCE(array_agg(id ORDER BY id), '{{}}') AS found, \
                 count(*) FILTER (WHERE active) AS active, \
                 count(*) FILTER (WHERE paid) AS paid, \
                 count(*) FILTER (WHERE paid AND active) AS paid_active, \
                 count(*) FILTER (WHERE autorenew) AS autorenew, \
                 count(DISTINCT client_id) AS clients FROM picked",
            state = state_sql(),
        );
        let row: SummaryRow = args
            .bind_as(sqlx::query_as(&sql).persistent(false))
            .fetch_one(&mut *self.conn)
            .await?;
        Ok(SubscriptionDeleteSummary {
            found: row.found.into_iter().map(SubscriptionId).collect(),
            active: row.active,
            paid: row.paid,
            paid_active: row.paid_active,
            autorenew: row.autorenew,
            clients: row.clients,
        })
    }

    pub async fn end_live(
        &mut self,
        id: SubscriptionId,
        at: DateTime<Utc>,
        reason: SubscriptionEndReason,
    ) -> StoreResult<bool> {
        let client: Option<i64> = sqlx::query_scalar(
            "UPDATE subscriptions SET ended_at = $2, autorenew_enabled = false \
             WHERE id = $1 AND ended_at IS NULL RETURNING client_id",
        )
        .bind(id.0)
        .bind(at)
        .fetch_optional(&mut *self.conn)
        .await?;
        let Some(client_id) = client else {
            return Ok(false);
        };
        self.ended(id, ClientId(client_id), reason).await?;
        Ok(true)
    }

    async fn ended(
        &mut self,
        subscription_id: SubscriptionId,
        client_id: ClientId,
        reason: SubscriptionEndReason,
    ) -> StoreResult<()> {
        EventsRepo::new(&mut *self.conn)
            .push_wanted(&DomainEvent::SubscriptionEnded {
                subscription_id,
                client_id,
                reason,
            })
            .await?;
        Ok(())
    }

    pub async fn end_by_client(
        &mut self,
        id: SubscriptionId,
        at: DateTime<Utc>,
    ) -> StoreResult<bool> {
        let client: Option<i64> = sqlx::query_scalar(
            "UPDATE subscriptions SET ended_at = $2, deleted_by_client_at = $2, archived_at = NULL, \
             autorenew_enabled = false, short_uuid = NULL WHERE id = $1 AND ended_at IS NULL \
             RETURNING client_id",
        )
        .bind(id.0)
        .bind(at)
        .fetch_optional(&mut *self.conn)
        .await?;
        let Some(client_id) = client else {
            return Ok(false);
        };
        sqlx::query(
            "DELETE FROM client_sessions WHERE id IN \
             (SELECT session_id FROM app_key_sessions WHERE subscription_id = $1)",
        )
        .bind(id.0)
        .execute(&mut *self.conn)
        .await?;
        for table in ["device_links", "app_links", "remna_snapshots"] {
            sqlx::query(&format!("DELETE FROM {table} WHERE subscription_id = $1"))
                .bind(id.0)
                .execute(&mut *self.conn)
                .await?;
        }
        self.ended(id, ClientId(client_id), SubscriptionEndReason::Deleted)
            .await?;
        Ok(true)
    }

    pub async fn set_client_name(
        &mut self,
        id: SubscriptionId,
        name: Option<&str>,
    ) -> StoreResult<()> {
        sqlx::query("UPDATE subscriptions SET client_name = $2 WHERE id = $1")
            .bind(id.0)
            .bind(name)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }

    pub async fn set_archived(
        &mut self,
        id: SubscriptionId,
        at: Option<DateTime<Utc>>,
    ) -> StoreResult<()> {
        sqlx::query("UPDATE subscriptions SET archived_at = $2 WHERE id = $1")
            .bind(id.0)
            .bind(at)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &[(&str, &str)]) -> Result<SubscriptionFilter, String> {
        SubscriptionFilter::from_query(raw.iter().copied())
    }

    #[test]
    fn отбор_из_адреса_и_отказы() {
        let full = parse(&[
            ("q", " анна "),
            ("tariff", "3,none,5,3"),
            ("kind", "paid,trial,paid"),
            ("status", "expiring"),
            ("ends", "7"),
            ("autorenew", "no"),
            ("limit", "50"),
        ])
        .unwrap();
        assert_eq!(full.query.as_deref(), Some("анна"));
        assert_eq!(full.tariff, vec![TariffId(3), TariffId(5)]);
        assert!(full.without_tariff);
        assert_eq!(
            full.kind,
            vec![SubscriptionKind::Paid, SubscriptionKind::Trial]
        );
        assert_eq!(full.state, Some(SubscriptionState::Expiring));
        assert_eq!((full.ends, full.ended), (Some(7), None));
        assert_eq!(full.autorenew, Some(false));
        assert_eq!(
            parse(&[("status", "all"), ("q", "  ")]).unwrap(),
            SubscriptionFilter::default()
        );
        for bad in [
            ("tariff", "x"),
            ("kind", "free"),
            ("status", "dead"),
            ("ends", "0"),
            ("ended", "366"),
            ("autorenew", "maybe"),
        ] {
            assert!(parse(&[bad]).is_err(), "{bad:?}");
        }
        assert!(parse(&[("ends", "3"), ("ended", "3")]).is_err());
    }

    #[test]
    fn курсор_туда_и_обратно() {
        let at = DateTime::from_timestamp_micros(1_766_000_000_123_456).unwrap();
        for cursor in [
            SubscriptionCursor {
                pivot: at,
                expire_at: Some(at),
                id: SubscriptionId(9),
            },
            SubscriptionCursor {
                pivot: at,
                expire_at: None,
                id: SubscriptionId(4),
            },
        ] {
            assert_eq!(SubscriptionCursor::parse(&cursor.to_string()), Some(cursor));
        }
        for bad in [
            "", "9", "1_9", "x_1_9", "1_x_9", "1_none_", "1_1_x", "none_1_9",
        ] {
            assert_eq!(SubscriptionCursor::parse(bad), None, "{bad}");
        }
    }
}
