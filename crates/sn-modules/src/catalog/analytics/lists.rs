use super::clients::{
    DEVICE_SLOTS, DEVICES_FULL, DEVICES_FULL_COND, DEVICES_SET, MAIN_BALANCE_SET,
    REFERRAL_BALANCE_SET,
};
use super::facts::crypto_cond;
use super::labels;
use super::path::{PATH_SET, recorded_since, scope};
use super::query::{Filters, SourceFilter, Sql, bound_after, midnight, rows};
use super::retention::{REPEAT_SET, TARIFF_NONE, repeat_base};
use super::spans::GRACE_DAYS;
use super::{TabQuery, ads, bots, offset, referrals};
use crate::catalog::broadcast::sales::KEPT;
use crate::catalog::web::WebError;
use crate::context::{ModuleContext, PaymentTitle};
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::{AdminPrincipal, Permission};
use sn_store::{Db, PathScope, PathStop};
use std::collections::HashMap;

const PAGE: i64 = 50;

pub const BUYERS_SET: &str = "broadcast_buyers";

#[derive(Debug, Default, Clone, Deserialize)]
pub struct ListQuery {
    pub set: String,
    #[serde(default)]
    pub slice: Option<String>,
    #[serde(default)]
    pub from: Option<NaiveDate>,
    #[serde(default)]
    pub to: Option<NaiveDate>,
    #[serde(default)]
    pub page: Option<i64>,
    #[serde(default)]
    pub tariff: Option<i64>,
    #[serde(default)]
    pub category: Option<i64>,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub client: Option<i64>,
}

impl ListQuery {
    fn filters(&self) -> Filters {
        TabQuery {
            tariff: self.tariff,
            category: self.category,
            channel: self.channel.clone(),
            source: self.source.clone(),
            provider: self.provider.clone(),
            method: self.method.clone(),
            ..TabQuery::default()
        }
        .filters()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListItem {
    pub client_id: i64,
    pub name: String,
    pub what: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<i64>,
    pub stars: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub devices: Option<Devices>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Devices {
    pub count: Option<i32>,
    pub limit: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListPage {
    pub kind: &'static str,
    pub total: i64,
    pub page: i64,
    pub more: bool,
    pub items: Vec<ListItem>,
}

pub(crate) const NAME: &str = "COALESCE(NULLIF(btrim(concat_ws(' ', tg.meta ->> 'first_name', tg.meta ->> 'last_name')), ''), \
     '@' || (tg.meta ->> 'username'), em.value, login.name, 'клиент №' || x.client_id)";
pub(crate) const NAME_JOIN: &str = sn_store::client_name_joins!("x.client_id");

fn bad(text: &str) -> WebError {
    WebError::rejected("analytics.list", text.to_string())
}

fn kind_cond(key: &str) -> Option<String> {
    Some(match key {
        "new" | "renewal" | "change" | "topup" | "trial" => format!("f.kind = '{key}'"),
        "devices" => "f.item = 'options:devices'".into(),
        "traffic" => "f.item = 'options:traffic'".into(),
        "gift" => "f.item = 'gifts:gift'".into(),
        "other" => "f.kind NOT IN ('new', 'renewal', 'change', 'topup', 'trial') \
                    AND f.item NOT IN ('options:devices', 'options:traffic', 'gifts:gift')"
            .into(),
        _ => return None,
    })
}

fn payment_slice(sql: &mut Sql, slice: &str, primary: Option<i64>) -> Result<String, WebError> {
    let (dim, value) = slice
        .split_once(':')
        .ok_or_else(|| bad("Разрез указан неверно"))?;
    Ok(match dim {
        "kind" => kind_cond(value).ok_or_else(|| bad("Такого вида оплаты нет"))?,
        "tariff" if value == "none" => "f.tariff_id IS NULL".into(),
        "tariff" => {
            let id: i64 = value.parse().map_err(|_| bad("Тариф указан неверно"))?;
            format!("f.tariff_id = {}", sql.int(id))
        }
        "period" if value == "none" => "f.period_days IS NULL".into(),
        "period" => {
            let days: i64 = value.parse().map_err(|_| bad("Срок указан неверно"))?;
            format!("f.period_days = {}", sql.int(days))
        }
        bots::DIM => bots::only(sql, "f.client_id", value, primary),
        "provider" => format!("f.provider = {}", sql.text(value)),
        "method" => {
            let (p, m) = value.split_once('/').unwrap_or((value, ""));
            format!(
                "f.provider = {} AND f.method = {}",
                sql.text(p),
                sql.text(m)
            )
        }
        "channel" => {
            let v = if value == "unknown" { "" } else { value };
            format!("f.channel = {}", sql.text(v))
        }
        _ => return Err(bad("Такого разреза нет")),
    })
}

type PayRow = (
    i64,
    String,
    DateTime<Utc>,
    String,
    String,
    Option<i64>,
    Option<i32>,
    String,
    String,
    i64,
    bool,
    i64,
    i64,
);

fn describe(ctx: &ModuleContext, names: &labels::Names, r: &PayRow) -> String {
    let (_, _, _, kind, item, tariff, period, provider, method, _, _, refunded, _) = r;
    let titles = ctx.core.payment_titles();
    let mut parts = vec![labels::kind(kind, item).1.to_string()];
    if tariff.is_some() {
        parts.push(names.tariff(*tariff));
    }
    if period.is_some() {
        parts.push(labels::period(period.map(i64::from)));
    }
    let way = if method.is_empty() {
        labels::provider(&titles, provider)
    } else {
        format!(
            "{} · {}",
            labels::provider(&titles, provider),
            labels::method(&titles, provider, method)
        )
    };
    parts.push(way);
    if *refunded > 0 {
        parts.push(format!(
            "возвращено {}",
            labels::money_short(*refunded as f64, ctx.currency)
        ));
    }
    parts.join(" · ")
}

async fn payments(
    ctx: &ModuleContext,
    q: &ListQuery,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Result<ListPage, WebError> {
    let page = q.page.unwrap_or(0).max(0);
    let mut sql = Sql::default();
    let s = sql.time(start);
    let e = sql.time(end);
    let f = q.filters().facts(&mut sql, "f");
    let base = match q.set.as_str() {
        "revenue" => "NOT f.stars AND f.provider <> 'balance'".to_string(),
        "promo" => "NOT f.stars AND f.promo_minor > 0".to_string(),
        "stars" => "f.stars".to_string(),
        "crypto" => format!(
            "NOT f.stars AND f.provider <> 'balance' AND {}",
            crypto_cond("f")
        ),
        "balance" => "f.provider = 'balance'".to_string(),
        "refunds" => "f.refunded_minor > 0".to_string(),
        _ => return Err(bad("Такого списка нет")),
    };
    let slice = match q.slice.as_deref() {
        Some(sl) => payment_slice(&mut sql, sl, ctx.core.primary_bot_id())?,
        None => "true".into(),
    };
    let amount = if q.set == "revenue" {
        "x.amount_minor - x.refunded_minor"
    } else {
        "x.amount_minor"
    };
    let limit = sql.int(PAGE);
    let skip = sql.int(page * PAGE);
    let text = format!(
        "WITH x AS (SELECT f.* FROM analytics_payments f \
           WHERE f.paid_at >= {s} AND f.paid_at < {e} AND {base} AND {slice} AND {f}) \
         SELECT x.client_id, {NAME}, x.paid_at, x.kind, x.item, x.tariff_id, x.period_days, x.provider, x.method, \
           {amount}, x.stars, x.refunded_minor, count(*) OVER ()::bigint \
         FROM x {NAME_JOIN} ORDER BY x.paid_at DESC LIMIT {limit} OFFSET {skip}"
    );
    let mut conn = ctx.store.conn().await?;
    let names = labels::names(&mut conn).await?;
    let found: Vec<PayRow> = rows(&mut conn, &sql, &text).await?;
    let total = found.first().map_or(0, |r| r.12);
    Ok(ListPage {
        kind: "payments",
        total,
        page,
        more: (page + 1) * PAGE < total,
        items: found
            .iter()
            .map(|r| ListItem {
                client_id: r.0,
                name: r.1.clone(),
                what: describe(ctx, &names, r),
                amount: Some(r.9),
                stars: r.10,
                at: Some(r.2),
                devices: None,
            })
            .collect(),
    })
}

type InvoiceRow = (
    i64,
    String,
    DateTime<Utc>,
    String,
    String,
    String,
    i64,
    String,
    Option<String>,
    i64,
);

async fn invoices(
    ctx: &ModuleContext,
    q: &ListQuery,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Result<ListPage, WebError> {
    let page = q.page.unwrap_or(0).max(0);
    let mut sql = Sql::default();
    let s = sql.time(start);
    let e = sql.time(end);
    let fc = q.filters().client(&mut sql, "a.client_id");
    let state = match q.set.as_str() {
        "invoices" => "true",
        "abandoned" => "(a.status = 'canceled' OR (a.status = 'pending' AND a.expires_at < now()))",
        _ => return Err(bad("Такого списка нет")),
    };
    let slice = match q.slice.as_deref().and_then(|s| s.split_once(':')) {
        Some(("provider", p)) => format!("a.provider = {}", sql.text(p)),
        Some(("method", v)) => {
            let (p, m) = v.split_once('/').unwrap_or((v, ""));
            format!(
                "a.provider = {} AND a.method = {}",
                sql.text(p),
                sql.text(m)
            )
        }
        _ => "true".into(),
    };
    let limit = sql.int(PAGE);
    let skip = sql.int(page * PAGE);
    let found_in = format!(
        "analytics_attempts a WHERE a.created_at >= {s} AND a.created_at < {e} AND {state} AND {slice} AND {fc}"
    );
    let text = format!(
        "WITH x AS (SELECT a.payment_id, a.client_id, a.created_at, a.status, a.provider, a.method FROM {found_in} \
           ORDER BY a.created_at DESC, a.payment_id DESC LIMIT {limit} OFFSET {skip}) \
         SELECT x.client_id, {NAME}, x.created_at, x.status, x.provider, x.method, p.amount_minor, p.currency, \
           p.failure_reason, (SELECT count(*) FROM {found_in})::bigint \
         FROM x JOIN payments p ON p.id = x.payment_id {NAME_JOIN} \
         ORDER BY x.created_at DESC, x.payment_id DESC"
    );
    let mut conn = ctx.store.conn().await?;
    let found: Vec<InvoiceRow> = rows(&mut conn, &sql, &text).await?;
    let titles = ctx.core.payment_titles();
    let total = found.first().map_or(0, |r| r.9);
    Ok(ListPage {
        kind: "payments",
        total,
        page,
        more: (page + 1) * PAGE < total,
        items: found
            .into_iter()
            .map(
                |(client_id, name, at, status, provider, method, amount, currency, reason, _)| {
                    let state = match status.as_str() {
                        "paid" | "partially_refunded" | "refunded" => "оплачен".to_string(),
                        "failed" => format!(
                            "ошибка{}",
                            reason.map(|r| format!(": {r}")).unwrap_or_default()
                        ),
                        "canceled" => "брошен".into(),
                        _ => "ждёт оплаты".into(),
                    };
                    let way = if method.is_empty() {
                        labels::provider(&titles, &provider)
                    } else {
                        format!(
                            "{} · {}",
                            labels::provider(&titles, &provider),
                            labels::method(&titles, &provider, &method)
                        )
                    };
                    ListItem {
                        client_id,
                        name,
                        what: format!("{way} · {state}"),
                        amount: Some(amount),
                        stars: currency == "XTR",
                        at: Some(at),
                        devices: None,
                    }
                },
            )
            .collect(),
    })
}

fn path_set(
    sql: &mut Sql,
    q: &ListQuery,
    scope: &PathScope,
    now: DateTime<Utc>,
) -> Result<String, WebError> {
    let slice = q.slice.as_deref().unwrap_or_default();
    let key = slice.strip_suffix(super::path::AGAIN).unwrap_or(slice);
    let stop = PathStop::parse(key).ok_or_else(|| bad("Такого шага нет"))?;
    if let Some(step) = stop.purchase_step() {
        let inner = scope.stopped_purchases(sql, now)?;
        let what = match step {
            1 => "Открыли тарифы",
            2 => "Выбрали тариф и срок",
            3 => "Дошли до оплаты",
            _ => "Создали счёт",
        };
        return Ok(format!(
            "SELECT w.client_id, w.at, '{what}' AS what, NULL::bigint AS amount FROM ({inner}) w WHERE w.step = {step}"
        ));
    }
    let (at, what) = match stop {
        PathStop::Came => ("w.created_at", "Регистрация"),
        PathStop::Tried => ("w.trial_at", "Пробный период"),
        PathStop::Connected | PathStop::Free => ("w.connected_at", "Первое подключение"),
        PathStop::Nosub => ("w.first_paid_at", "Первая оплата"),
        PathStop::Early => ("w.e1", "Первый срок закончится"),
        PathStop::Lapsed => ("w.e1", "Первый срок закончился"),
        PathStop::EarlyTwice => ("w.e2", "Второй срок закончится"),
        _ => ("w.e2", "Второй срок закончился"),
    };
    Ok(format!(
        "SELECT w.client_id, {at} AS at, '{what}' AS what, NULL::bigint AS amount FROM ({}) w WHERE w.stop = '{}'",
        scope.journey(sql, now)?,
        stop.as_str()
    ))
}

fn repeat_set(
    sql: &mut Sql,
    q: &ListQuery,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Result<String, WebError> {
    let base = repeat_base(sql, &q.filters(), start, end);
    let wrong = || bad("Такого разреза нет");
    let (dim, value) = q
        .slice
        .as_deref()
        .and_then(|s| s.split_once(':'))
        .ok_or_else(wrong)?;
    Ok(match dim {
        "number" => {
            let (cond, from) = match value {
                "2" => ("b.last = 2", "t.number = 2"),
                "3" => ("b.last = 3", "t.number = 3"),
                "4" => ("b.last >= 4", "t.number = b.last"),
                _ => return Err(wrong()),
            };
            format!(
                "SELECT b.client_id, t.paid_at AS at, 'Заплатили раз: ' || b.last AS what, NULL::bigint AS amount \
                 FROM ({base}) b JOIN analytics_terms t ON t.client_id = b.client_id AND {from} WHERE {cond}"
            )
        }
        "tariff" => {
            let cond = if value == TARIFF_NONE {
                "b.tariff_id IS NULL".to_string()
            } else {
                let id: i64 = value.parse().map_err(|_| wrong())?;
                format!("b.tariff_id = {}", sql.int(id))
            };
            format!(
                "SELECT b.client_id, b.paid_at AS at, 'Заплатили раз: ' || b.last AS what, NULL::bigint AS amount \
                 FROM ({base}) b WHERE {cond}"
            )
        }
        _ => return Err(wrong()),
    })
}

fn client_set(
    sql: &mut Sql,
    q: &ListQuery,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    now: DateTime<Utc>,
    primary: Option<i64>,
) -> Result<String, WebError> {
    let filters = q.filters();
    let fc = |sql: &mut Sql, col: &str| filters.client(sql, col);
    let s = sql.time(start);
    let e = sql.time(end);
    let n = sql.time(now);
    let slice = q.slice.clone().unwrap_or_default();
    let (dim, value) = slice.split_once(':').unwrap_or(("", ""));
    let bot = |sql: &mut Sql, col: &str| match dim {
        bots::DIM => bots::only(sql, col, value, primary),
        _ => "true".to_string(),
    };
    Ok(match q.set.as_str() {
        ads::SUSPICIOUS_SET => {
            let only = Filters {
                source: SourceFilter::parse(&slice),
                ..Filters::default()
            };
            let cond = format!(
                "{} AND {}",
                filters.source_cond(sql, "ac"),
                only.source_cond(sql, "ac")
            );
            format!(
                "SELECT ac.client_id, ac.created_at AS at, \
                   'Отметил «Антибот» · ' || ac.source_key || \
                     CASE WHEN ac.utm_campaign <> '' THEN ' / ' || ac.utm_campaign ELSE '' END AS what, \
                   NULL::bigint AS amount \
                 FROM analytics_clients ac JOIN antibot_marks m ON m.client_id = ac.client_id AND m.cleared_at IS NULL \
                 WHERE ac.source_type = 'utm' AND ac.created_at >= {s} AND ac.created_at < {e} AND NOT ac.deleted AND {cond}"
            )
        }
        referrals::INVITED_SET => {
            let cond = filters.source_cond(sql, "ac");
            let who = sql.int(q.client.ok_or_else(|| bad("Не указано, кто пригласил"))?);
            format!(
                "SELECT ac.client_id, ac.created_at AS at, \
                   CASE WHEN ac.first_paid_at IS NOT NULL THEN 'По приглашению · есть оплата' \
                     WHEN ac.connected_at IS NOT NULL THEN 'По приглашению · подключение без оплаты' \
                     ELSE 'По приглашению · без подключения' END AS what, \
                   (SELECT sum(p.amount_minor - p.refunded_minor) FROM analytics_payments p \
                      WHERE p.client_id = ac.client_id AND NOT p.stars AND p.provider <> 'balance')::bigint AS amount \
                 FROM analytics_clients ac JOIN referral_links l ON l.client_id = ac.client_id AND l.referrer_id = {who} \
                 WHERE ac.created_at >= {s} AND ac.created_at < {e} AND NOT ac.deleted AND {cond}"
            )
        }
        REPEAT_SET => repeat_set(sql, q, start, end)?,
        "registered" | "source" => {
            let mut cond = filters.source_cond(sql, "ac");
            cond.push_str(&format!(" AND {}", bot(sql, "ac.client_id")));
            match (q.set.as_str(), dim) {
                ("registered", "channel") => {
                    cond.push_str(&format!(" AND ac.reg_channel = {}", sql.text(value)))
                }
                ("registered", "login") => {
                    cond.push_str(&format!(" AND ac.login_kind = {}", sql.text(value)))
                }
                ("registered", "source") => {
                    cond.push_str(&format!(" AND ac.source_type = {}", sql.text(value)))
                }
                ("source", _) => {
                    let only = Filters {
                        source: SourceFilter::parse(&slice),
                        ..Filters::default()
                    };
                    cond.push_str(&format!(" AND {}", only.source_cond(sql, "ac")));
                }
                _ => {}
            }
            format!(
                "SELECT ac.client_id, ac.created_at AS at, \
                   'Регистрация · ' || CASE ac.reg_channel WHEN 'bot' THEN 'бот' WHEN 'miniapp' THEN 'мини-приложение' \
                     WHEN 'web' THEN 'сайт' ELSE ac.reg_channel END \
                   || CASE WHEN ac.source_type = 'utm' THEN ' · ' || ac.source_key || \
                     CASE WHEN ac.utm_campaign <> '' THEN ' / ' || ac.utm_campaign ELSE '' END ELSE '' END AS what, \
                   NULL::bigint AS amount \
                 FROM analytics_clients ac WHERE ac.created_at >= {s} AND ac.created_at < {e} AND NOT ac.deleted AND {cond}"
            )
        }
        "first_paid" => {
            let f = format!(
                "{} AND {}",
                filters.source_cond(sql, "ac"),
                bot(sql, "ac.client_id")
            );
            format!(
                "SELECT ac.client_id, ac.first_paid_at AS at, 'Первая оплата' AS what, NULL::bigint AS amount \
                 FROM analytics_clients ac WHERE ac.first_paid_at >= {s} AND ac.first_paid_at < {e} AND {f}"
            )
        }
        "trials" => {
            let f = format!("{} AND {}", fc(sql, "o.client_id"), bot(sql, "o.client_id"));
            format!(
                "SELECT o.client_id, o.paid_at AS at, \
                   CASE WHEN b.first IS NULL THEN 'Пробный период, без покупки' \
                     ELSE 'Пробный период, купил через ' || greatest(0, extract(day FROM b.first - o.paid_at)::int) || ' дн.' END AS what, \
                   NULL::bigint AS amount \
                 FROM orders o LEFT JOIN LATERAL (SELECT min(sp.paid_at) AS first FROM analytics_spans sp \
                   WHERE sp.client_id = o.client_id AND sp.paid_at >= o.paid_at) b ON true \
                 WHERE o.kind = 'trial' AND o.status IN ('paid', 'fulfilled', 'review') \
                   AND o.paid_at >= {s} AND o.paid_at < {e} AND {f}"
            )
        }
        "active" | "autorenew_on" | "autorenew_off" | "expiring7" | "expiring30" => {
            let f = fc(sql, "sb.client_id");
            let t = filters.tariff_cond(sql, "sb.tariff_id");
            let mut cond = format!(
                "sb.ended_at IS NULL AND COALESCE(sb.status, 'active') IN ('active', 'limited') \
                 AND (sb.expire_at IS NULL OR sb.expire_at > {n}) AND {f} AND {t}"
            );
            match q.set.as_str() {
                "autorenew_on" => cond.push_str(" AND sb.kind = 'paid' AND sb.autorenew_enabled"),
                "autorenew_off" => {
                    cond.push_str(" AND sb.kind = 'paid' AND NOT sb.autorenew_enabled")
                }
                "expiring7" | "expiring30" => {
                    let days = if q.set == "expiring7" { 7 } else { 30 };
                    let till = sql.time(now + Duration::days(days));
                    cond.push_str(&format!(" AND sb.kind = 'paid' AND sb.expire_at <= {till}"));
                    match value {
                        "on" => cond.push_str(" AND sb.autorenew_enabled"),
                        "off" => cond.push_str(" AND NOT sb.autorenew_enabled"),
                        _ => {}
                    }
                }
                _ => match dim {
                    bots::DIM => cond.push_str(&format!(" AND {}", bot(sql, "sb.client_id"))),
                    "kind" => cond.push_str(&format!(" AND sb.kind = {}", sql.text(value))),
                    "tariff" if value == "none" => cond.push_str(" AND sb.tariff_id IS NULL"),
                    "tariff" => {
                        let id: i64 = value.parse().map_err(|_| bad("Тариф указан неверно"))?;
                        cond.push_str(&format!(" AND sb.tariff_id = {}", sql.int(id)));
                    }
                    _ => {}
                },
            }
            format!(
                "SELECT sb.client_id, sb.expire_at AS at, \
                   'Подписка до ' || COALESCE(to_char(sb.expire_at, 'DD.MM.YYYY'), 'без срока') \
                   || CASE WHEN sb.autorenew_enabled THEN ', автопродление' ELSE '' END AS what, NULL::bigint AS amount \
                 FROM subscriptions sb WHERE {cond}"
            )
        }
        MAIN_BALANCE_SET | REFERRAL_BALANCE_SET => {
            let f = fc(sql, "b.client_id");
            let wallet = if q.set == MAIN_BALANCE_SET {
                "main"
            } else {
                "referral"
            };
            format!(
                "SELECT b.client_id, b.updated_at AS at, 'Баланс' AS what, b.amount_minor AS amount \
                 FROM client_balances b JOIN clients bc ON bc.id = b.client_id AND bc.deleted_at IS NULL \
                 WHERE b.wallet = '{wallet}' AND b.amount_minor > 0 \
                   AND b.currency = (SELECT a.currency FROM analytics_state a WHERE a.id) AND {f}"
            )
        }
        "blocked" => {
            let f = fc(sql, "cl.id");
            format!(
                "SELECT cl.id AS client_id, cl.blocked_at AS at, COALESCE('Заблокирован: ' || cl.block_reason, 'Заблокирован') AS what, \
                   NULL::bigint AS amount FROM clients cl WHERE cl.status = 'blocked' AND cl.deleted_at IS NULL AND {f}"
            )
        }
        "renewed" | "renewed_on_time" | "renewed_late" => {
            let f = filters.spans(sql, "sp");
            let cond = match q.set.as_str() {
                "renewed_on_time" => "sp.gap_seconds <= 0",
                "renewed_late" => "sp.gap_seconds > 0",
                _ => "sp.gap_seconds IS NOT NULL",
            };
            format!(
                "SELECT sp.client_id, sp.paid_at AS at, \
                   CASE WHEN sp.gap_seconds > 0 THEN 'Продление с опозданием на ' || ceil(sp.gap_seconds / 86400.0)::int || ' дн.' \
                     ELSE 'Продление вовремя' END AS what, NULL::bigint AS amount \
                 FROM analytics_spans sp WHERE sp.kind = 'renewal' AND sp.continues AND {cond} \
                   AND sp.paid_at >= {s} AND sp.paid_at < {e} AND {f}"
            )
        }
        "returned" => {
            let f = fc(sql, "i.client_id");
            format!(
                "SELECT i.client_id, i.starts_at AS at, 'Вернулся после перерыва' AS what, NULL::bigint AS amount \
                 FROM analytics_islands i WHERE i.seq > 1 AND i.starts_at >= {s} AND i.starts_at < {e} AND {f}"
            )
        }
        "churned" => {
            let f = fc(sql, "i.client_id");
            let g = sql.time(now - Duration::days(GRACE_DAYS));
            format!(
                "SELECT i.client_id, i.ends_at AS at, 'Подписка закончилась и не продлена' AS what, NULL::bigint AS amount \
                 FROM analytics_islands i WHERE i.ends_at >= {s} AND i.ends_at < {e} AND i.ends_at < {g} AND {f}"
            )
        }
        "mrr_new" | "mrr_up" | "mrr_down" | "mrr_churn" | "mrr_back" => {
            let fa = filters.spans(sql, "s");
            let t1 = sql.time(end.min(now));
            let (class, label) = match q.set.as_str() {
                "mrr_new" => ("j.m0 = 0 AND j.m1 > 0 AND NOT j.earlier", "Новый платящий"),
                "mrr_up" => ("j.m0 > 0 AND j.m1 > j.m0", "Стал платить больше"),
                "mrr_down" => ("j.m1 > 0 AND j.m1 < j.m0", "Стал платить меньше"),
                "mrr_churn" => ("j.m0 > 0 AND j.m1 = 0", "Ушёл"),
                _ => ("j.m0 = 0 AND j.m1 > 0 AND j.earlier", "Вернулся"),
            };
            format!(
                "WITH a AS (SELECT s.client_id, sum(s.monthly_minor) AS m FROM analytics_spans s \
                     WHERE s.starts_at < {s} AND s.ends_at >= {s} AND {fa} GROUP BY 1), \
                   b AS (SELECT s.client_id, sum(s.monthly_minor) AS m FROM analytics_spans s \
                     WHERE s.starts_at < {t1} AND s.ends_at >= {t1} AND {fa} GROUP BY 1), \
                   j AS (SELECT COALESCE(a.client_id, b.client_id) AS client_id, COALESCE(a.m, 0) AS m0, COALESCE(b.m, 0) AS m1, \
                     EXISTS (SELECT 1 FROM analytics_spans x WHERE x.client_id = COALESCE(a.client_id, b.client_id) \
                       AND x.starts_at < {s}) AS earlier FROM a FULL JOIN b ON a.client_id = b.client_id) \
                 SELECT j.client_id, NULL::timestamptz AS at, '{label}' AS what, \
                   (j.m1 - j.m0)::bigint AS amount FROM j WHERE {class}"
            )
        }
        BUYERS_SET => {
            let id = sql.int(
                value
                    .parse::<i64>()
                    .map_err(|_| bad("Такого разреза нет"))?,
            );
            let whose = match dim {
                "once" => format!("b.id = {id} AND b.rule_id IS NULL"),
                "rule" => format!("b.rule_id = {id}"),
                _ => return Err(bad("Такого разреза нет")),
            };
            format!(
                "SELECT q.client_id, max(p.paid_at) AS at, 'Оплата после рассылки' AS what, \
                   NULLIF(sum(p.amount_minor - p.refunded_minor) FILTER (WHERE p.currency = \
                     (SELECT a.currency FROM analytics_state a WHERE a.id)), 0)::bigint AS amount \
                 FROM broadcast_purchases q JOIN broadcasts b ON b.id = q.broadcast_id \
                 JOIN broadcast_sales sl ON sl.broadcast_id = b.id JOIN payments p ON p.id = q.payment_id \
                 WHERE {whose} AND sl.first_at >= {s} AND sl.first_at < {e} AND {KEPT} GROUP BY q.client_id"
            )
        }
        _ => return Err(bad("Такого списка нет")),
    })
}

type ClientRow = (i64, String, String, Option<i64>, Option<DateTime<Utc>>, i64);

async fn path_scope(
    ctx: &ModuleContext,
    q: &ListQuery,
    from: NaiveDate,
    to: NaiveDate,
    offset: FixedOffset,
) -> Result<PathScope, WebError> {
    let again = q
        .slice
        .as_deref()
        .is_some_and(|s| s.ends_with(super::path::AGAIN));
    let mut conn = ctx.store.conn().await?;
    let since = recorded_since(&mut conn)
        .await?
        .filter(|at| *at < bound_after(to, offset) && *at > midnight(from, offset));
    Ok(scope(from, to, offset, &q.filters(), again, since))
}

async fn clients(
    ctx: &ModuleContext,
    q: &ListQuery,
    (from, to, offset): (NaiveDate, NaiveDate, FixedOffset),
    now: DateTime<Utc>,
) -> Result<ListPage, WebError> {
    let page = q.page.unwrap_or(0).max(0);
    let start = midnight(from, offset);
    let end = bound_after(to, offset);
    let mut sql = Sql::default();
    let set = if q.set == PATH_SET {
        path_set(
            &mut sql,
            q,
            &path_scope(ctx, q, from, to, offset).await?,
            now,
        )?
    } else {
        client_set(&mut sql, q, start, end, now, ctx.core.primary_bot_id())?
    };
    let limit = sql.int(PAGE);
    let skip = sql.int(page * PAGE);
    let text = format!(
        "WITH x AS ({set}) \
         SELECT x.client_id, {NAME}, x.what, x.amount, x.at, count(*) OVER ()::bigint \
         FROM x {NAME_JOIN} ORDER BY x.at DESC NULLS LAST, x.client_id DESC LIMIT {limit} OFFSET {skip}"
    );
    let mut conn = ctx.store.conn().await?;
    let found: Vec<ClientRow> = rows(&mut conn, &sql, &text).await?;
    let total = found.first().map_or(0, |r| r.5);
    let invoice = q.set == PATH_SET
        && q.slice
            .as_deref()
            .is_some_and(|s| s.starts_with(PathStop::Invoice.as_str()));
    let money = invoice
        || q.set.starts_with("mrr_")
        || matches!(
            q.set.as_str(),
            MAIN_BALANCE_SET | REFERRAL_BALANCE_SET | referrals::INVITED_SET | BUYERS_SET
        );
    let titles = ctx.core.payment_titles();
    let bills = if invoice {
        let seen: Vec<(i64, DateTime<Utc>)> =
            found.iter().filter_map(|r| Some((r.0, r.4?))).collect();
        last_bills(&mut conn, &seen).await?
    } else {
        HashMap::new()
    };
    Ok(ListPage {
        kind: "clients",
        total,
        page,
        more: (page + 1) * PAGE < total,
        items: found
            .into_iter()
            .map(|(client_id, name, what, amount, at, _)| {
                let bill = bills.get(&client_id);
                let what = bill.map_or(what, |b| b.text(&titles));
                let stars = bill.is_some_and(|b| b.currency == "XTR");
                let amount = bill.map_or(amount, |b| Some(b.amount));
                ListItem {
                    client_id,
                    name,
                    what,
                    amount: if money { amount } else { None },
                    stars,
                    at,
                    devices: None,
                }
            })
            .collect(),
    })
}

#[derive(sqlx::FromRow)]
struct Bill {
    client_id: i64,
    provider: String,
    method: String,
    amount: i64,
    currency: String,
}

impl Bill {
    fn text(&self, titles: &[PaymentTitle]) -> String {
        let mut text = labels::provider(titles, &self.provider);
        if !self.method.is_empty() {
            text.push_str(" · ");
            text.push_str(&labels::method(titles, &self.provider, &self.method));
        }
        text
    }
}

async fn last_bills(
    db: &mut impl Db,
    seen: &[(i64, DateTime<Utc>)],
) -> Result<HashMap<i64, Bill>, WebError> {
    let found: Vec<Bill> = sqlx::query_as(
        "SELECT w.client_id, l.provider, l.method, l.amount, l.currency \
         FROM unnest($1::bigint[], $2::timestamptz[]) w(client_id, at) \
         CROSS JOIN LATERAL (SELECT p.provider, COALESCE(p.pay_method, '') AS method, \
             p.amount_minor AS amount, p.currency FROM payments p \
           JOIN orders o ON o.id = p.order_id AND o.kind IN ('new', 'renewal', 'change') \
           WHERE p.client_id = w.client_id AND p.provider NOT IN ('balance', 'manual') AND p.created_at <= w.at \
           ORDER BY p.id DESC LIMIT 1) l",
    )
    .bind(seen.iter().map(|s| s.0).collect::<Vec<_>>())
    .bind(seen.iter().map(|s| s.1).collect::<Vec<_>>())
    .fetch_all(db.conn())
    .await
    .map_err(sn_store::StoreError::from)?;
    Ok(found.into_iter().map(|b| (b.client_id, b)).collect())
}

type DeviceRow = (
    i64,
    String,
    Option<i64>,
    i32,
    Option<i32>,
    Option<i32>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
    i64,
);

fn device_cond(slice: &str) -> Option<&'static str> {
    if slice == DEVICES_FULL {
        return Some(DEVICES_FULL_COND);
    }
    DEVICE_SLOTS
        .iter()
        .find(|slot| slot.slice == slice)
        .map(|slot| slot.cond)
}

async fn devices(
    ctx: &ModuleContext,
    q: &ListQuery,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> Result<ListPage, WebError> {
    let page = q.page.unwrap_or(0).max(0);
    let cond = device_cond(q.slice.as_deref().unwrap_or(DEVICES_FULL))
        .ok_or_else(|| bad("Такого разреза нет"))?;
    let filters = q.filters();
    let mut sql = Sql::default();
    let n = sql.time(now);
    let t = filters.tariff_cond(&mut sql, "s.tariff_id");
    let f = filters.client(&mut sql, "s.client_id");
    let limit = sql.int(PAGE);
    let skip = sql.int(page * PAGE);
    let found_in = format!(
        "subscriptions s WHERE s.ended_at IS NULL AND COALESCE(s.status, 'active') IN ('active', 'limited') \
           AND (s.expire_at IS NULL OR s.expire_at > {n}) AND {t} AND {f} AND {cond}"
    );
    let text = format!(
        "WITH x AS (SELECT s.id, s.client_id, s.tariff_id, s.extra_devices, s.devices_count, s.hwid_limit, \
             s.expire_at, s.online_at FROM {found_in} \
           ORDER BY s.online_at DESC NULLS LAST, s.id DESC LIMIT {limit} OFFSET {skip}) \
         SELECT x.client_id, {NAME}, x.tariff_id, x.extra_devices, x.devices_count, x.hwid_limit, \
           x.expire_at, x.online_at, (SELECT count(*) FROM {found_in})::bigint \
         FROM x {NAME_JOIN} ORDER BY x.online_at DESC NULLS LAST, x.id DESC"
    );
    let mut conn = ctx.store.conn().await?;
    let names = labels::names(&mut conn).await?;
    let found: Vec<DeviceRow> = rows(&mut conn, &sql, &text).await?;
    let total = found.first().map_or(0, |r| r.8);
    Ok(ListPage {
        kind: "clients",
        total,
        page,
        more: (page + 1) * PAGE < total,
        items: found
            .into_iter()
            .map(
                |(client_id, name, tariff, extra, count, limit, expire, online, _)| {
                    let mut what = vec![names.tariff(tariff)];
                    if extra > 0 {
                        what.push(format!("докуплено {extra}"));
                    }
                    what.push(match expire {
                        Some(at) => format!("до {}", at.with_timezone(&offset).format("%d.%m.%Y")),
                        None => "без срока".into(),
                    });
                    ListItem {
                        client_id,
                        name,
                        what: what.join(" · "),
                        amount: None,
                        stars: false,
                        at: online,
                        devices: Some(Devices { count, limit }),
                    }
                },
            )
            .collect(),
    })
}

pub fn needs_clients(set: &str) -> bool {
    matches!(
        set,
        DEVICES_SET
            | PATH_SET
            | REPEAT_SET
            | BUYERS_SET
            | ads::SUSPICIOUS_SET
            | referrals::INVITED_SET
    )
}

pub async fn page(
    ctx: &ModuleContext,
    who: &AdminPrincipal,
    q: &ListQuery,
    now: DateTime<Utc>,
) -> Result<ListPage, WebError> {
    if needs_clients(&q.set) && !who.can(Permission::ClientsRead) {
        return Err(WebError::forbidden());
    }
    let offset = {
        let mut conn = ctx.store.conn().await?;
        offset(&mut conn).await?
    };
    let today = super::query::local_day(now, offset);
    let to = q.to.unwrap_or(today);
    let from = q.from.unwrap_or(to);
    if from > to {
        return Err(bad("Начало периода позже конца"));
    }
    let start = midnight(from, offset);
    let end = bound_after(to, offset);
    match q.set.as_str() {
        "revenue" | "promo" | "stars" | "crypto" | "balance" | "refunds" => {
            payments(ctx, q, start, end).await
        }
        "invoices" | "abandoned" => invoices(ctx, q, start, end).await,
        DEVICES_SET => devices(ctx, q, now, offset).await,
        _ => clients(ctx, q, (from, to, offset), now).await,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Options {
    pub tariffs: Vec<Choice>,
    pub categories: Vec<Choice>,
    pub channels: Vec<Choice>,
    pub sources: Vec<Choice>,
    pub providers: Vec<Choice>,
    pub methods: Vec<Choice>,
}

pub async fn options(ctx: &ModuleContext) -> Result<Options, WebError> {
    let mut conn = ctx.store.conn().await?;
    let tariffs: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, name FROM tariffs WHERE deleted_at IS NULL ORDER BY sort, id")
            .fetch_all(conn.conn())
            .await
            .map_err(sn_store::StoreError::from)?;
    let categories: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, name FROM tariff_categories WHERE deleted_at IS NULL ORDER BY sort, id",
    )
    .fetch_all(conn.conn())
    .await
    .map_err(sn_store::StoreError::from)?;
    let utm: Vec<(String,)> = sqlx::query_as(
        "SELECT DISTINCT source FROM client_utm WHERE source IS NOT NULL ORDER BY 1 LIMIT 300",
    )
    .fetch_all(conn.conn())
    .await
    .map_err(sn_store::StoreError::from)?;
    let links: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, name FROM promo_links ORDER BY id DESC LIMIT 300")
            .fetch_all(conn.conn())
            .await
            .map_err(sn_store::StoreError::from)?;
    let used: Vec<(String, String)> = sqlx::query_as(
        "SELECT DISTINCT provider, method FROM analytics_payments WHERE provider <> 'balance' ORDER BY 1, 2",
    )
    .fetch_all(conn.conn())
    .await
    .map_err(sn_store::StoreError::from)?;
    let titles = ctx.core.payment_titles();
    let mut providers: Vec<Choice> = Vec::new();
    let mut methods: Vec<Choice> = Vec::new();
    for (p, m) in &used {
        if !providers.iter().any(|c| &c.value == p) {
            providers.push(Choice {
                value: p.clone(),
                label: labels::provider(&titles, p),
            });
        }
        if !m.is_empty() {
            methods.push(Choice {
                value: format!("{p}/{m}"),
                label: format!(
                    "{} · {}",
                    labels::provider(&titles, p),
                    labels::method(&titles, p, m)
                ),
            });
        }
    }
    let mut sources = vec![
        Choice {
            value: "none".into(),
            label: "Без источника".into(),
        },
        Choice {
            value: "ref".into(),
            label: "Рефералы".into(),
        },
        Choice {
            value: "gift".into(),
            label: "Подарки".into(),
        },
    ];
    sources.extend(utm.into_iter().map(|(s,)| Choice {
        value: format!("utm:{s}"),
        label: format!("Метка {s}"),
    }));
    sources.extend(links.into_iter().map(|(id, name)| Choice {
        value: format!("promo:{id}"),
        label: format!("Промо-ссылка «{name}»"),
    }));
    Ok(Options {
        tariffs: tariffs
            .into_iter()
            .map(|(id, name)| Choice {
                value: id.to_string(),
                label: name,
            })
            .collect(),
        categories: categories
            .into_iter()
            .map(|(id, name)| Choice {
                value: id.to_string(),
                label: name,
            })
            .collect(),
        channels: ["bot", "miniapp", "cabinet", "autorenew", "admin", "unknown"]
            .iter()
            .map(|c| Choice {
                value: (*c).to_string(),
                label: labels::channel(if *c == "unknown" { "" } else { c }).to_string(),
            })
            .collect(),
        sources,
        providers,
        methods,
    })
}
