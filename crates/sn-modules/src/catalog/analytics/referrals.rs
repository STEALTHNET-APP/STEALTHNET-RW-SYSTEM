use super::ads::Ads;
use super::labels::count;
use super::lists::{NAME, NAME_JOIN};
use super::metric::{Column, Detail, ListRef, Metric, Row, Unit, num, ratio};
use super::query::{CLIENT_DIMS, Sql, rows};
use super::tab::Ctx;
use crate::catalog::referral::terms::{self, Model};
use chrono::{DateTime, Utc};
use sn_store::StoreResult;

pub const INVITED_SET: &str = "invited";
pub const SHOWN: i64 = 100;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Sums {
    invited: i64,
    paid: i64,
    brought: i64,
    given: i64,
    days: i64,
}

type Found = (Option<i64>, Option<String>, i64, i64, i64, i64, i64, i64);

struct Referrers {
    top: Vec<(i64, String, Sums)>,
    total: Sums,
    people: i64,
}

async fn referrers(c: &Ctx<'_>) -> StoreResult<Referrers> {
    let mut sql = Sql::default();
    let s = sql.time(c.range.start());
    let e = sql.time(c.range.end());
    let cur = sql.text(c.currency.code());
    let f = c.filters.source_cond(&mut sql, "ac");
    let limit = sql.int(SHOWN + 1);
    let text = format!(
        "WITH cohort AS MATERIALIZED ( \
           SELECT ac.client_id, l.referrer_id, ac.first_paid_at FROM analytics_clients ac \
           JOIN referral_links l ON l.client_id = ac.client_id \
           WHERE ac.created_at >= {s} AND ac.created_at < {e} AND NOT ac.deleted AND {f}), \
         money AS ( \
           SELECT p.client_id, sum(p.amount_minor - p.refunded_minor) AS sum \
           FROM cohort JOIN analytics_payments p USING (client_id) \
           WHERE NOT p.stars AND p.provider <> 'balance' GROUP BY p.client_id), \
         given AS ( \
           SELECT g.client_id, sum(g.sum) AS sum FROM ( \
             SELECT r.referral_id AS client_id, r.amount_minor - r.reversed_minor AS sum FROM referral_credits r \
             WHERE r.credited_at IS NOT NULL AND r.currency = {cur} \
             UNION ALL SELECT r.referral_id, r.amount_minor FROM legacy_referral_credits r \
             WHERE r.referral_id IS NOT NULL AND r.currency = {cur}) g \
           WHERE g.client_id IN (SELECT client_id FROM cohort) GROUP BY g.client_id), \
         gifts AS ( \
           SELECT r.referral_id AS client_id, sum(r.days) AS days FROM referral_rewards r \
           WHERE r.status = 'issued' AND NOT r.for_friend GROUP BY r.referral_id), \
         x AS ( \
           SELECT c.referrer_id AS client_id, count(*) AS invited, count(c.first_paid_at) AS paid, \
             COALESCE(sum(m.sum), 0) AS brought, COALESCE(sum(g.sum), 0) AS given, \
             COALESCE(sum(d.days), 0) AS days, count(DISTINCT c.referrer_id) AS people \
           FROM cohort c LEFT JOIN money m USING (client_id) LEFT JOIN given g USING (client_id) \
             LEFT JOIN gifts d USING (client_id) \
           GROUP BY GROUPING SETS ((c.referrer_id), ()) \
           ORDER BY grouping(c.referrer_id) DESC, brought DESC, paid DESC, invited DESC, 1 LIMIT {limit}) \
         SELECT x.client_id, CASE WHEN x.client_id IS NOT NULL THEN {NAME} END, x.invited::bigint, x.paid::bigint, \
           x.brought::bigint, x.given::bigint, x.days::bigint, x.people::bigint \
         FROM x {NAME_JOIN} \
         ORDER BY x.client_id IS NULL DESC, x.brought DESC, x.paid DESC, x.invited DESC, x.client_id"
    );
    let mut conn = c.store.conn().await?;
    let found: Vec<Found> = rows(&mut conn, &sql, &text).await?;
    let mut out = Referrers {
        top: Vec::new(),
        total: Sums::default(),
        people: 0,
    };
    for (client, name, invited, paid, brought, given, days, people) in found {
        let sums = Sums {
            invited,
            paid,
            brought,
            given,
            days,
        };
        match client {
            Some(id) => out.top.push((id, name.unwrap_or_default(), sums)),
            None => {
                out.total = sums;
                out.people = people;
            }
        }
    }
    Ok(out)
}

async fn invited(c: &Ctx<'_>, start: DateTime<Utc>, end: DateTime<Utc>) -> StoreResult<i64> {
    let mut sql = Sql::default();
    let s = sql.time(start);
    let e = sql.time(end);
    let f = c.filters.source_cond(&mut sql, "ac");
    let text = format!(
        "SELECT count(*)::bigint FROM analytics_clients ac JOIN referral_links l ON l.client_id = ac.client_id \
         WHERE ac.created_at >= {s} AND ac.created_at < {e} AND NOT ac.deleted AND {f}"
    );
    let mut conn = c.store.conn().await?;
    let found: Vec<(i64,)> = rows(&mut conn, &sql, &text).await?;
    Ok(found.first().map_or(0, |r| r.0))
}

#[derive(Debug, Clone, Copy)]
struct Shape {
    percent: bool,
    gift: bool,
}

fn columns(shape: Shape) -> Vec<Column> {
    let mut out = vec![
        Column::new("Пригласили", Unit::Count),
        Column::new("Оплатили", Unit::Count).share_of(0),
        Column::new("Принесли", Unit::Money),
    ];
    if shape.percent {
        out.extend([
            Column::new("Начислено", Unit::Money),
            Column::new("Осталось нам", Unit::Money),
        ]);
    }
    if shape.gift {
        out.push(Column::new("Подарено дней", Unit::Days));
    }
    out
}

fn cells(s: Sums, shape: Shape) -> Vec<Option<f64>> {
    let mut out = vec![
        Some(num(s.invited)),
        Some(num(s.paid)),
        Some(num(s.brought)),
    ];
    if shape.percent {
        out.extend([Some(num(s.given)), Some(num(s.brought - s.given))]);
    }
    if shape.gift {
        out.push(Some(num(s.days)));
    }
    out
}

fn people_note(shape: Shape, found: &Referrers) -> String {
    let mut out = String::from(
        "Клиенты, которые пришли за период по приглашению. «Принесли» — все их оплаты до сегодняшнего дня, без возвратов.",
    );
    if shape.percent {
        out.push_str(" «Начислено» — вознаграждение с этих оплат на всех уровнях.");
    }
    if shape.gift {
        out.push_str(" «Подарено дней» — дни, которые пригласившие получили за этих клиентов.");
    }
    if found.people > SHOWN {
        out.push_str(&format!(
            " Показаны первые {SHOWN} из {}, в «Итого» — все.",
            found.people
        ));
    }
    out
}

fn people_metric(c: &Ctx<'_>, found: &Referrers, shape: Shape, prev: Option<i64>) -> Metric {
    let (from, to) = (c.range.dates.from, c.range.dates.to);
    let rows = found
        .top
        .iter()
        .take(SHOWN as usize)
        .map(|(id, name, sums)| Row {
            label: name.clone(),
            sub: None,
            cells: cells(*sums, shape),
            list: Some(ListRef::clients(INVITED_SET).client(*id).dates(from, to)),
            children: Vec::new(),
        })
        .collect();
    Metric::new(
        "ref_people",
        "Кто приводит",
        Unit::Count,
        Some(num(found.total.invited)),
    )
    .prev(prev.map(num))
    .note(match found.people {
        0 => "никто никого не пригласил".to_string(),
        n => format!("пришли от {}", count(n, "клиента", "клиентов", "клиентов")),
    })
    .note_opt(c.filters.ignored(&CLIENT_DIMS))
    .detail(
        Detail::table(columns(shape), rows)
            .total(Row::total(cells(found.total, shape)))
            .footnote(Some(people_note(shape, found))),
    )
}

fn plain(label: &str, cells: Vec<Option<f64>>) -> Row {
    Row {
        label: label.into(),
        sub: None,
        cells,
        list: None,
        children: Vec::new(),
    }
}

fn cost_metric(found: &Referrers, shape: Shape, ads: &Ads) -> Metric {
    let s = found.total;
    let title = "Во что обходится клиент";
    if !shape.percent {
        let per_client = ratio(num(s.days), num(s.paid));
        return Metric::new("ref_cost", title, Unit::Days, per_client)
            .note("дней подарка на одного оплатившего")
            .detail(Detail::table(
                vec![
                    Column::new("Подарено дней", Unit::Days),
                    Column::new("Пришли", Unit::Count),
                    Column::new("Оплатили", Unit::Count).share_of(1),
                    Column::new("Дней на клиента", Unit::Days),
                    Column::new("Принесли", Unit::Money),
                ],
                vec![plain(
                    "По приглашению",
                    vec![
                        Some(num(s.days)),
                        Some(num(s.invited)),
                        Some(num(s.paid)),
                        per_client,
                        Some(num(s.brought)),
                    ],
                )],
            ));
    }
    let per_client = ratio(num(s.given), num(s.paid));
    let mut rows = vec![plain(
        "По приглашению",
        vec![
            Some(num(s.given)),
            Some(num(s.invited)),
            Some(num(s.paid)),
            per_client,
            Some(num(s.brought)),
        ],
    )];
    let bought = ads.bought();
    let ad_price = bought.per_paid();
    if bought.spend > 0 {
        rows.push(plain(
            "Из рекламы",
            vec![
                Some(num(bought.spend)),
                Some(num(bought.stat.registrations)),
                Some(num(bought.stat.paid)),
                ad_price,
                Some(num(bought.stat.revenue_all)),
            ],
        ));
    }
    let note = match (per_client, ad_price) {
        (None, _) => "приглашённые пока не платили",
        (Some(own), Some(ad)) if own < ad => "дешевле, чем из рекламы",
        (Some(own), Some(ad)) if own > ad => "дороже, чем из рекламы",
        (Some(_), Some(_)) => "столько же, сколько из рекламы",
        (Some(_), None) => "на одного оплатившего",
    };
    let mut text = String::from(
        "Цена клиента — потраченное, делённое на оплативших: для приглашённых это начисленное вознаграждение, для рекламы — расход из «Рекламы».",
    );
    if shape.gift {
        text.push_str(" Подаренные дни в эту цену не входят.");
    }
    Metric::new("ref_cost", title, Unit::Money, per_client)
        .note(note)
        .detail(
            Detail::table(
                vec![
                    Column::new("Потрачено", Unit::Money),
                    Column::new("Пришли", Unit::Count),
                    Column::new("Оплатили", Unit::Count).share_of(1),
                    Column::new("Цена клиента", Unit::Money),
                    Column::new("Принесли", Unit::Money),
                ],
                rows,
            )
            .footnote(Some(text)),
        )
}

pub async fn build(c: &Ctx<'_>, ads: &Ads) -> StoreResult<Vec<Metric>> {
    let prev = async {
        match c.range.prev_window() {
            Some((s, e)) => Ok(Some(invited(c, s, e).await?)),
            None => StoreResult::Ok(None),
        }
    };
    let (found, prev) = tokio::try_join!(referrers(c), prev)?;
    let model = {
        let mut conn = c.store.conn().await?;
        terms::current(&mut conn).await?.model
    };
    let shape = Shape {
        percent: model == Model::Percent || found.total.given > 0,
        gift: model == Model::Gift || found.total.days > 0,
    };
    Ok(vec![
        people_metric(c, &found, shape, prev),
        cost_metric(&found, shape, ads),
    ])
}
