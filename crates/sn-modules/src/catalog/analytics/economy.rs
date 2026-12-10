use super::metric::{Column, Detail, Group, Metric, Row, Unit, column_sum, num, ratio, share};
use super::nodes::{
    UNREACHABLE, clients_by_node, clients_metric, down_metric, downtime, online_metric, outages,
    peaks, row,
};
use super::profit;
use super::query::{Sql, grid};
use super::tab::Ctx;
use crate::catalog::server_finance;
use crate::context::{BillingNode, CoreApi, HostingPayment, NodeOnline, NodeTraffic};
use sn_domain::format::plural_ru;
use sn_domain::module::ModuleId;
use sn_store::StoreResult;
use uuid::Uuid;

const TB: f64 = 1_000_000_000_000.0;
const MONTH_SECONDS: f64 = 30.4375 * 86_400.0;

struct OtherCosts {
    spent: server_finance::store::Spent,
    by_title: Vec<(String, i64, i64)>,
}

async fn other_costs(c: &Ctx<'_>) -> StoreResult<OtherCosts> {
    let mut conn = c.store.conn().await?;
    let (start, end, code) = (c.range.start(), c.range.end(), c.currency.code());
    Ok(OtherCosts {
        spent: server_finance::store::spent_between(&mut conn, start, end, code).await?,
        by_title: server_finance::store::spent_by_title(&mut conn, start, end, code).await?,
    })
}

fn other_metric(other: &OtherCosts) -> Metric {
    let count = other.spent.count;
    let mut note = format!(
        "{count} {}",
        plural_ru(count.unsigned_abs(), "оплата", "оплаты", "оплат")
    );
    if other.spent.unconverted > 0 {
        note.push_str(&format!(", без курса: {}", other.spent.unconverted));
    }
    Metric::new(
        "other_costs",
        "Прочие расходы",
        Unit::Money,
        Some(num(other.spent.minor)),
    )
    .note(note)
    .hint("Оплаты прочих расходов из «Инфраструктура → Оплата серверов»: домены, лицензии, сервер панели. Суммы в другой валюте пересчитаны по курсу на день оплаты")
    .detail(Detail::table(
        vec![
            Column::new("Сумма", Unit::Money),
            Column::new("Оплат", Unit::Count),
        ],
        other
            .by_title
            .iter()
            .map(|(title, sum, n)| row(title.clone(), None, vec![Some(num(*sum)), Some(num(*n))]))
            .collect(),
        )
        .summed(),
    )
}

fn node_costs_metric(
    c: &Ctx<'_>,
    billing: &Result<Vec<BillingNode>, crate::error::ModuleError>,
    traffic: &Result<Vec<NodeTraffic>, crate::error::ModuleError>,
    by_node: &[(Option<Uuid>, i64)],
) -> Metric {
    let title = "Себестоимость по нодам";
    let Ok(billing) = billing else {
        return Metric::new("node_costs", title, Unit::Money, None)
            .note(UNREACHABLE)
            .detail(Detail::None);
    };
    let code = c.currency.code();
    let share_of_month =
        ((c.range.end() - c.range.start()).num_seconds().max(0) as f64) / MONTH_SECONDS;
    let traffic = traffic.as_ref().ok();
    let mut rows = Vec::new();
    let (mut cost_sum, mut bytes_sum, mut clients_sum) = (0.0, 0.0, 0.0);
    for node in billing {
        let bytes =
            traffic.and_then(|t| t.iter().find(|n| n.name == node.name).map(|n| num(n.bytes)));
        let clients = node
            .node_uuid
            .and_then(|u| by_node.iter().find(|(id, _)| *id == Some(u)))
            .map(|(_, n)| num(*n));
        let cost = node
            .monthly_minor
            .map(|m| (num(m) * share_of_month).round());
        let per_tb = match (cost, bytes) {
            (Some(cost), Some(bytes)) if bytes > 0.0 => Some((cost / (bytes / TB)).round()),
            _ => None,
        };
        let per_client = cost.and_then(|cost| clients.and_then(|n| ratio(cost, n)));
        if let Some(cost) = cost {
            cost_sum += cost;
            bytes_sum += bytes.unwrap_or(0.0);
            clients_sum += clients.unwrap_or(0.0);
        }
        let sub = match node.monthly_minor {
            Some(m) => format!(
                "{} · {} в месяц",
                node.provider,
                server_finance::amount_text(m, code)
            ),
            None => format!("{} · цена не задана", node.provider),
        };
        rows.push(row(
            node.name.clone(),
            Some(sub),
            vec![cost, bytes, per_tb, clients, per_client],
        ));
    }
    let average =
        (bytes_sum > 0.0 && cost_sum > 0.0).then(|| (cost_sum / (bytes_sum / TB)).round());
    let per_client = ratio(cost_sum, clients_sum);
    let total = Row::total(vec![
        column_sum(&rows, 0),
        column_sum(&rows, 1),
        average,
        column_sum(&rows, 3),
        per_client.filter(|_| cost_sum > 0.0),
    ]);
    Metric::new("node_costs", title, Unit::Money, average)
        .note_opt(Some(match per_client {
            Some(value) => format!(
                "за 1 ТБ в среднем; на клиента — {}",
                server_finance::amount_text(value as i64, code)
            ),
            None => "за 1 ТБ в среднем".to_string(),
        }))
        .hint("Цена ноды из «Инфраструктура → Оплата серверов», за дни периода; трафик — из Remnawave")
        .detail(Detail::table(
            vec![
                Column::new("Расход", Unit::Money),
                Column::new("Трафик", Unit::Bytes),
                Column::new("За 1 ТБ", Unit::Money),
                Column::new("Клиентов", Unit::Count),
                Column::new("На клиента", Unit::Money),
            ],
            rows,
            )
            .total(total),
        )
}

async fn paying_clients(c: &Ctx<'_>) -> StoreResult<f64> {
    let mut sql = Sql::default();
    let s = sql.time(c.range.start());
    let e = sql.time(c.range.end());
    let f = c.filters.spans(&mut sql, "sp");
    let text = format!(
        "SELECT 0, count(DISTINCT sp.client_id)::float8 FROM analytics_spans sp \
         WHERE sp.starts_at < {e} AND sp.ends_at > {s} AND {f}"
    );
    let mut conn = c.store.conn().await?;
    Ok(grid(&mut conn, &sql, &text, 1)
        .await?
        .first()
        .map_or(0.0, |r| r.1[0]))
}

pub async fn build(c: &Ctx<'_>, core: &dyn CoreApi) -> StoreResult<Vec<Group>> {
    let (start, moment) = (c.range.start(), c.range.moment());
    let (peak, by_node, outages, paying) = tokio::try_join!(
        peaks(c),
        clients_by_node(c),
        outages(c, start, moment),
        paying_clients(c)
    )?;
    let down = downtime(&outages, start, moment);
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
        .detail(
            Detail::table(
                vec![
                    Column::new("Сумма", Unit::Money),
                    Column::new("Оплат", Unit::Count),
                ],
                by_provider
                    .into_iter()
                    .map(|(n, s, k)| row(n, None, vec![Some(s), Some(k)]))
                    .collect(),
            )
            .summed(),
        );
    let traffic_sum: Option<f64> = traffic
        .as_ref()
        .ok()
        .map(|t| t.iter().map(|n| num(n.bytes)).sum());
    let traffic_metric = Metric::new("node_traffic", "Трафик по нодам", Unit::Bytes, traffic_sum)
        .note_opt(traffic.is_err().then(|| UNREACHABLE.to_string()))
        .detail(
            Detail::table(
                vec![
                    Column::new("Трафик", Unit::Bytes),
                    Column::new("Доля", Unit::Percent),
                ],
                traffic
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
            )
            .total(Row::total(vec![
                traffic_sum,
                traffic_sum.and_then(|sum| share(sum, sum)),
            ])),
        );
    let online_metric = online_metric(c, &online, &peak).await?;
    let clients_nodes = clients_metric(&by_node, &online, &peak);
    let down_metric = down_metric(&down);
    let per_client = hosting_sum.and_then(|h| ratio(h, paying));
    let per_tb = match (hosting_sum, traffic_sum) {
        (Some(h), Some(t)) if t > 0.0 => Some((h / (t / TB)).round()),
        _ => None,
    };
    let finance = core.module_enabled(ModuleId::ServerFinance);
    let other = if finance {
        Some(other_costs(c).await?)
    } else {
        None
    };
    let profit = profit::build(
        c,
        &profit::Inputs {
            fees: core.payment_fees(),
            hosting: hosting.as_deref().ok(),
            finance,
        },
    )
    .await?;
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
    let mut money = vec![hosting_metric];
    if let Some(other) = &other {
        money.push(other_metric(other));
    }
    money.extend([cost_client, cost_tb]);
    money.extend(profit.metrics);
    let mut nodes = vec![online_metric, traffic_metric, clients_nodes, down_metric];
    if finance {
        let billing = core.billing_nodes().await;
        nodes.push(node_costs_metric(c, &billing, &traffic, &by_node));
    }
    Ok(vec![
        Group::new(None, money),
        Group::new(Some("Ноды"), nodes),
    ])
}
