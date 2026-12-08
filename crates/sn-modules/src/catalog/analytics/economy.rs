use super::metric::{Column, Detail, Group, Metric, Unit, num, ratio, share};
use super::nodes::{
    UNREACHABLE, clients_by_node, clients_metric, down_metric, downtime, online_metric, outages,
    peaks, row,
};
use super::query::{Sql, grid};
use super::tab::Ctx;
use crate::context::{CoreApi, HostingPayment, NodeOnline, NodeTraffic};
use sn_store::StoreResult;

const TB: f64 = 1_000_000_000_000.0;

struct MoneySide {
    net: f64,
    referral: f64,
    prizes: f64,
    paying: f64,
    bonuses: f64,
    email_bonuses: f64,
    channel_bonuses: f64,
    telegram_bonuses: f64,
}

async fn money_side(c: &Ctx<'_>) -> StoreResult<MoneySide> {
    let mut sql = Sql::default();
    let s = sql.time(c.range.start());
    let e = sql.time(c.range.end());
    let cur = sql.text(c.currency.code());
    let f = c.filters.facts(&mut sql, "f");
    let fs = c.filters.spans(&mut sql, "sp");
    let text = format!(
        "SELECT 0, \
           (SELECT COALESCE(sum(f.amount_minor - f.refunded_minor), 0) FROM analytics_payments f \
              WHERE f.paid_at >= {s} AND f.paid_at < {e} AND NOT f.stars AND f.provider <> 'balance' AND {f})::float8, \
           (SELECT COALESCE(sum(r.amount_minor - r.reversed_minor), 0) FROM referral_credits r \
              WHERE r.credited_at >= {s} AND r.credited_at < {e} AND r.currency = {cur})::float8, \
           (SELECT COALESCE(sum(b.delta_minor), 0) FROM balance_entries b WHERE b.kind IN ('contest', 'roulette') \
              AND b.delta_minor > 0 AND b.currency = {cur} AND b.created_at >= {s} AND b.created_at < {e})::float8, \
           (SELECT count(DISTINCT sp.client_id) FROM analytics_spans sp \
              WHERE sp.starts_at < {e} AND sp.ends_at > {s} AND {fs})::float8, \
           (SELECT COALESCE(sum(b.delta_minor), 0) FROM balance_entries b \
              WHERE b.kind IN ('topup_bonus', 'topup_bonus_reversal') \
              AND b.currency = {cur} AND b.created_at >= {s} AND b.created_at < {e})::float8, \
           (SELECT COALESCE(sum(b.delta_minor), 0) FROM balance_entries b WHERE b.kind = 'email_bonus' \
              AND b.currency = {cur} AND b.created_at >= {s} AND b.created_at < {e})::float8, \
           (SELECT COALESCE(sum(b.delta_minor), 0) FROM balance_entries b WHERE b.kind = 'channel_bonus' \
              AND b.currency = {cur} AND b.created_at >= {s} AND b.created_at < {e})::float8, \
           (SELECT COALESCE(sum(b.delta_minor), 0) FROM balance_entries b WHERE b.kind = 'telegram_bonus' \
              AND b.currency = {cur} AND b.created_at >= {s} AND b.created_at < {e})::float8"
    );
    let mut conn = c.store.conn().await?;
    let r = grid(&mut conn, &sql, &text, 8).await?;
    let v = r
        .first()
        .map(|r| r.1.clone())
        .unwrap_or_else(|| vec![0.0; 8]);
    Ok(MoneySide {
        net: v[0],
        referral: v[1],
        prizes: v[2],
        paying: v[3],
        bonuses: v[4],
        email_bonuses: v[5],
        channel_bonuses: v[6],
        telegram_bonuses: v[7],
    })
}

pub async fn build(c: &Ctx<'_>, core: &dyn CoreApi) -> StoreResult<Vec<Group>> {
    let (start, moment) = (c.range.start(), c.range.moment());
    let (peak, by_node, outages, side) = tokio::try_join!(
        peaks(c),
        clients_by_node(c),
        outages(c, start, moment),
        money_side(c)
    )?;
    let down = downtime(&outages, start, moment);
    let MoneySide {
        net,
        referral,
        prizes,
        paying,
        bonuses,
        email_bonuses,
        channel_bonuses,
        telegram_bonuses,
    } = side;
    let online: Result<Vec<NodeOnline>, _> = core.nodes_online().await;
    let traffic: Result<Vec<NodeTraffic>, _> = core
        .nodes_traffic(c.range.dates.from, c.range.dates.to)
        .await;
    let hosting: Result<Vec<HostingPayment>, _> = core.hosting_payments().await;
    let end = c.range.end();
    let paid_hosting: Option<Vec<HostingPayment>> = hosting.as_ref().ok().map(|h| {
        h.iter()
            .filter(|p| p.at >= start && p.at < end)
            .cloned()
            .collect()
    });
    let hosting_sum: Option<f64> = paid_hosting
        .as_ref()
        .map(|h| h.iter().map(|p| num(p.amount_minor)).sum());
    let mut by_provider: Vec<(String, f64, f64)> = Vec::new();
    for p in paid_hosting.iter().flatten() {
        match by_provider.iter_mut().find(|x| x.0 == p.provider) {
            Some(x) => {
                x.1 += num(p.amount_minor);
                x.2 += 1.0;
            }
            None => by_provider.push((p.provider.clone(), num(p.amount_minor), 1.0)),
        }
    }
    by_provider.sort_by(|a, b| b.1.total_cmp(&a.1));
    let hosting_metric = Metric::new("hosting", "Оплата хостинга", Unit::Money, hosting_sum)
        .hint("Записи из «Инфраструктура → Оплата»")
        .note_opt(hosting.is_err().then(|| UNREACHABLE.to_string()))
        .detail(Detail::Table {
            columns: vec![
                Column::new("Сумма", Unit::Money),
                Column::new("Оплат", Unit::Count),
            ],
            rows: by_provider
                .into_iter()
                .map(|(n, s, k)| row(n, None, vec![Some(s), Some(k)]))
                .collect(),
            note: None,
        });
    let traffic_sum: Option<f64> = traffic
        .as_ref()
        .ok()
        .map(|t| t.iter().map(|n| num(n.bytes)).sum());
    let traffic_metric = Metric::new("node_traffic", "Трафик по нодам", Unit::Bytes, traffic_sum)
        .note_opt(traffic.is_err().then(|| UNREACHABLE.to_string()))
        .detail(Detail::Table {
            columns: vec![
                Column::new("Трафик", Unit::Bytes),
                Column::new("Доля", Unit::Percent),
            ],
            rows: traffic
                .as_ref()
                .map(|t| {
                    t.iter()
                        .map(|n| {
                            row(
                                n.name.clone(),
                                None,
                                vec![
                                    Some(num(n.bytes)),
                                    share(num(n.bytes), traffic_sum.unwrap_or(0.0)),
                                ],
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
            note: None,
        });
    let online_metric = online_metric(c, &online, &peak).await?;
    let clients_nodes = clients_metric(&by_node, &online, &peak);
    let down_metric = down_metric(&down);
    let per_client = hosting_sum.and_then(|h| ratio(h, paying));
    let per_tb = match (hosting_sum, traffic_sum) {
        (Some(h), Some(t)) if t > 0.0 => Some((h / (t / TB)).round()),
        _ => None,
    };
    let margin = net
        - hosting_sum.unwrap_or(0.0)
        - referral
        - prizes
        - bonuses
        - email_bonuses
        - channel_bonuses
        - telegram_bonuses;
    let mut margin_rows = vec![
        row("Выручка без возвратов".into(), None, vec![Some(net)]),
        row("Хостинг".into(), None, vec![hosting_sum.map(|h| -h)]),
        row("Начислено рефералам".into(), None, vec![Some(-referral)]),
        row("Денежные призы".into(), None, vec![Some(-prizes)]),
    ];
    if bonuses != 0.0 {
        margin_rows.push(row(
            "Бонусы за пополнения".into(),
            None,
            vec![Some(-bonuses)],
        ));
    }
    if email_bonuses != 0.0 {
        margin_rows.push(row(
            "Бонусы за привязку почты".into(),
            None,
            vec![Some(-email_bonuses)],
        ));
    }
    if channel_bonuses != 0.0 {
        margin_rows.push(row(
            "Бонусы за подписку на канал".into(),
            None,
            vec![Some(-channel_bonuses)],
        ));
    }
    if telegram_bonuses != 0.0 {
        margin_rows.push(row(
            "Бонусы за привязку Telegram".into(),
            None,
            vec![Some(-telegram_bonuses)],
        ));
    }
    margin_rows.push(row("Маржа".into(), None, vec![Some(margin)]));
    let cost_client = Metric::new(
        "cost_client",
        "Хостинг на платящего",
        Unit::Money,
        per_client,
    )
    .note(format!("{} платящих", paying as i64))
    .detail(Detail::None);
    let cost_tb =
        Metric::new("cost_tb", "Хостинг на 1 ТБ трафика", Unit::Money, per_tb).detail(Detail::None);
    let margin_metric = Metric::new("margin", "Маржа", Unit::Money, Some(margin))
        .note_opt(share(margin, net).map(|s| format!("{} выручки", super::metric::pct_text(s))))
        .hint("Без комиссий платёжек: панель их не знает")
        .detail(Detail::Table {
            columns: vec![Column::new("Сумма", Unit::Money)],
            rows: margin_rows,
            note: None,
        });
    Ok(vec![
        Group::new(
            None,
            vec![hosting_metric, cost_client, cost_tb, margin_metric],
        ),
        Group::new(
            Some("Ноды"),
            vec![online_metric, traffic_metric, clients_nodes, down_metric],
        ),
    ])
}
