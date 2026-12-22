use super::labels;
use super::metric::{Column, Detail, Group, ListRef, Metric, Row, Unit, share};
use super::query::{CLIENT_DIMS, PAYMENT_DIMS, SUBSCRIPTION_DIMS, Sql, rows};
use super::tab::Ctx;
use chrono::{DateTime, Utc};
use sn_domain::settings::keys;
use sn_store::{BotName, Db, MAIN_BOT, StoreResult};
use std::collections::HashMap;

pub const DIM: &str = "bot";
const NONE: &str = "none";
const UNKNOWN: &str = "unknown";

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Stat {
    came: f64,
    trials: f64,
    first_paid: f64,
    converted: f64,
    active: f64,
    revenue: f64,
}

impl Stat {
    fn add(&mut self, o: &Stat) {
        self.came += o.came;
        self.trials += o.trials;
        self.first_paid += o.first_paid;
        self.converted += o.converted;
        self.active += o.active;
        self.revenue += o.revenue;
    }

    fn empty(&self) -> bool {
        *self == Stat::default()
    }

    fn conversion(&self) -> Option<f64> {
        share(self.converted, self.came)
    }

    fn cells(&self) -> Vec<Option<f64>> {
        vec![
            Some(self.came),
            Some(self.trials),
            Some(self.first_paid),
            self.conversion(),
            Some(self.active),
            Some(self.revenue),
        ]
    }
}

fn key(sql: &mut Sql, primary: Option<i64>) -> String {
    let main = sql.int(primary.unwrap_or(MAIN_BOT));
    format!(
        "CASE WHEN fb.bot_id IN ({MAIN_BOT}, {main}) THEN '{MAIN_BOT}' WHEN fb.bot_id IS NOT NULL THEN fb.bot_id::text \
           WHEN bc.registration_source IN ('bot', 'miniapp') THEN '{UNKNOWN}' ELSE '{NONE}' END"
    )
}

fn joins(client_col: &str) -> String {
    format!(
        "LEFT JOIN clients bc ON bc.id = {client_col} LEFT JOIN client_first_bots fb ON fb.client_id = {client_col}"
    )
}

pub fn only(sql: &mut Sql, client_col: &str, value: &str, primary: Option<i64>) -> String {
    let key = key(sql, primary);
    let value = sql.text(value);
    format!(
        "(SELECT {key} FROM (SELECT {client_col} AS id) one {}) = {value}",
        joins("one.id")
    )
}

type Found = Vec<(String, f64, f64)>;

async fn grouped(
    c: &Ctx<'_>,
    primary: Option<i64>,
    client_col: &str,
    values: (&str, &str),
    from: impl FnOnce(&mut Sql) -> (String, String),
) -> StoreResult<Found> {
    let mut sql = Sql::default();
    let key = key(&mut sql, primary);
    let (table, cond) = from(&mut sql);
    let text = format!(
        "SELECT {key}, COALESCE({}, 0)::float8, COALESCE({}, 0)::float8 FROM {table} {} WHERE {cond} GROUP BY 1",
        values.0,
        values.1,
        joins(client_col)
    );
    let mut conn = c.store.conn().await?;
    rows(&mut conn, &sql, &text).await
}

async fn stats(
    c: &Ctx<'_>,
    primary: Option<i64>,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> StoreResult<HashMap<String, Stat>> {
    let filters = &c.filters;
    let came = grouped(
        c,
        primary,
        "ac.client_id",
        ("count(*)", "count(ac.first_paid_at)"),
        |sql| {
            let (s, e) = (sql.time(start), sql.time(end));
            let f = filters.source_cond(sql, "ac");
            (
                "analytics_clients ac".into(),
                format!("NOT ac.deleted AND ac.created_at >= {s} AND ac.created_at < {e} AND {f}"),
            )
        },
    );
    let trials = grouped(c, primary, "o.client_id", ("count(*)", "0"), |sql| {
        let (s, e) = (sql.time(start), sql.time(end));
        let f = filters.client(sql, "o.client_id");
        (
            "orders o".into(),
            format!(
                "o.kind = 'trial' AND o.status IN ('paid', 'fulfilled', 'review') \
                 AND o.paid_at >= {s} AND o.paid_at < {e} AND {f}"
            ),
        )
    });
    let first_paid = grouped(c, primary, "ac.client_id", ("count(*)", "0"), |sql| {
        let (s, e) = (sql.time(start), sql.time(end));
        let f = filters.source_cond(sql, "ac");
        (
            "analytics_clients ac".into(),
            format!("ac.first_paid_at >= {s} AND ac.first_paid_at < {e} AND {f}"),
        )
    });
    let active = grouped(c, primary, "s.client_id", ("count(*)", "0"), |sql| {
        let now = sql.time(c.range.now);
        let t = filters.tariff_cond(sql, "s.tariff_id");
        let f = filters.client(sql, "s.client_id");
        (
            "subscriptions s".into(),
            format!(
                "s.ended_at IS NULL AND COALESCE(s.status, 'active') IN ('active', 'limited') \
                 AND (s.expire_at IS NULL OR s.expire_at > {now}) AND {t} AND {f}"
            ),
        )
    });
    let revenue = grouped(
        c,
        primary,
        "f.client_id",
        ("sum(f.amount_minor - f.refunded_minor)", "0"),
        |sql| {
            let (s, e) = (sql.time(start), sql.time(end));
            let f = filters.facts(sql, "f");
            (
                "analytics_payments f".into(),
                format!(
                    "f.paid_at >= {s} AND f.paid_at < {e} AND NOT f.stars AND f.provider <> 'balance' AND {f}"
                ),
            )
        },
    );
    let (came, trials, first_paid, active, revenue) =
        tokio::try_join!(came, trials, first_paid, active, revenue)?;
    let mut out: HashMap<String, Stat> = HashMap::new();
    let mut put = |found: Found, set: fn(&mut Stat, f64, f64)| {
        for (key, a, b) in found {
            set(out.entry(key).or_default(), a, b);
        }
    };
    put(came, |s, a, b| {
        s.came = a;
        s.converted = b;
    });
    put(trials, |s, a, _| s.trials = a);
    put(first_paid, |s, a, _| s.first_paid = a);
    put(active, |s, a, _| s.active = a);
    put(revenue, |s, a, _| s.revenue = a);
    Ok(out)
}

fn at(username: Option<&str>) -> Option<String> {
    username
        .map(|name| name.trim().trim_start_matches('@'))
        .filter(|name| !name.is_empty())
        .map(|name| format!("@{name}"))
}

struct Line {
    key: String,
    label: String,
    sub: Option<String>,
    always: bool,
}

fn lines(
    c: &Ctx<'_>,
    main: Option<&str>,
    names: &[BotName],
    primary: Option<i64>,
    found: &HashMap<String, Stat>,
) -> Vec<Line> {
    let mut out = vec![Line {
        key: MAIN_BOT.to_string(),
        label: "Основной бот".into(),
        sub: at(main),
        always: true,
    }];
    out.extend(
        names
            .iter()
            .filter(|bot| Some(bot.bot_id) != primary)
            .map(|bot| Line {
                key: bot.bot_id.to_string(),
                label: bot.name.clone(),
                sub: match bot.removed_at {
                    Some(when) => Some(format!(
                        "удалён из панели {}",
                        labels::date_text(super::query::local_day(when, c.range.offset))
                    )),
                    None => at(bot.username.as_deref()),
                },
                always: bot.removed_at.is_none(),
            }),
    );
    let mut lost: Vec<&String> = found
        .keys()
        .filter(|key| *key != NONE && *key != UNKNOWN && !out.iter().any(|line| line.key == **key))
        .collect();
    lost.sort();
    let lost: Vec<Line> = lost
        .into_iter()
        .map(|key| Line {
            key: key.clone(),
            label: format!("Бот {key}"),
            sub: Some("сейчас не подключён к панели".into()),
            always: false,
        })
        .collect();
    out.extend(lost);
    out.push(Line {
        key: NONE.into(),
        label: "Без бота".into(),
        sub: Some("сайт, перенос из старой панели, добавлены вручную".into()),
        always: false,
    });
    out.push(Line {
        key: UNKNOWN.into(),
        label: "Бот не записан".into(),
        sub: Some("пришли до обновления, первый бот неизвестен".into()),
        always: false,
    });
    out
}

const NOTE: &str = "Клиент относится к одному боту — к тому, в котором появился, и его оплаты считаются там же, где бы он ни платил. У пришедших до обновления бот определён по косвенным данным. «Пробные» и «Первые оплаты» — события за период, даже если клиент пришёл раньше. «Конверсия» — сколько из пришедших за период уже оплатили. «Подписки сейчас» — на сегодня. Выручка — за вычетом возвратов, без звёзд и покупок с баланса.";

pub async fn build(c: &Ctx<'_>, primary: Option<i64>) -> StoreResult<Vec<Group>> {
    let before = async {
        match c.range.prev_window() {
            Some((s, e)) => Ok(Some(stats(c, primary, s, e).await?)),
            None => StoreResult::Ok(None),
        }
    };
    let names = async {
        let mut conn = c.store.conn().await?;
        let names = conn.multi_bots().names().await?;
        let main = conn
            .settings()
            .get(keys::BOT_USERNAME)
            .await?
            .and_then(|value| value.as_str().map(str::to_string));
        StoreResult::Ok((names, main))
    };
    let (found, before, (names, main)) = tokio::try_join!(
        stats(c, primary, c.range.start(), c.range.end()),
        before,
        names
    )?;
    let sum = |found: &HashMap<String, Stat>| {
        let mut total = Stat::default();
        for stat in found.values() {
            total.add(stat);
        }
        total
    };
    let total = sum(&found);
    let prev = before.as_ref().map(sum);
    let (from, to) = (c.range.dates.from, c.range.dates.to);
    let table_rows: Vec<Row> = lines(c, main.as_deref(), &names, primary, &found)
        .into_iter()
        .filter_map(|line| {
            let stat = found.get(&line.key).copied().unwrap_or_default();
            (line.always || !stat.empty()).then(|| Row {
                label: line.label,
                sub: line.sub,
                cells: stat.cells(),
                list: Some(
                    ListRef::clients("registered")
                        .slice(format!("{DIM}:{}", line.key))
                        .dates(from, to),
                ),
                children: Vec::new(),
            })
        })
        .collect();
    let columns = vec![
        Column::new("Пришли", Unit::Count).list("registered"),
        Column::new("Пробные", Unit::Count).list("trials"),
        Column::new("Первые оплаты", Unit::Count).list("first_paid"),
        Column::new("Конверсия", Unit::Percent),
        Column::new("Подписки сейчас", Unit::Count).list("active"),
        Column::new("Выручка", Unit::Money).list("revenue"),
    ];
    let table = Detail::table(columns, table_rows)
        .total(Row::total(total.cells()))
        .footnote(Some(NOTE.into()));
    let client_note = c.filters.ignored(&CLIENT_DIMS);
    let was = |pick: fn(&Stat) -> f64| prev.as_ref().map(pick);
    let metrics = vec![
        Metric::new("bots_came", "Пришли", Unit::Count, Some(total.came))
            .prev(was(|s| s.came))
            .note("регистраций")
            .note_opt(client_note.clone())
            .detail(table.clone()),
        Metric::new("bots_trials", "Пробные", Unit::Count, Some(total.trials))
            .prev(was(|s| s.trials))
            .note_opt(client_note.clone())
            .detail(table.clone()),
        Metric::new(
            "bots_first_paid",
            "Первые оплаты",
            Unit::Count,
            Some(total.first_paid),
        )
        .prev(was(|s| s.first_paid))
        .note_opt(client_note.clone())
        .detail(table.clone()),
        Metric::new(
            "bots_conversion",
            "Конверсия в оплату",
            Unit::Percent,
            total.conversion(),
        )
        .prev(prev.as_ref().and_then(Stat::conversion))
        .note(format!(
            "{} из {}",
            total.converted as i64, total.came as i64
        ))
        .note_opt(client_note)
        .detail(table.clone()),
        Metric::new(
            "bots_active",
            "Подписки сейчас",
            Unit::Count,
            Some(total.active),
        )
        .note("действуют на сегодня")
        .note_opt(c.filters.ignored(&SUBSCRIPTION_DIMS))
        .detail(table.clone()),
        Metric::new("bots_revenue", "Выручка", Unit::Money, Some(total.revenue))
            .prev(was(|s| s.revenue))
            .note("без звёзд и покупок с баланса")
            .note_opt(c.filters.ignored(&PAYMENT_DIMS))
            .detail(table),
    ];
    Ok(vec![Group::new(None, metrics)])
}
