use super::labels;
use super::metric::{Column, Detail, Metric, Row, Unit, num, pct_text, share};
use super::query::{Dates, Sql, Step, bounds_of, month_end, rows, starts};
use super::tab::Ctx;
use crate::catalog::utm::spend;
use crate::context::HostingPayment;
use chrono::{DateTime, Datelike, Months, NaiveDate, Utc};
use sn_domain::payment::{ProviderFees, providers};
use sn_store::{Db, StoreResult};
use std::collections::HashMap;

const MONTHS: u32 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cost {
    Fees,
    Hosting,
    Other,
    Ads,
    Referral,
    Prizes,
    Topup,
    Email,
    Channel,
    Telegram,
    Welcome,
}

impl Cost {
    const ALL: [Cost; 11] = [
        Cost::Fees,
        Cost::Hosting,
        Cost::Other,
        Cost::Ads,
        Cost::Referral,
        Cost::Prizes,
        Cost::Topup,
        Cost::Email,
        Cost::Channel,
        Cost::Telegram,
        Cost::Welcome,
    ];

    const fn title(self) -> &'static str {
        match self {
            Cost::Fees => "Комиссии платёжек",
            Cost::Hosting => "Хостинг",
            Cost::Other => "Прочие расходы",
            Cost::Ads => "Реклама",
            Cost::Referral => "Начислено рефералам",
            Cost::Prizes => "Денежные призы",
            Cost::Topup => "Бонусы за пополнения",
            Cost::Email => "Бонусы за привязку почты",
            Cost::Channel => "Бонусы за подписку на канал",
            Cost::Telegram => "Бонусы за привязку Telegram",
            Cost::Welcome => "Бонусы приглашённым",
        }
    }

    const fn always(self) -> bool {
        matches!(self, Cost::Hosting | Cost::Referral | Cost::Prizes)
    }

    fn of_entry(kind: &str) -> Option<Cost> {
        Some(match kind {
            "contest" | "roulette" => Cost::Prizes,
            "topup_bonus" | "topup_bonus_reversal" => Cost::Topup,
            "email_bonus" => Cost::Email,
            "channel_bonus" => Cost::Channel,
            "telegram_bonus" => Cost::Telegram,
            "referral_welcome" | "referral_welcome_reversal" => Cost::Welcome,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sheet {
    pub revenue: f64,
    costs: Vec<(Cost, f64)>,
    fees: Vec<(String, f64)>,
    unpriced: Vec<String>,
}

impl Sheet {
    fn add(&mut self, cost: Cost, value: f64) {
        match self.costs.iter_mut().find(|(c, _)| *c == cost) {
            Some((_, sum)) => *sum += value,
            None => self.costs.push((cost, value)),
        }
    }

    pub fn cost(&self, cost: Cost) -> f64 {
        self.costs
            .iter()
            .find(|(c, _)| *c == cost)
            .map_or(0.0, |(_, sum)| *sum)
    }

    pub fn spent(&self) -> f64 {
        self.costs.iter().map(|(_, sum)| *sum).sum()
    }

    pub fn profit(&self) -> f64 {
        self.revenue - self.spent()
    }

    fn empty(&self) -> bool {
        self.revenue == 0.0 && self.costs.iter().all(|(_, sum)| *sum == 0.0)
    }
}

pub struct Inputs<'a> {
    pub fees: HashMap<String, ProviderFees>,
    pub hosting: Option<&'a [HostingPayment]>,
    pub finance: bool,
}

fn slot(sheets: &mut [Sheet], bucket: i32) -> Option<&mut Sheet> {
    usize::try_from(bucket - 1)
        .ok()
        .and_then(|i| sheets.get_mut(i))
}

type PayRow = (i32, String, String, i64, i64, i64);

async fn sheets(
    c: &Ctx<'_>,
    inputs: &Inputs<'_>,
    bounds: &[DateTime<Utc>],
) -> StoreResult<Vec<Sheet>> {
    let mut out = vec![Sheet::default(); bounds.len().saturating_sub(1)];
    let (Some(start), Some(end)) = (bounds.first(), bounds.last()) else {
        return Ok(out);
    };
    let code = c.currency.code();
    let mut conn = c.store.conn().await?;

    let mut sql = Sql::default();
    let b = sql.times(bounds.to_vec());
    let s = sql.time(*start);
    let e = sql.time(*end);
    let f = c.filters.facts(&mut sql, "f");
    let text = format!(
        "SELECT width_bucket(f.paid_at, {b}), f.provider, f.method, sum(f.amount_minor)::bigint, \
           sum(f.amount_minor - f.refunded_minor)::bigint, count(*)::bigint \
         FROM analytics_payments f WHERE f.paid_at >= {s} AND f.paid_at < {e} \
           AND NOT f.stars AND f.provider <> 'balance' AND {f} GROUP BY 1, 2, 3"
    );
    let paid: Vec<PayRow> = rows(&mut conn, &sql, &text).await?;
    for (bucket, provider, method, gross, net, count) in paid {
        let Some(sheet) = slot(&mut out, bucket) else {
            continue;
        };
        sheet.revenue += num(net);
        let fee = inputs
            .fees
            .get(&provider)
            .and_then(|fees| fees.get(c.currency).of(&method));
        match fee {
            Some(fee) => {
                let charged = num(fee.charged(gross, count));
                sheet.add(Cost::Fees, charged);
                match sheet.fees.iter_mut().find(|(p, _)| *p == provider) {
                    Some((_, sum)) => *sum += charged,
                    None => sheet.fees.push((provider, charged)),
                }
            }
            None => {
                let known = provider != providers::MANUAL
                    && c.titles.iter().any(|t| t.provider == provider);
                if known && !sheet.unpriced.contains(&provider) {
                    sheet.unpriced.push(provider);
                }
            }
        }
    }

    let entries: Vec<(i32, String, i64)> = sqlx::query_as(
        "SELECT width_bucket(b.created_at, $1), b.kind, sum(b.delta_minor)::bigint FROM balance_entries b \
         WHERE b.created_at >= $2 AND b.created_at < $3 AND b.currency = $4 \
           AND (b.kind IN ('topup_bonus', 'topup_bonus_reversal', 'email_bonus', 'channel_bonus', 'telegram_bonus', \
               'referral_welcome', 'referral_welcome_reversal') \
             OR (b.kind IN ('contest', 'roulette') AND b.delta_minor > 0)) GROUP BY 1, 2",
    )
    .bind(bounds)
    .bind(start)
    .bind(end)
    .bind(code)
    .fetch_all(conn.conn())
    .await?;
    for (bucket, kind, sum) in entries {
        if let (Some(sheet), Some(cost)) = (slot(&mut out, bucket), Cost::of_entry(&kind)) {
            sheet.add(cost, num(sum));
        }
    }

    let credits: Vec<(i32, i64)> = sqlx::query_as(
        "SELECT width_bucket(r.credited_at, $1), sum(r.amount_minor - r.reversed_minor)::bigint \
         FROM referral_credits r \
         WHERE r.credited_at >= $2 AND r.credited_at < $3 AND r.currency = $4 GROUP BY 1",
    )
    .bind(bounds)
    .bind(start)
    .bind(end)
    .bind(code)
    .fetch_all(conn.conn())
    .await?;
    for (bucket, sum) in credits {
        if let Some(sheet) = slot(&mut out, bucket) {
            sheet.add(Cost::Referral, num(sum));
        }
    }

    if inputs.finance {
        let other: Vec<(i32, i64)> = sqlx::query_as(
            "SELECT width_bucket(p.paid_at, $1), sum(p.panel_minor)::bigint \
             FROM server_finance_payments p \
             WHERE p.paid_at >= $2 AND p.paid_at < $3 AND p.panel_currency = $4 \
               AND p.panel_minor IS NOT NULL GROUP BY 1",
        )
        .bind(bounds)
        .bind(start)
        .bind(end)
        .bind(code)
        .fetch_all(conn.conn())
        .await?;
        for (bucket, sum) in other {
            if let Some(sheet) = slot(&mut out, bucket) {
                sheet.add(Cost::Other, num(sum));
            }
        }
    }

    for (at, minor) in spend::events(&mut conn, *start, *end, c.range.offset, c.currency).await? {
        let after = bounds.partition_point(|b| *b <= at);
        if let Some(sheet) = slot(&mut out, i32::try_from(after).unwrap_or(0)) {
            sheet.add(Cost::Ads, num(minor));
        }
    }

    for payment in inputs.hosting.unwrap_or_default() {
        let after = bounds.partition_point(|b| *b <= payment.at);
        if after < bounds.len()
            && let Some(sheet) = slot(&mut out, i32::try_from(after).unwrap_or(0))
        {
            sheet.add(Cost::Hosting, num(payment.amount_minor));
        }
    }
    Ok(out)
}

fn year(c: &Ctx<'_>) -> Option<(Vec<DateTime<Utc>>, Vec<NaiveDate>)> {
    let last = c.range.dates.to.with_day(1)?;
    let dates = Dates {
        from: last.checked_sub_months(Months::new(MONTHS - 1))?,
        to: month_end(last)?,
    };
    Some((
        bounds_of(dates, Step::Month, c.range.offset),
        starts(dates, Step::Month),
    ))
}

fn line(
    label: String,
    now: Option<f64>,
    before: Option<Option<f64>>,
    revenue: f64,
    children: Vec<Row>,
) -> Row {
    let mut cells = vec![now, now.and_then(|v| share(v.abs(), revenue))];
    if let Some(value) = before {
        cells.push(value);
    }
    Row {
        label,
        sub: None,
        cells,
        list: None,
        children,
    }
}

fn unpriced_note(c: &Ctx<'_>, sheet: &Sheet) -> Option<String> {
    if sheet.unpriced.is_empty() {
        return None;
    }
    let mut names: Vec<String> = sheet
        .unpriced
        .iter()
        .map(|p| labels::provider(&c.titles, p))
        .collect();
    names.sort();
    Some(format!(
        "Комиссия не указана и не вычтена: {}.",
        names.join(", ")
    ))
}

pub struct Profit {
    pub metrics: Vec<Metric>,
}

pub async fn build(c: &Ctx<'_>, inputs: &Inputs<'_>) -> StoreResult<Profit> {
    let current = [c.range.start(), c.range.end()];
    let before = async {
        match c.range.prev_window() {
            Some((s, e)) if s < e => Ok(sheets(c, inputs, &[s, e]).await?.pop()),
            Some(_) => Ok(Some(Sheet::default())),
            None => StoreResult::Ok(None),
        }
    };
    let monthly = async {
        match year(c) {
            Some((bounds, months)) => Ok(months
                .into_iter()
                .zip(sheets(c, inputs, &bounds).await?)
                .collect::<Vec<_>>()),
            None => StoreResult::Ok(Vec::new()),
        }
    };
    let (mut now, prev, monthly) = tokio::try_join!(sheets(c, inputs, &current), before, monthly)?;
    let now = now.pop().unwrap_or_default();

    let no_hosting = inputs.hosting.is_none();
    let mut table = vec![line(
        "Выручка".into(),
        Some(now.revenue),
        prev.as_ref().map(|p| Some(p.revenue)),
        now.revenue,
        Vec::new(),
    )];
    for cost in Cost::ALL {
        let was = prev.as_ref().map(|p| p.cost(cost));
        let listed = match cost {
            Cost::Other => inputs.finance,
            _ => cost.always() || now.cost(cost) != 0.0 || was.is_some_and(|w| w != 0.0),
        };
        if !listed {
            continue;
        }
        let hidden = cost == Cost::Hosting && no_hosting;
        let shown = |v: f64| (!hidden).then_some(if v == 0.0 { 0.0 } else { -v });
        let children = if cost == Cost::Fees {
            let mut parts = now.fees.clone();
            if let Some(p) = &prev {
                for (provider, _) in &p.fees {
                    if !parts.iter().any(|(x, _)| x == provider) {
                        parts.push((provider.clone(), 0.0));
                    }
                }
            }
            parts.sort_by(|a, b| b.1.total_cmp(&a.1));
            parts
                .into_iter()
                .map(|(provider, sum)| {
                    let was = prev.as_ref().map(|p| {
                        shown(
                            p.fees
                                .iter()
                                .find(|(x, _)| *x == provider)
                                .map_or(0.0, |(_, v)| *v),
                        )
                    });
                    line(
                        labels::provider(&c.titles, &provider),
                        shown(sum),
                        was,
                        now.revenue,
                        Vec::new(),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        table.push(line(
            cost.title().into(),
            shown(now.cost(cost)),
            was.map(shown),
            now.revenue,
            children,
        ));
    }
    let mut total = vec![Some(now.profit()), share(now.profit(), now.revenue)];
    let mut columns = vec![
        Column::new("Сумма", Unit::Money),
        Column::new("От выручки", Unit::Percent),
    ];
    if let Some(p) = &prev {
        columns.push(Column::new("Прошлый период", Unit::Money));
        total.push(Some(p.profit()));
    }
    let mut total = Row::total(total);
    total.label = "Прибыль".into();

    let mut notes = Vec::new();
    if let Some(s) = share(now.profit(), now.revenue) {
        notes.push(format!("{} выручки", pct_text(s)));
    }
    if no_hosting {
        notes.push("без хостинга: Remnawave не отвечает".into());
    }
    if !c.filters.active().is_empty() {
        notes.push("расходы — без фильтра".into());
    }
    let profit = Metric::new("margin", "Прибыль", Unit::Money, Some(now.profit()))
        .prev(prev.as_ref().map(Sheet::profit))
        .note_opt((!notes.is_empty()).then(|| notes.join(" · ")))
        .hint(
            "Выручка за вычетом комиссий платёжек, серверов, рекламы, рефералов, призов и бонусов",
        )
        .detail(
            Detail::table(columns, table)
                .total(total)
                .footnote(unpriced_note(c, &now)),
        );

    let first = monthly.iter().position(|(_, s)| !s.empty());
    let known: Vec<&(NaiveDate, Sheet)> = monthly
        .iter()
        .skip(first.unwrap_or(monthly.len()))
        .collect();
    let cells = |revenue: f64, spent: f64| {
        let left = revenue - spent;
        vec![
            Some(revenue),
            Some(if spent == 0.0 { 0.0 } else { -spent }),
            Some(left),
            share(left, revenue),
        ]
    };
    let sum_revenue: f64 = known.iter().map(|(_, s)| s.revenue).sum();
    let sum_spent: f64 = known.iter().map(|(_, s)| s.spent()).sum();
    let this_month = c.range.today.with_day(1);
    let months = Metric::new(
        "profit_months",
        "Прибыль по месяцам",
        Unit::Money,
        Some(sum_revenue - sum_spent),
    )
    .note("за 12 месяцев")
    .sub()
    .detail(
        Detail::table(
            vec![
                Column::new("Выручка", Unit::Money),
                Column::new("Расходы", Unit::Money),
                Column::new("Прибыль", Unit::Money),
                Column::new("От выручки", Unit::Percent),
            ],
            known
                .iter()
                .rev()
                .map(|(month, s)| Row {
                    label: labels::month_title(*month),
                    sub: (Some(*month) == this_month).then(|| "ещё идёт".to_string()),
                    cells: cells(s.revenue, s.spent()),
                    list: None,
                    children: Vec::new(),
                })
                .collect(),
        )
        .total(Row::total(cells(sum_revenue, sum_spent))),
    );
    Ok(Profit {
        metrics: vec![profit, months],
    })
}
