use super::{Alert, AlertsOps, PER_KIND, REASON_MAX, cut, escape, outage_text, summary};
use crate::error::ServiceResult;
use chrono::{DateTime, Duration, FixedOffset, Utc};
use sn_domain::alerts::{AlertKind, AlertsConfig};
use sn_domain::format;
use sn_domain::money::Currency;
use sn_domain::payment::{
    ADMIN_CANCELED_REASON, AUTORENEW_METHOD, CLIENT_CANCELED_REASON, CLIENT_DELETED_REASON,
    RENEWAL_METHOD, REPLACED_DISCOUNT_REASON, REPLACED_REASON,
};
use sn_domain::till::Shop;
use sn_modules::context::CoreApi;
use sn_payments::INVOICE_FAILED;
use sn_store::{Db, LockSpace};
use std::collections::{BTreeMap, BTreeSet};

pub const PAYMENTS_PATH: &str = "/admin/settings/payments";
pub(super) const LOCK_PAYMENTS: i64 = 1;
const LOOK_HOURS: i64 = 24;
const OPEN_DAYS: i64 = 7;
const QUIET_MINUTES: i64 = 60;
const REFUSED_MIN: usize = 3;
const REFUSED_CLIENTS: usize = 2;
const REFUSED_SPAN_MINUTES: i64 = 5;
const REFUSED_FRESH_HOURS: i64 = 2;
const SETTLED_FIRST_HOURS: i64 = 24;
const UNPAID_MIN: usize = 10;
const UNPAID_WINDOWS: [i64; 2] = [6, 24];
const UNPAID_SILENCE_MINUTES: i64 = 60;
const RIPE_MIN_SECONDS: f64 = 45.0 * 60.0;
const RIPE_MAX_SECONDS: f64 = 6.0 * 3600.0;
const USUAL_DAYS: i64 = 28;
const USUAL_PAID_MIN: i64 = 20;
const USUAL_AGE_DAYS: i64 = 7;
const USUAL_DISCOUNT: f64 = 0.6;
const DROP_TIMES: usize = 5;
const CHANCE_MAX: f64 = 0.0005;
const BACK_MIN: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Outcome {
    Refused(String),
    Issued,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Try {
    pub client: i64,
    pub at: DateTime<Utc>,
    pub paid_at: Option<DateTime<Utc>>,
    pub dropped: bool,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Refusals {
    pub since: DateTime<Utc>,
    pub count: usize,
    pub clients: usize,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Usual {
    pub clients: i64,
    pub paid: i64,
    pub since: DateTime<Utc>,
    pub wait_seconds: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Unpaid {
    pub since: DateTime<Utc>,
    pub invoices: usize,
    pub clients: usize,
    pub paid: usize,
    pub usual_percent: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Back {
    pub at: DateTime<Utc>,
    pub lost: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sign {
    Invoice,
    Unpaid,
}

impl Sign {
    const fn as_str(self) -> &'static str {
        match self {
            Sign::Invoice => "invoice",
            Sign::Unpaid => "unpaid",
        }
    }

    fn parse(raw: &str) -> Sign {
        match raw {
            "unpaid" => Sign::Unpaid,
            _ => Sign::Invoice,
        }
    }
}

fn personal(reason: &str) -> bool {
    let low = reason.to_lowercase();
    [
        "почт",
        "email",
        "e-mail",
        "валют",
        "currency",
        "сумм",
        "amount",
        "не умеет",
        "телефон",
        "phone",
    ]
    .iter()
    .any(|sign| low.contains(sign))
}

pub(super) fn outcome(status: &str, issued: bool, reason: Option<&str>) -> Outcome {
    if issued {
        return Outcome::Issued;
    }
    match reason.and_then(|r| r.strip_prefix(INVOICE_FAILED)) {
        Some(cause) if status == "failed" && !personal(cause) => {
            Outcome::Refused(cause.trim_start_matches(':').trim().to_string())
        }
        _ => Outcome::Skipped,
    }
}

pub(super) fn refusals(tries: &[Try], now: DateTime<Utc>) -> Option<Refusals> {
    let mut count = 0;
    let mut clients = BTreeSet::new();
    let mut reason: Option<&str> = None;
    let mut last = None;
    let mut since = now;
    for one in tries.iter().rev() {
        match &one.outcome {
            Outcome::Issued => break,
            Outcome::Skipped => {}
            Outcome::Refused(text) => {
                count += 1;
                clients.insert(one.client);
                reason.get_or_insert(text);
                last.get_or_insert(one.at);
                since = one.at;
            }
        }
    }
    let fresh = last.is_some_and(|at| now - at <= Duration::hours(REFUSED_FRESH_HOURS));
    (count >= REFUSED_MIN
        && clients.len() >= REFUSED_CLIENTS
        && fresh
        && now - since >= Duration::minutes(REFUSED_SPAN_MINUTES))
    .then(|| Refusals {
        since,
        count,
        clients: clients.len(),
        reason: reason.unwrap_or_default().to_string(),
    })
}

pub(super) fn chance(n: usize, k: usize, p: f64) -> f64 {
    if p <= 0.0 {
        return 1.0;
    }
    if p >= 1.0 {
        return if k >= n { 1.0 } else { 0.0 };
    }
    let (n_f, mut log_term) = (n as f64, n as f64 * (1.0 - p).ln());
    let mut sum = log_term.exp();
    for i in 0..k.min(n) {
        let i_f = i as f64;
        log_term += ((n_f - i_f) / (i_f + 1.0)).ln() + (p / (1.0 - p)).ln();
        sum += log_term.exp();
    }
    sum.min(1.0)
}

fn ripe_seconds(usual: &Usual) -> f64 {
    (usual.wait_seconds * 1.5).clamp(RIPE_MIN_SECONDS, RIPE_MAX_SECONDS)
}

struct Units {
    clients: usize,
    paid: usize,
    invoices: usize,
}

fn units(tries: &[&Try]) -> Units {
    let mut by_client: BTreeMap<i64, bool> = BTreeMap::new();
    for one in tries {
        *by_client.entry(one.client).or_default() |= one.paid_at.is_some();
    }
    Units {
        clients: by_client.len(),
        paid: by_client.values().filter(|paid| **paid).count(),
        invoices: tries.len(),
    }
}

fn waiting(one: &Try) -> bool {
    one.outcome == Outcome::Issued && (!one.dropped || one.paid_at.is_some())
}

pub(super) fn silent(tries: &[Try], now: DateTime<Utc>) -> bool {
    tries
        .iter()
        .filter_map(|one| one.paid_at)
        .all(|at| now - at >= Duration::minutes(UNPAID_SILENCE_MINUTES))
}

pub(super) fn suspicious(tries: &[Try], now: DateTime<Utc>) -> bool {
    if !silent(tries, now) {
        return false;
    }
    UNPAID_WINDOWS.iter().any(|hours| {
        let start = now - Duration::hours(*hours);
        let seen: Vec<&Try> = tries
            .iter()
            .filter(|one| waiting(one) && one.at >= start)
            .collect();
        let found = units(&seen);
        found.clients >= UNPAID_MIN && found.paid * DROP_TIMES < found.clients
    })
}

pub(super) fn unpaid(tries: &[Try], usual: &Usual, now: DateTime<Utc>) -> Option<Unpaid> {
    if !silent(tries, now)
        || usual.paid < USUAL_PAID_MIN
        || usual.clients <= 0
        || now - usual.since < Duration::days(USUAL_AGE_DAYS)
    {
        return None;
    }
    let share = usual.paid as f64 / usual.clients as f64;
    let ripe = now - Duration::seconds(ripe_seconds(usual) as i64);
    let last_paid = tries.iter().filter_map(|one| one.paid_at).max();
    UNPAID_WINDOWS.iter().find_map(|hours| {
        let start = now - Duration::hours(*hours);
        let seen: Vec<&Try> = tries
            .iter()
            .filter(|one| waiting(one) && one.at >= start && one.at <= ripe)
            .collect();
        let found = units(&seen);
        let rate = found.paid as f64 / found.clients.max(1) as f64;
        if found.clients < UNPAID_MIN
            || rate * DROP_TIMES as f64 >= share
            || chance(found.clients, found.paid, share * USUAL_DISCOUNT) > CHANCE_MAX
        {
            return None;
        }
        let since = seen
            .iter()
            .map(|one| one.at)
            .filter(|at| last_paid.is_none_or(|paid| *at > paid))
            .min()?;
        Some(Unpaid {
            since,
            invoices: found.invoices,
            clients: found.clients,
            paid: found.paid,
            usual_percent: (share * 100.0).round() as i64,
        })
    })
}

pub(super) fn back(
    sign: Sign,
    tries: &[Try],
    started: DateTime<Utc>,
    alerted: DateTime<Utc>,
) -> Option<Back> {
    let mut paid: Vec<DateTime<Utc>> = tries
        .iter()
        .filter(|one| one.outcome == Outcome::Issued)
        .filter_map(|one| one.paid_at)
        .filter(|at| *at > alerted)
        .collect();
    paid.sort();
    match sign {
        Sign::Invoice => {
            let issued: Vec<&Try> = tries
                .iter()
                .rev()
                .take_while(|one| !matches!(one.outcome, Outcome::Refused(_)))
                .filter(|one| one.outcome == Outcome::Issued && one.at > started)
                .collect();
            let first = issued.last()?;
            (issued.len() >= BACK_MIN || first.paid_at.is_some()).then(|| Back {
                at: first.at,
                lost: tries
                    .iter()
                    .filter(|one| one.at >= started && matches!(one.outcome, Outcome::Refused(_)))
                    .count(),
            })
        }
        Sign::Unpaid => {
            let at = *paid.first()?;
            (paid.len() >= BACK_MIN).then(|| Back {
                at,
                lost: tries
                    .iter()
                    .filter(|one| {
                        waiting(one) && one.paid_at.is_none() && one.at >= started && one.at < at
                    })
                    .count(),
            })
        }
    }
}

fn secret_like(word: &str) -> bool {
    let bare: String = word.chars().filter(|c| c.is_alphanumeric()).collect();
    let digits = bare.chars().filter(char::is_ascii_digit).count();
    word.contains("://")
        || word.contains('@')
        || digits >= 7
        || (bare.is_ascii() && bare.len() >= 24)
        || (bare.is_ascii() && bare.len() >= 12 && digits >= 3)
        || word.split('.').filter(|p| p.parse::<u8>().is_ok()).count() == 4
        || word
            .split(':')
            .filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_hexdigit()))
            .count()
            >= 4
}

pub(super) fn clean_reason(raw: &str) -> String {
    let spaced: String = raw
        .chars()
        .map(|c| {
            if matches!(
                c,
                '"' | '\'' | '=' | ',' | ';' | '(' | ')' | '{' | '}' | '[' | ']' | '&' | '?'
            ) {
                format!(" {c} ")
            } else {
                c.to_string()
            }
        })
        .collect();
    let words: Vec<&str> = spaced
        .split_whitespace()
        .map(|word| if secret_like(word) { "***" } else { word })
        .collect();
    let mut text = words.join(" ");
    for (from, to) in [
        (" ,", ","),
        (" ;", ";"),
        (" )", ")"),
        ("( ", "("),
        (" ]", "]"),
        ("[ ", "["),
        (" }", "}"),
        ("{ ", "{"),
    ] {
        text = text.replace(from, to);
    }
    cut(text.trim(), REASON_MAX)
}

fn clock(at: DateTime<Utc>, offset: FixedOffset, now: DateTime<Utc>) -> String {
    super::clock_text(at, offset, now)
}

fn invoices_text(n: usize) -> String {
    format!(
        "{n}\u{a0}{}",
        format::plural_ru(n as u64, "счёт", "счёта", "счетов")
    )
}

fn clients_text(n: usize) -> String {
    format!(
        "{n}\u{a0}{}",
        format::plural_ru(n as u64, "клиент", "клиента", "клиентов")
    )
}

pub(super) fn refused_text(
    title: &str,
    found: &Refusals,
    offset: FixedOffset,
    now: DateTime<Utc>,
) -> String {
    let mut lines = vec![
        format!("<b>{}: счёт не выставляется</b>", escape(title)),
        format!(
            "С {} — {} подряд без единого удачного счёта, {}",
            clock(found.since, offset, now),
            format!(
                "{}\u{a0}{}",
                found.count,
                format::plural_ru(found.count as u64, "ошибка", "ошибки", "ошибок")
            ),
            clients_text(found.clients)
        ),
    ];
    let reason = clean_reason(&found.reason);
    if !reason.is_empty() {
        lines.push(format!("Последняя ошибка: {}", escape(&reason)));
    }
    lines.join("\n")
}

pub(super) fn unpaid_text(
    title: &str,
    found: &Unpaid,
    offset: FixedOffset,
    now: DateTime<Utc>,
) -> String {
    let done = match found.paid {
        0 => "ни одной оплаты".to_string(),
        n => format!("оплатили только {}", clients_text(n)),
    };
    [
        format!("<b>{}: счета создаются, оплат нет</b>", escape(title)),
        format!(
            "С {} — {} на {}, {done}",
            clock(found.since, offset, now),
            invoices_text(found.invoices),
            match found.clients % 10 == 1 && found.clients % 100 != 11 {
                true => format!("{}\u{a0}клиента", found.clients),
                false => format!("{}\u{a0}клиентов", found.clients),
            },
        ),
        format!(
            "Обычно через неё платят {}\u{a0}из\u{a0}100 клиентов",
            found.usual_percent
        ),
    ]
    .join("\n")
}

pub(super) fn back_text(title: &str, sign: Sign, started: DateTime<Utc>, back: &Back) -> String {
    let lost = match (sign, back.lost) {
        (_, 0) => String::new(),
        (Sign::Invoice, n) => format!(", не выставлено: {}", invoices_text(n)),
        (Sign::Unpaid, n) => format!(", без оплаты осталось: {}", invoices_text(n)),
    };
    format!(
        "<b>{} снова принимает оплаты</b>\nСбой длился {}{lost}",
        escape(title),
        outage_text(back.at - started)
    )
}

#[derive(sqlx::FromRow)]
struct TryRow {
    provider: String,
    till: i32,
    client_id: i64,
    created_at: DateTime<Utc>,
    paid_at: Option<DateTime<Utc>>,
    status: String,
    issued: bool,
    failure_reason: Option<String>,
}

#[derive(sqlx::FromRow)]
struct OpenRow {
    id: i64,
    provider: String,
    sign: String,
    started_at: DateTime<Utc>,
    alerted_at: DateTime<Utc>,
}

const DROPPED: [&str; 5] = [
    REPLACED_REASON,
    REPLACED_DISCOUNT_REASON,
    ADMIN_CANCELED_REASON,
    CLIENT_CANCELED_REASON,
    CLIENT_DELETED_REASON,
];

fn dropped(reason: Option<&str>) -> bool {
    reason.is_some_and(|r| DROPPED.contains(&r))
}

const NATIVE: &str = "provider NOT IN ('balance', 'manual') \
     AND COALESCE(method, '') NOT IN ('autorenew', 'renewal') AND NOT provider_payload ? 'imported'";

async fn tries(
    db: &mut impl Db,
    since: DateTime<Utc>,
) -> ServiceResult<BTreeMap<String, Vec<Try>>> {
    debug_assert!(NATIVE.contains(AUTORENEW_METHOD) && NATIVE.contains(RENEWAL_METHOD));
    let rows: Vec<TryRow> = sqlx::query_as(&format!(
        "SELECT provider, till, client_id, created_at, paid_at, status, \
           (pay_url IS NOT NULL OR provider_txid IS NOT NULL) AS issued, failure_reason \
         FROM payments WHERE created_at >= $1 AND {NATIVE} ORDER BY id"
    ))
    .bind(since)
    .fetch_all(db.conn())
    .await?;
    let mut out: BTreeMap<String, Vec<Try>> = BTreeMap::new();
    for row in rows {
        let reason = row.failure_reason.as_deref();
        let shop = Shop::new(&row.provider, sn_store::till(row.till)?);
        out.entry(shop.key()).or_default().push(Try {
            client: row.client_id,
            at: row.created_at,
            paid_at: row.paid_at,
            dropped: dropped(reason),
            outcome: outcome(&row.status, row.issued || row.paid_at.is_some(), reason),
        });
    }
    Ok(out)
}

async fn first_paid(db: &mut impl Db, shop: Shop<'_>) -> ServiceResult<Option<DateTime<Utc>>> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT paid_at FROM payments WHERE provider = $1 AND till = $2 AND paid_at IS NOT NULL AND {NATIVE} \
         ORDER BY id LIMIT 1"
    ))
    .bind(shop.provider)
    .bind(shop.till.number())
    .fetch_optional(db.conn())
    .await?)
}

async fn usual(
    db: &mut impl Db,
    shop: Shop<'_>,
    now: DateTime<Utc>,
) -> ServiceResult<Option<Usual>> {
    type Row = (i64, i64, Option<DateTime<Utc>>, Option<f64>);
    let (clients, paid, since, wait): Row = sqlx::query_as(&format!(
        "SELECT count(*)::bigint, (count(*) FILTER (WHERE d.paid))::bigint, min(d.first), \
           percentile_cont(0.9) WITHIN GROUP (ORDER BY d.wait)::float8 \
         FROM (SELECT client_id, date_trunc('day', created_at) AS day, bool_or(paid_at IS NOT NULL) AS paid, \
                 min(paid_at) AS first, \
                 min(extract(epoch FROM paid_at - created_at)) AS wait \
               FROM payments WHERE provider = $1 AND till = $5 AND created_at >= $2 AND created_at < $3 AND {NATIVE} \
                 AND (pay_url IS NOT NULL OR provider_txid IS NOT NULL) \
                 AND (paid_at IS NOT NULL OR failure_reason IS NULL OR NOT failure_reason = ANY($4)) \
               GROUP BY 1, 2) d"
    ))
    .bind(shop.provider)
    .bind(now - Duration::days(USUAL_DAYS))
    .bind(now - Duration::hours(LOOK_HOURS))
    .bind(DROPPED.map(str::to_string).to_vec())
    .bind(shop.till.number())
    .fetch_one(db.conn())
    .await?;
    Ok(since.map(|since| Usual {
        clients,
        paid,
        since,
        wait_seconds: wait.unwrap_or(0.0),
    }))
}

impl AlertsOps<'_> {
    fn provider_title(&self, key: &str) -> String {
        let shop = Shop::parse_key(key);
        let title = self
            .services
            .payment_titles()
            .into_iter()
            .find(|t| t.provider == shop.provider)
            .map_or_else(|| shop.provider.to_string(), |t| t.title);
        shop.till.named(&title)
    }

    fn provider_live(&self, key: &str) -> bool {
        let registry = self.services.payments();
        let shop = Shop::parse_key(key);
        registry.open_tills(shop.provider).contains(&shop.till)
            && Currency::ALL
                .into_iter()
                .any(|currency| registry.is_available(shop, currency))
    }

    pub(super) async fn payments_down(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let now = self.services.now();
        let mut tx = self.services.store().begin().await?;
        if !config.route(AlertKind::PaymentsDown).on {
            sqlx::query(
                "UPDATE payment_outages SET ended_at = greatest($1, started_at) WHERE ended_at IS NULL",
            )
            .bind(now)
            .execute(tx.conn())
            .await?;
            tx.commit().await?;
            return Ok(Vec::new());
        }
        if !tx.try_lock(LockSpace::Alerts, LOCK_PAYMENTS).await? {
            return Ok(Vec::new());
        }
        let open: Vec<OpenRow> = sqlx::query_as(
            "SELECT id, provider, sign, started_at, alerted_at FROM payment_outages \
             WHERE ended_at IS NULL ORDER BY id",
        )
        .fetch_all(tx.conn())
        .await?;
        let mut since = now - Duration::hours(LOOK_HOURS);
        for row in &open {
            since = since.min(row.started_at.max(now - Duration::days(OPEN_DAYS)));
        }
        let all = tries(&mut tx, since).await?;
        let offset = self.services.settings().remna_offset();
        let none = Vec::new();
        let mut down = Vec::new();
        let mut up = Vec::new();
        for row in &open {
            let seen = all.get(&row.provider).unwrap_or(&none);
            let sign = Sign::parse(&row.sign);
            let stale = now - row.alerted_at >= Duration::days(OPEN_DAYS);
            let ended = match self.provider_live(&row.provider) && !stale {
                false => Some(now),
                true => back(sign, seen, row.started_at, row.alerted_at).map(|found| {
                    up.push(back_text(
                        &self.provider_title(&row.provider),
                        sign,
                        row.started_at,
                        &found,
                    ));
                    found.at
                }),
            };
            if let Some(at) = ended {
                sqlx::query(
                    "UPDATE payment_outages SET ended_at = greatest($2, started_at) WHERE id = $1",
                )
                .bind(row.id)
                .bind(at)
                .execute(tx.conn())
                .await?;
            }
        }
        let quiet: BTreeSet<String> = sqlx::query_scalar::<_, String>(
            "SELECT provider FROM payment_outages WHERE ended_at IS NULL OR ended_at > $1",
        )
        .bind(now - Duration::minutes(QUIET_MINUTES))
        .fetch_all(tx.conn())
        .await?
        .into_iter()
        .chain(open.iter().map(|row| row.provider.clone()))
        .collect();
        for (provider, seen) in &all {
            if quiet.contains(provider) || !self.provider_live(provider) {
                continue;
            }
            let recent: Vec<Try> = seen
                .iter()
                .filter(|one| one.at >= now - Duration::hours(LOOK_HOURS))
                .cloned()
                .collect();
            let refused = refusals(&recent, now);
            if refused.is_none() && !suspicious(&recent, now) {
                continue;
            }
            let found = match refused {
                Some(found) => {
                    let settled = first_paid(&mut tx, Shop::parse_key(provider))
                        .await?
                        .is_some_and(|at| now - at >= Duration::hours(SETTLED_FIRST_HOURS));
                    settled.then(|| {
                        (
                            Sign::Invoice,
                            found.since,
                            refused_text(&self.provider_title(provider), &found, offset, now),
                        )
                    })
                }
                None => usual(&mut tx, Shop::parse_key(provider), now)
                    .await?
                    .and_then(|usual| unpaid(&recent, &usual, now))
                    .map(|found| {
                        (
                            Sign::Unpaid,
                            found.since,
                            unpaid_text(&self.provider_title(provider), &found, offset, now),
                        )
                    }),
            };
            let Some((sign, started, text)) = found else {
                continue;
            };
            let kept = sqlx::query(
                "INSERT INTO payment_outages (provider, sign, started_at, alerted_at) \
                 VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
            )
            .bind(provider)
            .bind(sign.as_str())
            .bind(started)
            .bind(now)
            .execute(tx.conn())
            .await?;
            if kept.rows_affected() > 0 {
                down.push(text);
            }
        }
        tx.commit().await?;
        let alert = |html: String| Alert {
            kind: AlertKind::PaymentsDown,
            html,
            path: PAYMENTS_PATH.to_string(),
        };
        let rest = down.len().saturating_sub(PER_KIND);
        let mut out: Vec<Alert> = down.into_iter().take(PER_KIND).map(alert).collect();
        if rest > 0 {
            out.push(summary(AlertKind::PaymentsDown, rest));
        }
        out.extend(up.into_iter().map(alert));
        Ok(out)
    }
}
