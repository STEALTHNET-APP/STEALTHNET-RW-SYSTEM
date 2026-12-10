use super::metric::{Column, Detail, ListRef, Metric, Row, Unit, num, pct_text, ratio, share};
use super::query::{Dates, SourceFilter, Sql, local_day, rows};
use super::sources::{SourceStat, age, join_sub, slice_of};
use super::tab::Ctx;
use crate::catalog::utm::spend::{self, TagSpend};
use chrono::Duration;
use sn_store::StoreResult;

pub const SUSPICIOUS_SET: &str = "suspicious";

const EARLY_DAYS: i64 = 30;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    pub stat: SourceStat,
    pub spend: i64,
    pub suspicious: i64,
}

impl Line {
    fn add(&mut self, other: &Line) {
        self.stat.add(&other.stat);
        self.spend += other.spend;
        self.suspicious += other.suspicious;
    }

    fn shown(&self) -> bool {
        self.spend > 0 || self.stat.clicks > 0 || self.stat.registrations > 0
    }

    pub fn per_arrived(&self) -> Option<f64> {
        ratio(num(self.spend), num(self.stat.registrations)).filter(|_| self.spend > 0)
    }

    pub fn per_paid(&self) -> Option<f64> {
        ratio(num(self.spend), num(self.stat.paid)).filter(|_| self.spend > 0)
    }

    pub fn payback(&self) -> Option<f64> {
        share(num(self.stat.revenue_all), num(self.spend))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Source {
    pub key: String,
    pub total: Line,
    pub parts: Vec<Line>,
}

#[derive(Debug, Clone, Default)]
pub struct Ads {
    pub lines: Vec<Source>,
    pub prev_spend: Option<i64>,
    pub antibot: bool,
}

impl Ads {
    pub fn total(&self) -> Line {
        let mut out = Line::default();
        for source in &self.lines {
            out.add(&source.total);
        }
        out
    }

    pub fn bought(&self) -> Line {
        let mut out = Line::default();
        for source in self.lines.iter().filter(|s| s.total.spend > 0) {
            out.add(&source.total);
        }
        out
    }
}

fn wanted(filter: &Option<SourceFilter>, source: &str, campaign: &str) -> bool {
    match filter {
        None => true,
        Some(SourceFilter::Utm {
            source: own,
            campaign: only,
        }) => own == source && only.as_ref().is_none_or(|c| c == campaign),
        Some(_) => false,
    }
}

async fn spends(c: &Ctx<'_>, dates: Dates) -> StoreResult<Vec<TagSpend>> {
    let mut conn = c.store.conn().await?;
    let mut found =
        spend::by_tags(&mut conn, dates.from, dates.to, c.range.offset, c.currency).await?;
    found.retain(|s| wanted(&c.filters.source, &s.source, &s.campaign));
    Ok(found)
}

fn prev_dates(c: &Ctx<'_>) -> Option<Dates> {
    let (start, end) = c.range.prev_window()?;
    let from = local_day(start, c.range.offset);
    let last = local_day(end - Duration::milliseconds(1), c.range.offset);
    Some(Dates {
        from,
        to: last.max(from),
    })
}

type Marked = (String, String, String, i64);

async fn marked(c: &Ctx<'_>) -> StoreResult<Vec<Marked>> {
    let mut sql = Sql::default();
    let s = sql.time(c.range.start());
    let e = sql.time(c.range.end());
    let f = c.filters.source_cond(&mut sql, "ac");
    let text = format!(
        "SELECT ac.source_key, ac.utm_medium, ac.utm_campaign, count(*)::bigint \
         FROM analytics_clients ac JOIN antibot_marks m ON m.client_id = ac.client_id AND m.cleared_at IS NULL \
         WHERE ac.source_type = 'utm' AND ac.created_at >= {s} AND ac.created_at < {e} AND NOT ac.deleted AND {f} \
         GROUP BY 1, 2, 3"
    );
    let mut conn = c.store.conn().await?;
    rows(&mut conn, &sql, &text).await
}

pub async fn collect(c: &Ctx<'_>, stats: &[SourceStat], antibot: bool) -> StoreResult<Ads> {
    let spent = spends(c, c.range.dates).await?;
    let prev_spend = match prev_dates(c) {
        Some(dates) => Some(spends(c, dates).await?.iter().map(|s| s.minor).sum()),
        None => None,
    };
    let marks = if antibot {
        marked(c).await?
    } else {
        Vec::new()
    };
    let mut parts: Vec<Line> = stats
        .iter()
        .filter(|s| s.source_type == "utm")
        .map(|s| Line {
            stat: s.clone(),
            ..Line::default()
        })
        .collect();
    fn at<'a>(
        parts: &'a mut Vec<Line>,
        source: &str,
        medium: &str,
        campaign: &str,
    ) -> &'a mut Line {
        let found = parts.iter().position(|p| {
            p.stat.source_key == source && p.stat.medium == medium && p.stat.campaign == campaign
        });
        let index = found.unwrap_or_else(|| {
            parts.push(Line {
                stat: SourceStat {
                    source_type: "utm".into(),
                    source_key: source.into(),
                    medium: medium.into(),
                    campaign: campaign.into(),
                    ..SourceStat::default()
                },
                ..Line::default()
            });
            parts.len() - 1
        });
        &mut parts[index]
    }
    for s in &spent {
        at(&mut parts, &s.source, &s.medium, &s.campaign).spend += s.minor;
    }
    for (source, medium, campaign, n) in &marks {
        at(&mut parts, source, medium, campaign).suspicious += n;
    }
    let mut lines: Vec<Source> = Vec::new();
    for part in parts.into_iter().filter(Line::shown) {
        match lines.iter_mut().find(|s| s.key == part.stat.source_key) {
            Some(source) => {
                source.total.add(&part);
                source.parts.push(part);
            }
            None => {
                let mut total = part.clone();
                total.stat.medium.clear();
                total.stat.campaign.clear();
                lines.push(Source {
                    key: part.stat.source_key.clone(),
                    total,
                    parts: vec![part],
                });
            }
        }
    }
    lines.retain(|s| s.total.spend > 0 || s.total.stat.clicks > 0);
    let order = |a: &Line, b: &Line| {
        b.spend
            .cmp(&a.spend)
            .then(b.stat.registrations.cmp(&a.stat.registrations))
            .then(b.stat.clicks.cmp(&a.stat.clicks))
    };
    lines.sort_by(|a, b| order(&a.total, &b.total).then(a.key.cmp(&b.key)));
    for source in &mut lines {
        source.parts.sort_by(order);
    }
    Ok(Ads {
        lines,
        prev_spend,
        antibot,
    })
}

fn columns(antibot: bool) -> Vec<Column> {
    let mut out = vec![
        Column::new("Расход", Unit::Money),
        Column::new("Пришли", Unit::Count),
        Column::new("Оплатили", Unit::Count).share_of(1),
        Column::new("Цена пришедшего", Unit::Money),
        Column::new("Цена клиента", Unit::Money),
        Column::new("Принесли", Unit::Money),
        Column::new("Окупаемость", Unit::Percent),
    ];
    if antibot {
        out.push(
            Column::new("Подозрительные", Unit::Count)
                .share_of(1)
                .list(SUSPICIOUS_SET),
        );
    }
    out
}

fn cells(line: &Line, priced: &Line, antibot: bool) -> Vec<Option<f64>> {
    let mut out = vec![
        (line.spend > 0).then(|| num(line.spend)),
        Some(num(line.stat.registrations)),
        Some(num(line.stat.paid)),
        priced.per_arrived(),
        priced.per_paid(),
        Some(num(line.stat.revenue_all)),
        priced.payback(),
    ];
    if antibot {
        out.push(Some(num(line.suspicious)));
    }
    out
}

fn row(
    c: &Ctx<'_>,
    label: String,
    sub: Option<String>,
    line: &Line,
    whole: bool,
    antibot: bool,
) -> Row {
    Row {
        label,
        sub,
        cells: cells(line, line, antibot),
        list: Some(
            ListRef::clients("source")
                .slice(slice_of(&line.stat, !whole))
                .dates(c.range.dates.from, c.range.dates.to),
        ),
        children: Vec::new(),
    }
}

fn children(c: &Ctx<'_>, source: &Source, antibot: bool) -> Vec<Row> {
    if source.parts.len() < 2 && source.parts.iter().all(|p| p.stat.campaign.is_empty()) {
        return Vec::new();
    }
    source
        .parts
        .iter()
        .map(|p| {
            let label = if p.stat.campaign.is_empty() {
                "без кампании".into()
            } else {
                p.stat.campaign.clone()
            };
            let medium = (!p.stat.medium.is_empty()).then(|| p.stat.medium.clone());
            let sub = join_sub(medium, age(p.stat.since, c.range.now));
            row(c, label, sub, p, false, antibot)
        })
        .collect()
}

fn fresh(c: &Ctx<'_>) -> bool {
    c.range.now - c.range.start() < Duration::days(EARLY_DAYS)
}

fn footnote(c: &Ctx<'_>, ads: &Ads) -> String {
    let mut out = String::from(
        "«Принесли» — все оплаты пришедших за период до сегодняшнего дня, без возвратов; «Окупаемость» — сколько это от расхода.",
    );
    if ads.total().spend > 0 && ads.lines.iter().any(|s| s.total.spend == 0) {
        out.push_str(" В «Итого» цены и окупаемость — по тем, у кого указан расход.");
    }
    if fresh(c) {
        out.push_str(
            " Эти клиенты пришли меньше месяца назад и могли ещё не продлить: окупаемость ниже 100\u{a0}% — пока не провал, судить рано.",
        );
    }
    out
}

pub fn metric(c: &Ctx<'_>, ads: &Ads) -> Metric {
    let total = ads.total();
    let bought = ads.bought();
    let rows = ads
        .lines
        .iter()
        .map(|source| Row {
            children: children(c, source, ads.antibot),
            ..row(
                c,
                c.names.source("utm", &source.key),
                age(source.total.stat.since, c.range.now),
                &source.total,
                true,
                ads.antibot,
            )
        })
        .collect();
    let note = match bought.payback() {
        None => "расходы не указаны".to_string(),
        Some(payback) => format!("окупаемость {}", pct_text(payback)),
    };
    Metric::new(
        "ads",
        "Реклама",
        Unit::Money,
        (total.spend > 0).then(|| num(total.spend)),
    )
    .prev(ads.prev_spend.filter(|v| *v > 0).map(num))
    .note(note)
    .hint("Расходы по датам указываются в карточке ссылки в «UTM-метках». Пока их нет, бюджет ссылки считается потраченным в день её создания")
    .detail(
        Detail::table(columns(ads.antibot), rows)
            .total(Row::total(cells(&total, &bought, ads.antibot)))
            .footnote(Some(footnote(c, ads))),
    )
}
