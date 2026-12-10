use super::labels;
use super::metric::{ListRef, num, share};
use super::query::{Dim, Filters, SourceFilter, Sql, local_day, rows};
use super::sources::trial_on;
use super::tab::Ctx;
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use serde::Serialize;
use sn_store::{ClientPath, Db, PathArgs, PathScope, PathStop, StoreResult};

pub const PATH_SET: &str = "path";
pub const AGAIN: &str = ":again";
const DIMS: [Dim; 4] = [Dim::Tariff, Dim::Category, Dim::Channel, Dim::Source];

impl PathArgs for Sql {
    fn int(&mut self, value: i64) -> String {
        Sql::int(self, value)
    }

    fn text(&mut self, value: &str) -> String {
        Sql::text(self, value)
    }

    fn time(&mut self, value: DateTime<Utc>) -> String {
        Sql::time(self, value)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stop {
    pub key: PathStop,
    pub count: i64,
    pub text: &'static str,
    pub lost: bool,
    pub most: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<ListRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write: Option<ClientPath>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    pub key: &'static str,
    pub title: &'static str,
    pub value: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passed: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub stops: Vec<Stop>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Clicks {
    pub clicks: i64,
    pub came: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Journey {
    pub steps: Vec<Step>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clicks: Option<Clicks>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PurchaseRow {
    pub key: &'static str,
    pub title: &'static str,
    pub total: i64,
    pub channels: Vec<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop: Option<Stop>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Purchases {
    pub first: Vec<PurchaseRow>,
    pub again: Vec<PurchaseRow>,
    pub channels: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<NaiveDate>,
    pub complete: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PathReport {
    pub journey: Journey,
    pub purchases: Purchases,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignored: Option<String>,
}

impl PathReport {
    fn stops(&mut self) -> impl Iterator<Item = &mut Stop> {
        self.journey
            .steps
            .iter_mut()
            .flat_map(|s| s.stops.iter_mut())
            .chain(
                self.purchases
                    .first
                    .iter_mut()
                    .chain(self.purchases.again.iter_mut())
                    .filter_map(|r| r.stop.as_mut()),
            )
    }

    pub fn hide_lists(&mut self) {
        for stop in self.stops() {
            stop.list = None;
        }
    }

    pub fn hide_write(&mut self) {
        for stop in self.stops() {
            stop.write = None;
        }
    }
}

fn source_text(source: &SourceFilter) -> String {
    match source {
        SourceFilter::Utm {
            source,
            campaign: Some(campaign),
        } => format!("utm:{source}/{campaign}"),
        SourceFilter::Utm { source, .. } => format!("utm:{source}"),
        SourceFilter::Promo(id) => format!("promo:{id}"),
        SourceFilter::Referral => "ref".into(),
        SourceFilter::Gift => "gift".into(),
        SourceFilter::Unlabeled => "none".into(),
    }
}

pub fn scope(
    from: NaiveDate,
    to: NaiveDate,
    offset: FixedOffset,
    filters: &Filters,
    again: bool,
    since: Option<DateTime<Utc>>,
) -> PathScope {
    PathScope {
        from,
        to,
        offset: offset.local_minus_utc() / 60,
        since,
        source: filters.source.as_ref().map(source_text),
        channel: filters.channel.clone(),
        tariff: filters.tariff,
        category: filters.category,
        again,
    }
}

pub async fn recorded_since(db: &mut impl Db) -> StoreResult<Option<DateTime<Utc>>> {
    Ok(sqlx::query_scalar("SELECT min(at) FROM purchase_steps")
        .fetch_one(db.conn())
        .await?)
}

fn stop(
    scope: &PathScope,
    key: PathStop,
    count: i64,
    text: &'static str,
    lost: bool,
) -> Option<Stop> {
    if count == 0 {
        return None;
    }
    let mut slice = key.as_str().to_string();
    if scope.again {
        slice.push_str(AGAIN);
    }
    let title = key.title();
    let mut letters = title.chars();
    let title = letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + letters.as_str()
    });
    Some(Stop {
        key,
        count,
        text,
        lost,
        most: false,
        list: Some(
            ListRef::clients(PATH_SET)
                .slice(slice)
                .dates(scope.from, scope.to)
                .title(title),
        ),
        write: lost.then(|| ClientPath {
            stop: key,
            scope: scope.clone(),
        }),
    })
}

const COUNTS: [&str; 19] = [
    "count(*)",
    "count(w.trial_at)",
    "count(w.connected_at)",
    "count(w.first_paid_at)",
    "count(w.p1)",
    "count(w.p2)",
    "count(w.p3)",
    "count(*) FILTER (WHERE w.trial_at IS NULL AND (w.p1 IS NOT NULL OR w.first_paid_at IS NOT NULL))",
    "count(*) FILTER (WHERE w.connected_at IS NULL AND w.p1 IS NOT NULL)",
    "count(*) FILTER (WHERE w.stop = 'came')",
    "count(*) FILTER (WHERE w.stop = 'tried')",
    "count(*) FILTER (WHERE w.stop = 'connected')",
    "count(*) FILTER (WHERE w.stop = 'free')",
    "count(*) FILTER (WHERE w.stop = 'nosub')",
    "count(*) FILTER (WHERE w.stop = 'early')",
    "count(*) FILTER (WHERE w.stop = 'lapsed')",
    "count(*) FILTER (WHERE w.stop = 'early_twice')",
    "count(*) FILTER (WHERE w.stop = 'lapsed_twice')",
    "count(*) FILTER (WHERE w.stop = 'loyal')",
];

async fn clicks(c: &Ctx<'_>) -> StoreResult<Option<Clicks>> {
    let utm = match &c.filters.source {
        None => None,
        Some(SourceFilter::Utm { source, campaign }) => Some((source.clone(), campaign.clone())),
        Some(_) => return Ok(None),
    };
    if c.filters.tariff.is_some() || c.filters.category.is_some() || c.filters.channel.is_some() {
        return Ok(None);
    }
    let (source, campaign) = utm.map_or((None, None), |(s, c)| (Some(s), c));
    let mut conn = c.store.conn().await?;
    let found: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COALESCE(sum(u.clicks), 0)::bigint FROM utm_clicks u WHERE u.at >= $1 AND u.at < $2 \
             AND ($3::text IS NULL OR u.source = $3) AND ($4::text IS NULL OR u.campaign = $4)), \
           (SELECT count(*) FROM analytics_clients ac WHERE ac.created_at >= $1 AND ac.created_at < $2 \
             AND NOT ac.deleted AND ac.source_type = 'utm' \
             AND ($3::text IS NULL OR ac.source_key = $3) AND ($4::text IS NULL OR ac.utm_campaign = $4))",
    )
    .bind(c.range.start())
    .bind(c.range.end())
    .bind(source)
    .bind(campaign)
    .fetch_one(conn.conn())
    .await?;
    Ok((found.0 > 0).then_some(Clicks {
        clicks: found.0,
        came: found.1,
    }))
}

async fn journey(c: &Ctx<'_>, scope: &PathScope) -> StoreResult<Journey> {
    let mut sql = Sql::default();
    let inner = scope.journey(&mut sql, c.range.now)?;
    let columns = COUNTS
        .iter()
        .map(|v| format!("{v}::bigint"))
        .collect::<Vec<_>>()
        .join(", ");
    let text = format!("SELECT ARRAY[{columns}] FROM ({inner}) w");
    let (counts, clicks) = tokio::try_join!(
        async {
            let mut conn = c.store.conn().await?;
            let found: Vec<(Vec<i64>,)> = rows(&mut conn, &sql, &text).await?;
            StoreResult::Ok(found.into_iter().next().map(|r| r.0).unwrap_or_default())
        },
        clicks(c)
    )?;
    let n = |i: usize| counts.get(i).copied().unwrap_or(0);
    let by_tariff = scope.tariff.is_some() || scope.category.is_some();
    let trials = {
        let mut conn = c.store.conn().await?;
        n(1) > 0 || trial_on(&mut conn).await?
    };
    let base = if by_tariff { n(4) } else { n(0) };
    let mut steps = Vec::new();
    let mut add =
        |key, title, value: i64, stops: Vec<Option<Stop>>, note: Option<String>, reached: i64| {
            let stops: Vec<Stop> = stops.into_iter().flatten().collect();
            let waiting: i64 = stops.iter().filter(|s| !s.lost).map(|s| s.count).sum();
            let left: i64 = stops.iter().map(|s| s.count).sum();
            steps.push(Step {
                key,
                title,
                value,
                share: share(num(value), num(base)),
                passed: share(num(reached - left), num(reached - waiting)),
                note,
                stops,
            });
        };
    let mut reached = n(0);
    if !by_tariff {
        add(
            "came",
            "Пришли",
            n(0),
            vec![stop(
                scope,
                PathStop::Came,
                n(9),
                "ничего не сделали после входа",
                true,
            )],
            clicks
                .as_ref()
                .filter(|_| scope.source.is_none())
                .map(|k| format!("{} по рекламным ссылкам", k.came)),
            reached,
        );
        reached -= n(9);
        if trials {
            add(
                "tried",
                "Попробовали",
                n(1),
                vec![stop(
                    scope,
                    PathStop::Tried,
                    n(10),
                    "взяли пробный период, но не подключились",
                    true,
                )],
                (n(7) > 0).then(|| format!("ещё {} — сразу с оплатой", n(7))),
                reached,
            );
        }
        reached -= n(10);
        add(
            "connected",
            "Подключились",
            n(2),
            vec![
                stop(
                    scope,
                    PathStop::Connected,
                    n(11),
                    "подключались, но не оплатили",
                    true,
                ),
                stop(
                    scope,
                    PathStop::Free,
                    n(12),
                    "пока пользуются бесплатно",
                    false,
                ),
            ],
            (n(8) > 0).then(|| format!("ещё {} — с оплатой, но без подключения", n(8))),
            reached,
        );
        reached -= n(11) + n(12);
    } else {
        reached = n(4);
    }
    add(
        "paid",
        "Оплатили",
        if by_tariff { n(4) } else { n(3) },
        vec![
            stop(
                scope,
                PathStop::Lapsed,
                n(15),
                "срок закончился, не продлили",
                true,
            ),
            stop(
                scope,
                PathStop::Nosub,
                n(13),
                "пополнили баланс, подписку не купили",
                true,
            ),
            stop(scope, PathStop::Early, n(14), "срок ещё идёт", false),
        ],
        None,
        reached,
    );
    reached -= n(13) + n(14) + n(15);
    add(
        "renewed",
        "Продлили",
        n(5),
        vec![
            stop(
                scope,
                PathStop::LapsedTwice,
                n(17),
                "продлили один раз и ушли",
                true,
            ),
            stop(scope, PathStop::EarlyTwice, n(16), "срок ещё идёт", false),
        ],
        None,
        reached,
    );
    add("third", "Платят третий раз", n(6), Vec::new(), None, 0);
    let most = steps
        .iter()
        .flat_map(|s| s.stops.iter())
        .filter(|s| s.lost)
        .max_by_key(|s| s.count)
        .map(|s| s.key);
    for found in steps.iter_mut().flat_map(|s| s.stops.iter_mut()) {
        found.most = Some(found.key) == most;
    }
    Ok(Journey {
        steps,
        clicks,
        note: by_tariff.then(|| {
            "Тариф известен только у тех, кто купил, поэтому с этим фильтром путь начинается с первой оплаты."
                .into()
        }),
    })
}

pub const CHANNELS: [&str; 3] = ["bot", "cabinet", "miniapp"];
const PURCHASE_STEPS: [(&str, &str); 5] = [
    ("opened", "Открыли тарифы"),
    ("picked", "Выбрали тариф и срок"),
    ("checkout", "Дошли до оплаты"),
    ("invoice", "Создали счёт"),
    ("paid", "Оплатили"),
];
const PURCHASE_STOPS: [(PathStop, &str); 4] = [
    (PathStop::Opened, "не выбрали тариф"),
    (PathStop::Picked, "не пошли к оплате"),
    (PathStop::Checkout, "не создали счёт"),
    (PathStop::Invoice, "не оплатили счёт"),
];

async fn purchases(
    c: &Ctx<'_>,
    scope: &PathScope,
    complete: bool,
) -> StoreResult<Vec<PurchaseRow>> {
    let mut sql = Sql::default();
    let inner = scope.purchases(&mut sql)?;
    let stopped = PathScope::stopped(&mut sql, "r", c.range.now);
    let counts = (1..=5)
        .map(|i| format!("count(*) FILTER (WHERE q.step >= {i})"))
        .collect::<Vec<_>>()
        .join(", ");
    let text = format!(
        "WITH r AS MATERIALIZED ({inner}) \
         SELECT '', ARRAY[{counts}]::bigint[] FROM (SELECT client_id, max(step) AS step FROM r GROUP BY 1) q \
         UNION ALL SELECT q.channel, ARRAY[{counts}]::bigint[] FROM r q GROUP BY 1 \
         UNION ALL SELECT 'stop', ARRAY[{counts}, count(*)]::bigint[] FROM ({stopped}) q"
    );
    let mut conn = c.store.conn().await?;
    let found: Vec<(String, Vec<i64>)> = rows(&mut conn, &sql, &text).await?;
    let get = |key: &str, i: usize| {
        found
            .iter()
            .find(|r| r.0 == key)
            .and_then(|r| r.1.get(i))
            .copied()
            .unwrap_or(0)
    };
    let skip = if !complete {
        3
    } else if scope.tariff.is_some() || scope.category.is_some() {
        1
    } else {
        0
    };
    let mut out: Vec<PurchaseRow> = PURCHASE_STEPS
        .iter()
        .enumerate()
        .skip(skip)
        .map(|(i, (key, title))| PurchaseRow {
            key,
            title,
            total: get("", i),
            channels: CHANNELS.iter().map(|ch| get(ch, i)).collect(),
            stop: PURCHASE_STOPS.get(i).and_then(|(key, text)| {
                stop(scope, *key, get("stop", i) - get("stop", i + 1), text, true)
            }),
        })
        .collect();
    let most = out
        .iter()
        .filter_map(|r| r.stop.as_ref())
        .max_by_key(|s| s.count)
        .map(|s| s.key);
    for found in out.iter_mut().filter_map(|r| r.stop.as_mut()) {
        found.most = Some(found.key) == most;
    }
    Ok(out)
}

pub async fn build(c: &Ctx<'_>) -> StoreResult<PathReport> {
    let since = {
        let mut conn = c.store.conn().await?;
        recorded_since(&mut conn).await?
    };
    let complete = since.is_some_and(|at| at < c.range.end());
    let (from, to) = (c.range.dates.from, c.range.dates.to);
    let whole = scope(from, to, c.range.offset, &c.filters, false, None);
    let from_start = since.filter(|at| complete && *at > c.range.start());
    let first = scope(from, to, c.range.offset, &c.filters, false, from_start);
    let again = scope(from, to, c.range.offset, &c.filters, true, from_start);
    let (journey, first, again) = tokio::try_join!(
        journey(c, &whole),
        purchases(c, &first, complete),
        purchases(c, &again, complete)
    )?;
    Ok(PathReport {
        journey,
        purchases: Purchases {
            first,
            again,
            channels: CHANNELS.iter().map(|ch| labels::channel(ch)).collect(),
            since: if complete {
                from_start.map(|at| local_day(at, c.range.offset))
            } else {
                since.map(|at| local_day(at, c.range.offset))
            },
            complete,
        },
        ignored: c.filters.ignored(&DIMS),
    })
}
