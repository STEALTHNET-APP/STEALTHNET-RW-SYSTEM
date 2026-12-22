use super::labels;
use super::metric::{
    BRow, Bar, Breakdown, Column, Detail, Group, ListRef, Metric, Row, Unit, num, share,
};
use super::query::{CLIENT_DIMS, SUBSCRIPTION_DIMS, Sql, grid, rows};
use super::snapshots;
use super::tab::{Ctx, Series, Window, both, prev_points, prev_total};
use chrono::{DateTime, Duration, Utc};
use sn_store::StoreResult;

const GB: i64 = 1_073_741_824;

pub const DEVICES_SET: &str = "devices";
pub const DEVICES_FULL: &str = "full";

pub const DEVICES_FULL_COND: &str = "s.hwid_limit > 0 AND s.devices_count >= s.hwid_limit";

pub struct DeviceSlot {
    pub slice: &'static str,
    pub label: &'static str,
    pub title: &'static str,
    pub cond: &'static str,
}

pub const DEVICE_SLOTS: [DeviceSlot; 6] = [
    DeviceSlot {
        slice: "none",
        label: "Нет данных",
        title: "Нет данных об устройствах",
        cond: "COALESCE(s.devices_count, 0) <= 0",
    },
    DeviceSlot {
        slice: "1",
        label: "1 устройство",
        title: "Подключено 1 устройство",
        cond: "s.devices_count = 1",
    },
    DeviceSlot {
        slice: "2",
        label: "2",
        title: "Подключено 2 устройства",
        cond: "s.devices_count = 2",
    },
    DeviceSlot {
        slice: "3",
        label: "3",
        title: "Подключено 3 устройства",
        cond: "s.devices_count = 3",
    },
    DeviceSlot {
        slice: "4-5",
        label: "4–5",
        title: "Подключено 4–5 устройств",
        cond: "s.devices_count IN (4, 5)",
    },
    DeviceSlot {
        slice: "6",
        label: "6 и больше",
        title: "Подключено 6 и больше устройств",
        cond: "s.devices_count >= 6",
    },
];

type GroupRow = (i32, Option<String>, Option<String>, Option<String>, i64);

async fn reg_groups(c: &Ctx<'_>, w: &Window) -> StoreResult<Vec<GroupRow>> {
    let mut sql = Sql::default();
    let s = sql.time(w.start());
    let e = sql.time(w.end());
    let f = c.filters.source_cond(&mut sql, "ac");
    let text = format!(
        "SELECT GROUPING(ac.reg_channel, ac.login_kind, ac.source_type)::int, ac.reg_channel, ac.login_kind, \
           ac.source_type, count(*)::bigint FROM analytics_clients ac \
         WHERE ac.created_at >= {s} AND ac.created_at < {e} AND NOT ac.deleted AND {f} \
         GROUP BY GROUPING SETS ((ac.reg_channel), (ac.login_kind), (ac.source_type))"
    );
    let mut conn = c.store.conn().await?;
    rows(&mut conn, &sql, &text).await
}

fn reg_breakdowns(c: &Ctx<'_>, now: &[GroupRow], before: Option<&Vec<GroupRow>>) -> Vec<Breakdown> {
    let sets: [(i32, &'static str, &'static str); 3] = [
        (3, "channel", "Где"),
        (5, "login", "Вход"),
        (6, "source", "Источник"),
    ];
    sets.iter()
        .map(|(set, key, title)| {
            let pick = |rows: &[GroupRow]| -> Vec<(String, String, i64)> {
                let mut out: Vec<(String, String, i64)> = Vec::new();
                for (g, ch, login, src, n) in rows {
                    if g != set {
                        continue;
                    }
                    let (k, l) = match *key {
                        "channel" => {
                            let v = ch.clone().unwrap_or_default();
                            (v.clone(), labels::registration(&v).to_string())
                        }
                        "login" => {
                            let v = login.clone().unwrap_or_default();
                            (v.clone(), labels::login(&v).to_string())
                        }
                        _ => {
                            let v = src.clone().unwrap_or_default();
                            (v.clone(), labels::source_type(&v).to_string())
                        }
                    };
                    match out.iter_mut().find(|x| x.1 == l) {
                        Some(x) => x.2 += n,
                        None => out.push((k, l, *n)),
                    }
                }
                out.sort_by(|a, b| b.2.cmp(&a.2));
                out
            };
            let prev = before.map(|b| pick(b));
            let rows: Vec<BRow> = pick(now)
                .into_iter()
                .map(|(k, l, n)| BRow {
                    prev: prev
                        .as_ref()
                        .map(|p| p.iter().find(|x| x.1 == l).map_or(0.0, |x| num(x.2))),
                    list: Some(
                        ListRef::clients("registered")
                            .slice(format!("{key}:{k}"))
                            .dates(c.range.dates.from, c.range.dates.to),
                    ),
                    key: k,
                    label: l,
                    value: num(n),
                    count: None,
                })
                .collect();
            Breakdown::new(key, title, rows).summed(prev.map(|p| p.iter().map(|x| num(x.2)).sum()))
        })
        .collect()
}

pub struct Trials {
    pub total: f64,
    pub bought: f64,
    pub wait: Option<f64>,
    pub bars: [f64; 5],
}

type TrialRow = (f64, f64, Option<f64>, f64, f64, f64, f64, f64);

pub async fn trials(c: &Ctx<'_>, start: DateTime<Utc>, end: DateTime<Utc>) -> StoreResult<Trials> {
    let mut sql = Sql::default();
    let s = sql.time(start);
    let e = sql.time(end);
    let f = c.filters.client(&mut sql, "o.client_id");
    let day = 86_400;
    let text = format!(
        "SELECT count(*)::float8, count(x.w)::float8, percentile_cont(0.5) WITHIN GROUP (ORDER BY x.w), \
           count(*) FILTER (WHERE x.w < {day})::float8, \
           count(*) FILTER (WHERE x.w >= {day} AND x.w < {d4})::float8, \
           count(*) FILTER (WHERE x.w >= {d4} AND x.w < {d8})::float8, \
           count(*) FILTER (WHERE x.w >= {d8} AND x.w < {d31})::float8, \
           count(*) FILTER (WHERE x.w >= {d31})::float8 \
         FROM (SELECT floor(extract(epoch FROM b.at - o.paid_at))::bigint AS w \
           FROM orders o \
           LEFT JOIN LATERAL (SELECT min(sp.paid_at) AS at FROM analytics_spans sp \
             WHERE sp.client_id = o.client_id AND sp.paid_at >= o.paid_at) b ON true \
           WHERE o.kind = 'trial' AND o.status IN ('paid', 'fulfilled', 'review') \
             AND o.paid_at >= {s} AND o.paid_at < {e} AND {f}) x",
        d4 = 4 * day,
        d8 = 8 * day,
        d31 = 31 * day
    );
    let mut conn = c.store.conn().await?;
    let found: Vec<TrialRow> = rows(&mut conn, &sql, &text).await?;
    let (total, bought, wait, a, b, d, g, h) = found
        .into_iter()
        .next()
        .unwrap_or((0.0, 0.0, None, 0.0, 0.0, 0.0, 0.0, 0.0));
    Ok(Trials {
        total,
        bought,
        wait,
        bars: [a, b, d, g, h],
    })
}

pub fn median(values: &[i64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut v = values.to_vec();
    v.sort_unstable();
    let mid = v.len() / 2;
    Some(if v.len().is_multiple_of(2) {
        (num(v[mid - 1]) + num(v[mid])) / 2.0
    } else {
        num(v[mid])
    })
}

fn wait_bars(counts: &[f64; 5]) -> Vec<Bar> {
    ["В тот же день", "1–3 дня", "4–7 дней", "8–30 дней", "Позже"]
        .iter()
        .zip(counts)
        .map(|(label, value)| Bar {
            label: (*label).into(),
            value: *value,
            list: None,
        })
        .collect()
}

type SubRow = (
    String,
    Option<i64>,
    Option<i32>,
    Option<i32>,
    Option<i64>,
    Option<i64>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
    i64,
);

async fn active_subs(c: &Ctx<'_>) -> StoreResult<Vec<SubRow>> {
    let mut sql = Sql::default();
    let now = sql.time(c.range.now);
    let t = c.filters.tariff_cond(&mut sql, "s.tariff_id");
    let f = c.filters.client(&mut sql, "s.client_id");
    let text = format!(
        "SELECT s.kind, s.tariff_id, s.devices_count, s.hwid_limit, s.traffic_used_bytes, s.traffic_limit_bytes, \
           s.first_connected_at, s.online_at, s.client_id \
         FROM subscriptions s \
         WHERE s.ended_at IS NULL AND COALESCE(s.status, 'active') IN ('active', 'limited') \
           AND (s.expire_at IS NULL OR s.expire_at > {now}) AND {t} AND {f}"
    );
    let mut conn = c.store.conn().await?;
    rows(&mut conn, &sql, &text).await
}

pub const MAIN_BALANCE_SET: &str = "main_balance";
pub const REFERRAL_BALANCE_SET: &str = "referral_balance";

struct Wallets {
    main: (f64, f64),
    referral: (f64, f64),
    topup_bonus: (f64, f64),
    email_bonus: (f64, f64),
    channel_bonus: (f64, f64),
    telegram_bonus: (f64, f64),
    blocked_now: f64,
    blocked_in: f64,
    bot: f64,
    en: f64,
    ru: f64,
}

async fn wallets(c: &Ctx<'_>) -> StoreResult<Wallets> {
    let mut sql = Sql::default();
    let cur = sql.text(c.currency.code());
    let s = sql.time(c.range.start());
    let e = sql.time(c.range.end());
    let fb = c.filters.client(&mut sql, "b.client_id");
    let fe = c.filters.client(&mut sql, "be.client_id");
    let fc = c.filters.client(&mut sql, "cl.id");
    let text = format!(
        "SELECT 0, w.*, tb.*, eb.*, cb.*, gb.*, k.* FROM \
           (SELECT COALESCE(sum(b.amount_minor) FILTER (WHERE b.wallet = 'main'), 0)::float8, \
              count(*) FILTER (WHERE b.wallet = 'main' AND b.amount_minor > 0)::float8, \
              COALESCE(sum(b.amount_minor) FILTER (WHERE b.wallet = 'referral'), 0)::float8, \
              count(*) FILTER (WHERE b.wallet = 'referral' AND b.amount_minor > 0)::float8 \
            FROM client_balances b JOIN clients bc ON bc.id = b.client_id AND bc.deleted_at IS NULL \
            WHERE b.currency = {cur} AND {fb}) w, \
           (SELECT COALESCE(sum(be.delta_minor), 0)::float8, count(DISTINCT be.client_id)::float8 \
            FROM balance_entries be WHERE be.kind IN ('topup_bonus', 'topup_bonus_reversal') \
              AND be.currency = {cur} AND be.created_at >= {s} AND be.created_at < {e} AND {fe}) tb, \
           (SELECT COALESCE(sum(be.delta_minor), 0)::float8, count(DISTINCT be.client_id)::float8 \
            FROM balance_entries be WHERE be.kind = 'email_bonus' \
              AND be.currency = {cur} AND be.created_at >= {s} AND be.created_at < {e} AND {fe}) eb, \
           (SELECT COALESCE(sum(be.delta_minor), 0)::float8, count(DISTINCT be.client_id)::float8 \
            FROM balance_entries be WHERE be.kind = 'channel_bonus' \
              AND be.currency = {cur} AND be.created_at >= {s} AND be.created_at < {e} AND {fe}) cb, \
           (SELECT COALESCE(sum(be.delta_minor), 0)::float8, count(DISTINCT be.client_id)::float8 \
            FROM balance_entries be WHERE be.kind = 'telegram_bonus' \
              AND be.currency = {cur} AND be.created_at >= {s} AND be.created_at < {e} AND {fe}) gb, \
           (SELECT count(*) FILTER (WHERE cl.status = 'blocked' AND cl.deleted_at IS NULL)::float8, \
              count(*) FILTER (WHERE cl.blocked_at >= {s} AND cl.blocked_at < {e})::float8, \
              count(*) FILTER (WHERE cl.bot_unreachable AND cl.deleted_at IS NULL)::float8, \
              count(*) FILTER (WHERE cl.locale = 'en' AND cl.deleted_at IS NULL AND NOT cl.awaiting_payment)::float8, \
              count(*) FILTER (WHERE cl.locale = 'ru' AND cl.deleted_at IS NULL AND NOT cl.awaiting_payment)::float8 \
            FROM clients cl WHERE {fc}) k"
    );
    let mut conn = c.store.conn().await?;
    let r = grid(&mut conn, &sql, &text, 17).await?;
    let v = r
        .first()
        .map(|r| r.1.clone())
        .unwrap_or_else(|| vec![0.0; 17]);
    Ok(Wallets {
        main: (v[0], v[1]),
        referral: (v[2], v[3]),
        topup_bonus: (v[4], v[5]),
        email_bonus: (v[6], v[7]),
        channel_bonus: (v[8], v[9]),
        telegram_bonus: (v[10], v[11]),
        blocked_now: v[12],
        blocked_in: v[13],
        bot: v[14],
        en: v[15],
        ru: v[16],
    })
}

fn bars(values: &[(&str, f64)], _set: &str, _c: &Ctx<'_>) -> Vec<Bar> {
    values
        .iter()
        .map(|(label, value)| Bar {
            label: (*label).into(),
            value: *value,
            list: None,
        })
        .collect()
}

pub async fn registrations(c: &Ctx<'_>) -> StoreResult<(Series, Option<Series>)> {
    both(
        c,
        "analytics_clients ac",
        "ac.created_at",
        |sql| format!("NOT ac.deleted AND {}", c.filters.source_cond(sql, "ac")),
        &["count(*)"],
    )
    .await
}

pub async fn trial_starts(c: &Ctx<'_>) -> StoreResult<(Series, Option<Series>)> {
    both(
        c,
        "orders o",
        "o.paid_at",
        |sql| {
            format!(
                "o.kind = 'trial' AND o.status IN ('paid', 'fulfilled', 'review') AND {}",
                c.filters.client(sql, "o.client_id")
            )
        },
        &["count(*)"],
    )
    .await
}

pub async fn build(c: &Ctx<'_>) -> StoreResult<Vec<Group>> {
    let now_w = c.now();
    let prev_w = c.before();
    let groups_prev = async {
        match &prev_w {
            Some(w) => Ok(Some(reg_groups(c, w).await?)),
            None => StoreResult::Ok(None),
        }
    };
    let trials_prev = async {
        match c.range.prev_window() {
            Some((s, e)) => Ok(Some(trials(c, s, e).await?)),
            None => StoreResult::Ok(None),
        }
    };
    let (
        (regs, regs_prev),
        (tr, tr_prev),
        groups_now,
        groups_before,
        trial,
        trial_before,
        subs,
        wal,
    ) = tokio::try_join!(
        registrations(c),
        trial_starts(c),
        reg_groups(c, &now_w),
        groups_prev,
        trials(c, c.range.start(), c.range.end()),
        trials_prev,
        active_subs(c),
        wallets(c),
    )?;
    let history = snapshots::series(
        c,
        &[
            "subs.paid",
            "subs.trial",
            "subs.gift",
            "subs.promo",
            "subs.manual",
            "subs.custom",
        ],
    )
    .await?;
    let client_note = c.filters.ignored(&CLIENT_DIMS);
    let sub_note = c.filters.ignored(&SUBSCRIPTION_DIMS);
    let registrations_metric = Metric::new(
        "registrations",
        "Регистрации",
        Unit::Count,
        Some(regs.total(0)),
    )
    .prev(prev_total(&regs_prev, 0))
    .note_opt(client_note.clone())
    .detail(Detail::Series {
        points: regs.points(0),
        prev: prev_points(&regs_prev, 0),
        breakdowns: reg_breakdowns(c, &groups_now, groups_before.as_ref()),
        list: Some(ListRef::clients("registered").dates(c.range.dates.from, c.range.dates.to)),
    });
    let trials_metric = Metric::new("trials", "Пробные периоды", Unit::Count, Some(tr.total(0)))
        .prev(prev_total(&tr_prev, 0))
        .note_opt(client_note.clone())
        .detail(Detail::Series {
            points: tr.points(0),
            prev: prev_points(&tr_prev, 0),
            breakdowns: Vec::new(),
            list: Some(ListRef::clients("trials").dates(c.range.dates.from, c.range.dates.to)),
        });
    let bought = Metric::new(
        "trial_bought",
        "Купили после пробного",
        Unit::Percent,
        share(trial.bought, trial.total),
    )
    .prev(trial_before.as_ref().and_then(|t| share(t.bought, t.total)))
    .note(format!("{} из {}", trial.bought as i64, trial.total as i64))
    .sub()
    .detail(Detail::Bars {
        bars: wait_bars(&trial.bars),
        note: Some("Сколько прошло от пробного периода до первой покупки".into()),
        list: None,
    });
    let wait = Metric::new("trial_wait", "Время до покупки", Unit::Seconds, trial.wait)
        .prev(trial_before.as_ref().and_then(|t| t.wait))
        .note("медиана")
        .sub()
        .detail(Detail::Bars {
            bars: wait_bars(&trial.bars),
            note: Some("Сколько прошло от пробного периода до первой покупки".into()),
            list: None,
        });
    let mut by_kind: Vec<(String, f64)> = Vec::new();
    let mut by_tariff: Vec<(Option<i64>, f64, f64)> = Vec::new();
    let mut per_client: std::collections::HashMap<i64, i64> = std::collections::HashMap::new();
    let mut devices = [0.0_f64; 6];
    let mut at_limit = 0.0;
    let mut traffic = [0.0_f64; 5];
    let mut near = 0.0;
    let mut never = 0.0;
    let mut idle7 = 0.0;
    let mut idle30 = 0.0;
    for (kind, tariff, dev, limit, used, cap, first, online, client) in &subs {
        match by_kind.iter_mut().find(|k| k.0 == *kind) {
            Some(k) => k.1 += 1.0,
            None => by_kind.push((kind.clone(), 1.0)),
        }
        let paid = if kind == "paid" { 1.0 } else { 0.0 };
        match by_tariff.iter_mut().find(|t| t.0 == *tariff) {
            Some(t) => {
                t.1 += 1.0;
                t.2 += paid;
            }
            None => by_tariff.push((*tariff, 1.0, paid)),
        }
        *per_client.entry(*client).or_insert(0) += 1;
        let d = dev.unwrap_or(0);
        let slot = match d {
            i32::MIN..=0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 | 5 => 4,
            _ => 5,
        };
        devices[slot] += 1.0;
        if let Some(l) = limit
            && *l > 0
            && d >= *l
        {
            at_limit += 1.0;
        }
        let u = used.unwrap_or(0);
        let tslot = if u < GB {
            0
        } else if u < 10 * GB {
            1
        } else if u < 50 * GB {
            2
        } else if u < 200 * GB {
            3
        } else {
            4
        };
        traffic[tslot] += 1.0;
        if let Some(cap) = cap
            && *cap > 0
            && u * 10 >= cap * 9
        {
            near += 1.0;
        }
        match (first, online) {
            (None, _) => never += 1.0,
            (Some(_), Some(o)) => {
                if *o < c.range.now - Duration::days(7) {
                    idle7 += 1.0;
                }
                if *o < c.range.now - Duration::days(30) {
                    idle30 += 1.0;
                }
            }
            (Some(_), None) => {}
        }
    }
    by_kind.sort_by(|a, b| b.1.total_cmp(&a.1));
    by_tariff.sort_by(|a, b| b.1.total_cmp(&a.1));
    let total_subs = num(i64::try_from(subs.len()).unwrap_or(0));
    let multi: f64 = per_client.values().filter(|n| **n >= 2).count() as f64;
    let mut multi_bars = [0.0_f64; 3];
    for n in per_client.values() {
        multi_bars[usize::try_from((*n).clamp(1, 3) - 1).unwrap_or(0)] += 1.0;
    }
    let mut tariff_rows: Vec<Row> = Vec::new();
    for (tariff, all, paid) in &by_tariff {
        tariff_rows.push(Row {
            label: c.names.tariff(*tariff),
            sub: None,
            cells: vec![Some(*paid), Some(*all)],
            list: Some(ListRef::clients("active").slice(format!(
                "tariff:{}",
                tariff.map_or_else(|| "none".into(), |t| t.to_string())
            ))),
            children: Vec::new(),
        });
    }
    let active = Metric::new(
        "active_subs",
        "Активные подписки",
        Unit::Count,
        Some(total_subs),
    )
    .note("сейчас")
    .detail(Detail::Series {
        points: history.0,
        prev: Vec::new(),
        breakdowns: vec![
            Breakdown::new(
                "kind",
                "Вид",
                by_kind
                    .iter()
                    .map(|(k, v)| BRow {
                        key: k.clone(),
                        label: labels::subscription_kind(k).into(),
                        value: *v,
                        count: None,
                        prev: None,
                        list: Some(ListRef::clients("active").slice(format!("kind:{k}"))),
                    })
                    .collect(),
            )
            .summed(None),
        ],
        list: Some(ListRef::clients("active")),
    })
    .hint(
        history
            .1
            .unwrap_or_else(|| "По дням — с первого ночного снимка после обновления".into()),
    );
    let tariffs_metric = Metric::new(
        "subs_tariffs",
        "По тарифам",
        Unit::Count,
        Some(by_tariff.iter().map(|t| t.2).sum()),
    )
    .note("платных")
    .sub()
    .note_opt(sub_note.clone())
    .detail(
        Detail::table(
            vec![
                Column::new("Платных", Unit::Count),
                Column::new("Всего", Unit::Count),
            ],
            tariff_rows,
        )
        .summed(),
    );
    let multi_metric = Metric::new("multi", "Несколько подписок", Unit::Count, Some(multi))
        .note("клиентов")
        .sub()
        .detail(Detail::Bars {
            bars: bars(
                &[
                    ("1 подписка", multi_bars[0]),
                    ("2 подписки", multi_bars[1]),
                    ("3 и больше", multi_bars[2]),
                ],
                "multi",
                c,
            ),
            note: None,
            list: None,
        });
    let devices_metric = Metric::new(
        "devices",
        "Упёрлись в лимит устройств",
        Unit::Count,
        Some(at_limit),
    )
    .note(format!("из {}", total_subs as i64))
    .detail(Detail::Bars {
        bars: DEVICE_SLOTS
            .iter()
            .zip(devices)
            .map(|(slot, value)| Bar {
                label: slot.label.into(),
                value,
                list: Some(
                    ListRef::clients(DEVICES_SET)
                        .slice(slot.slice)
                        .title(slot.title),
                ),
            })
            .collect(),
        note: Some(
            "Сколько устройств подключено к активным подпискам — по данным Remnawave".into(),
        ),
        list: Some(ListRef::clients(DEVICES_SET).slice(DEVICES_FULL)),
    });
    let traffic_metric = Metric::new(
        "traffic",
        "Близко к лимиту трафика",
        Unit::Count,
        Some(near),
    )
    .note("90 % и больше")
    .detail(Detail::Bars {
        bars: bars(
            &[
                ("До 1 ГБ", traffic[0]),
                ("1–10 ГБ", traffic[1]),
                ("10–50 ГБ", traffic[2]),
                ("50–200 ГБ", traffic[3]),
                ("Больше 200 ГБ", traffic[4]),
            ],
            "traffic",
            c,
        ),
        note: Some("Расход за текущий цикл сброса трафика, как его считает Remnawave".into()),
        list: None,
    });
    let never_metric = Metric::new("never", "Ни разу не подключались", Unit::Count, Some(never))
        .note_opt(Some(format!(
            "не заходили 7 дней: {}, 30 дней: {}",
            idle7 as i64, idle30 as i64
        )))
        .detail(Detail::Bars {
            bars: bars(
                &[
                    ("Ни разу", never),
                    ("Не заходили 7 дней", idle7),
                    ("Не заходили 30 дней", idle30),
                ],
                "idle",
                c,
            ),
            note: None,
            list: None,
        });
    let mut balance_rows = vec![
        Row {
            label: "Основной баланс".into(),
            sub: None,
            cells: vec![Some(wal.main.0), Some(wal.main.1)],
            list: Some(ListRef::clients(MAIN_BALANCE_SET)),
            children: Vec::new(),
        },
        Row {
            label: "Реферальный баланс".into(),
            sub: None,
            cells: vec![Some(wal.referral.0), Some(wal.referral.1)],
            list: Some(ListRef::clients(REFERRAL_BALANCE_SET)),
            children: Vec::new(),
        },
    ];
    if wal.topup_bonus.1 > 0.0 {
        balance_rows.push(Row {
            label: "Бонусы за пополнения".into(),
            sub: Some("за период, за вычетом снятых при возвратах".into()),
            cells: vec![Some(wal.topup_bonus.0), Some(wal.topup_bonus.1)],
            list: None,
            children: Vec::new(),
        });
    }
    if wal.email_bonus.1 > 0.0 {
        balance_rows.push(Row {
            label: "Бонусы за привязку почты".into(),
            sub: Some("за период".into()),
            cells: vec![Some(wal.email_bonus.0), Some(wal.email_bonus.1)],
            list: None,
            children: Vec::new(),
        });
    }
    if wal.channel_bonus.1 > 0.0 {
        balance_rows.push(Row {
            label: "Бонусы за подписку на канал".into(),
            sub: Some("за период".into()),
            cells: vec![Some(wal.channel_bonus.0), Some(wal.channel_bonus.1)],
            list: None,
            children: Vec::new(),
        });
    }
    if wal.telegram_bonus.1 > 0.0 {
        balance_rows.push(Row {
            label: "Бонусы за привязку Telegram".into(),
            sub: Some("за период".into()),
            cells: vec![Some(wal.telegram_bonus.0), Some(wal.telegram_bonus.1)],
            list: None,
            children: Vec::new(),
        });
    }
    let mut balance_total = Row::total(vec![Some(wal.main.0 + wal.referral.0), None]);
    if balance_rows.len() > 2 {
        balance_total = balance_total.caption("сейчас на балансах, без бонусов за период");
    }
    let balances = Metric::new(
        "balances",
        "Деньги на балансах",
        Unit::Money,
        Some(wal.main.0),
    )
    .note(format!(
        "у {}",
        labels::count(wal.main.1 as i64, "клиента", "клиентов", "клиентов")
    ))
    .detail(
        Detail::table(
            vec![
                Column::new("Сумма", Unit::Money),
                Column::new("Клиентов", Unit::Count),
            ],
            balance_rows,
        )
        .total(balance_total),
    );
    let blocked = Metric::new(
        "blocked",
        "Заблокированы",
        Unit::Count,
        Some(wal.blocked_now),
    )
    .note(format!("+{} за период", wal.blocked_in as i64))
    .detail(Detail::Bars {
        bars: bars(
            &[
                ("Заблокированы сейчас", wal.blocked_now),
                ("За период", wal.blocked_in),
            ],
            "blocked",
            c,
        ),
        note: None,
        list: None,
    });
    let bot = Metric::new(
        "bot_blocked",
        "Заблокировали бота",
        Unit::Count,
        Some(wal.bot),
    )
    .hint("Бот не может им написать: рассылки до них не дойдут")
    .detail(Detail::None);
    let lang = Metric::new("english", "Английский язык", Unit::Count, Some(wal.en))
        .note(format!("русский — {}", wal.ru as i64))
        .detail(Detail::Bars {
            bars: vec![
                Bar {
                    label: "Русский".into(),
                    value: wal.ru,
                    list: None,
                },
                Bar {
                    label: "Английский".into(),
                    value: wal.en,
                    list: None,
                },
            ],
            note: None,
            list: None,
        });
    Ok(vec![
        Group::new(None, vec![registrations_metric]),
        Group::new(Some("Пробные"), vec![trials_metric, bought, wait]),
        Group::new(
            Some("Подписки сейчас"),
            vec![
                active,
                tariffs_metric,
                multi_metric,
                devices_metric,
                traffic_metric,
                never_metric,
            ],
        ),
        Group::new(Some("Клиенты сейчас"), vec![balances, blocked, bot, lang]),
    ])
}
