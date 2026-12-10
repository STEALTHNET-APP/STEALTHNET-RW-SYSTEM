use super::auto::Trigger;
use super::{BroadcastError, Lane, invalid, rejected, store};
use crate::catalog::promo::PromoKind;
use crate::catalog::{db_now, installation_currency, prize, promo, referral};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use chrono::{DateTime, Duration, FixedOffset, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::bot_content::{escape, normalize_markup};
use sn_domain::client::Locale;
use sn_domain::format::{money_compact, money_compact_in};
use sn_domain::ids::ClientId;
use sn_domain::module::ModuleId;
use sn_domain::money::{Currency, Money};
use sn_domain::promotion::until_text;
use sn_store::{Db, LockSpace, StoreError, StoreResult};
use std::collections::HashMap;

pub const PERCENT_MAX: u16 = promo::SALE_PERCENT_MAX as u16;
pub const AMOUNT_MAX: i64 = 1_000_000;
pub const DAYS_MAX: u16 = 90;
pub const REPEAT_MAX: u16 = 365;
pub const WAITING: &str =
    "Модуль «Промокоды» выключен. Пока его не включат, правило не срабатывает";

const PROMO: &str = "promo";
const DISCOUNT: &str = "discount";
const UNTIL: &str = "until";
const PLACES: [&str; 3] = [PROMO, DISCOUNT, UNTIL];

const RULE_OFF: &str = "Правило выключено до отправки";
const PROMO_OFF: &str = "Промокод в правиле выключен до отправки";
const LOST: &str = "Промокод для клиента не подготовлен";
const CLOSED: &str = "Аккаунт клиента закрыт или заблокирован";
const STOPPED: &str = "Клиент остановил бота до отправки";
const UNSUBSCRIBED: &str = "Клиент отписался до отправки";
const BOUGHT: &str = "Клиент купил подписку до отправки";
const SUBSCRIBED: &str = "У клиента уже есть подписка";
const HAS_CODE: &str = "У клиента уже есть промокод";
const SPENT: &str = "Промокод уже использован или выключен";
const OTHER_CURRENCY: &str = "Промокод выдан в прежней валюте сервиса";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RulePromo {
    pub percent: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<Money>,
    pub days: u16,
    pub repeat_days: u16,
}

impl Default for RulePromo {
    fn default() -> Self {
        RulePromo {
            percent: 20,
            amount: None,
            days: 7,
            repeat_days: 90,
        }
    }
}

impl RulePromo {
    pub fn checked(self) -> Result<Self, BroadcastError> {
        if !(1..=PERCENT_MAX).contains(&self.percent) {
            return Err(invalid(format!("Промокод: скидка от 1 до {PERCENT_MAX}%")));
        }
        if let Some(amount) = self.amount {
            let most = AMOUNT_MAX * amount.currency.minor_per_unit();
            if !(1..=most).contains(&amount.minor) {
                return Err(invalid(format!(
                    "Промокод: сумма скидки больше нуля и не больше {}",
                    money_compact(Money::new(most, amount.currency))
                )));
            }
            if amount.minor % amount.currency.rounding_step() != 0 {
                return Err(invalid("Промокод: в рублях сумма скидки — без копеек"));
            }
        }
        if !(1..=DAYS_MAX).contains(&self.days) {
            return Err(invalid(format!(
                "Промокод: срок действия от 1 до {DAYS_MAX} дней"
            )));
        }
        if !(1..=REPEAT_MAX).contains(&self.repeat_days) {
            return Err(invalid(format!(
                "Промокод: новый код не чаще раза в 1–{REPEAT_MAX} дней"
            )));
        }
        Ok(self)
    }

    pub const fn discount(&self) -> Discount {
        Discount::of(self.percent, self.amount)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discount {
    Percent(u16),
    Amount(Money),
}

impl Discount {
    pub const fn of(percent: u16, amount: Option<Money>) -> Self {
        match amount {
            Some(amount) => Discount::Amount(amount),
            None => Discount::Percent(percent),
        }
    }

    pub fn shown(self, locale: Locale) -> String {
        match self {
            Discount::Percent(percent) => format!("{percent}%"),
            Discount::Amount(amount) => money_compact_in(amount, locale),
        }
    }

    fn kind(self) -> PromoKind {
        match self {
            Discount::Percent(percent) => PromoKind::Percent {
                percent: u8::try_from(percent).unwrap_or_default(),
            },
            Discount::Amount(amount) => PromoKind::Fixed { amount },
        }
    }

    fn columns(self) -> (Option<i16>, Option<i64>, Option<&'static str>) {
        match self {
            Discount::Percent(percent) => (Some(small(percent)), None, None),
            Discount::Amount(amount) => (None, Some(amount.minor), Some(amount.currency.code())),
        }
    }

    fn mismatch(self, currency: Currency) -> Option<String> {
        let Discount::Amount(amount) = self else {
            return None;
        };
        (amount.currency != currency).then(|| {
            format!(
                "Скидка в правиле — {}, а валюта сервиса теперь {}",
                money_compact(amount),
                match currency {
                    Currency::Rub => "рубли",
                    Currency::Usd => "доллары",
                }
            )
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PromoOptions {
    pub enabled: bool,
    pub currency: Currency,
    pub percent_max: u16,
    pub amount_max: i64,
    pub days_max: u16,
    pub repeat_max: u16,
    pub start: RulePromo,
    pub gift_skips: bool,
}

async fn gift_skips(db: &mut impl Db) -> Result<bool, StoreError> {
    if !super::presets::module_on(db, ModuleId::Referral).await? {
        return Ok(false);
    }
    let terms = referral::terms::current(db).await?;
    Ok(terms.model == referral::Model::Gift && terms.skip_promo)
}

pub async fn options(db: &mut impl Db) -> Result<PromoOptions, StoreError> {
    Ok(PromoOptions {
        enabled: prize::promo_enabled(db).await?,
        currency: installation_currency(db).await?,
        percent_max: PERCENT_MAX,
        amount_max: AMOUNT_MAX,
        days_max: DAYS_MAX,
        repeat_max: REPEAT_MAX,
        start: RulePromo::default(),
        gift_skips: gift_skips(db).await?,
    })
}

pub async fn ready(db: &mut impl Db, promo: &RulePromo) -> Result<(), BroadcastError> {
    if !prize::promo_enabled(db).await? {
        return Err(rejected(
            "broadcast.promo",
            "Модуль «Промокоды» выключен: включите его, чтобы правило отправляло промокоды",
        ));
    }
    fits(db, promo).await
}

async fn mismatch(db: &mut impl Db, discount: Discount) -> StoreResult<Option<String>> {
    Ok(match discount {
        Discount::Percent(_) => None,
        Discount::Amount(_) => discount.mismatch(installation_currency(db).await?),
    })
}

pub async fn fits(db: &mut impl Db, promo: &RulePromo) -> Result<(), BroadcastError> {
    match mismatch(db, promo.discount()).await? {
        Some(reason) => Err(rejected(
            "broadcast.promo_currency",
            format!("{reason}. Укажите сумму заново"),
        )),
        None => Ok(()),
    }
}

pub async fn waits(db: &mut impl Db, promo: &RulePromo) -> StoreResult<Option<String>> {
    if !prize::promo_enabled(db).await? {
        return Ok(Some(WAITING.into()));
    }
    Ok(mismatch(db, promo.discount()).await?.map(|reason| {
        format!("{reason}. Пока в правиле не укажут сумму заново, оно не срабатывает")
    }))
}

pub fn until(now: DateTime<Utc>, days: u16, offset: FixedOffset) -> DateTime<Utc> {
    let end = now + Duration::days(i64::from(days));
    end.with_timezone(&offset)
        .date_naive()
        .succ_opt()
        .and_then(|day| {
            day.and_time(NaiveTime::MIN)
                .and_local_timezone(offset)
                .single()
        })
        .map_or(end, |midnight| midnight.with_timezone(&Utc))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coupon {
    pub code: String,
    pub discount: Discount,
    pub until: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    code: String,
    discount: String,
    until: String,
    locale: Locale,
}

fn place(text: &str) -> Option<&'static str> {
    let rest = text.strip_prefix('{')?;
    PLACES.into_iter().find(|name| {
        rest.strip_prefix(name)
            .is_some_and(|tail| tail.starts_with('}'))
    })
}

fn mono(tag: &str) -> Option<bool> {
    let body = tag.trim_start_matches('<');
    let closing = body.starts_with('/');
    let name: String = body
        .trim_start_matches('/')
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    matches!(name.to_ascii_lowercase().as_str(), "code" | "pre").then_some(!closing)
}

impl Words {
    pub fn new(coupon: &Coupon, locale: Locale, offset: FixedOffset, now: DateTime<Utc>) -> Self {
        Words {
            code: coupon.code.clone(),
            discount: coupon.discount.shown(locale),
            until: until_text(coupon.until, offset, locale, now),
            locale,
        }
    }

    pub fn example(
        promo: &RulePromo,
        locale: Locale,
        offset: FixedOffset,
        now: DateTime<Utc>,
    ) -> Self {
        let code = match locale {
            Locale::Ru => "SALE-ПРИМЕР",
            Locale::En => "SALE-EXAMPLE",
        };
        Words::new(
            &Coupon {
                code: code.into(),
                discount: promo.discount(),
                until: until(now, promo.days, offset),
            },
            locale,
            offset,
            now,
        )
    }

    pub fn longest(promo: &RulePromo, locale: Locale) -> Self {
        Words {
            code: format!("{}{}", promo::SALE_PREFIX, "0".repeat(8)),
            discount: promo.discount().shown(locale),
            until: match locale {
                Locale::Ru => "до 30 сентября 2030".into(),
                Locale::En => "until September 30, 2030".into(),
            },
            locale,
        }
    }

    fn value(&self, name: &str) -> &str {
        match name {
            PROMO => &self.code,
            DISCOUNT => &self.discount,
            _ => &self.until,
        }
    }

    fn line(&self) -> String {
        let code = escape(&self.code);
        match self.locale {
            Locale::Ru => format!(
                "Ваш промокод: <code>{code}</code> — скидка {}, действует {}.",
                self.discount, self.until
            ),
            Locale::En => format!(
                "Your promo code: <code>{code}</code> — {} off, valid {}.",
                self.discount, self.until
            ),
        }
    }

    pub fn plain(&self, text: &str) -> String {
        PLACES.into_iter().fold(text.to_string(), |text, name| {
            text.replace(&format!("{{{name}}}"), self.value(name))
        })
    }

    pub fn html(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len() + 128);
        let mut rest = text;
        let mut depth = 0usize;
        let mut placed = false;
        while let Some(at) = rest.find(['<', '{']) {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            if rest.starts_with('<')
                && let Some(close) = rest.find('>')
            {
                let tag = &rest[..=close];
                match mono(tag) {
                    Some(true) => depth += 1,
                    Some(false) => depth = depth.saturating_sub(1),
                    None => {}
                }
                out.push_str(&self.plain(tag));
                rest = &rest[close + 1..];
                continue;
            }
            let Some(name) = place(rest) else {
                out.push_str(&rest[..1]);
                rest = &rest[1..];
                continue;
            };
            let value = escape(self.value(name));
            if name == PROMO {
                placed = true;
            }
            if name == PROMO && depth == 0 {
                out.push_str("<code>");
                out.push_str(&value);
                out.push_str("</code>");
            } else {
                out.push_str(&value);
            }
            rest = &rest[name.len() + 2..];
        }
        out.push_str(rest);
        if !placed {
            out.push_str("\n\n");
            out.push_str(&self.line());
        }
        out
    }

    pub fn sample(&self, raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return raw.to_string();
        }
        match normalize_markup(trimmed) {
            Ok(html) => self.html(&html),
            Err(_) => raw.to_string(),
        }
    }
}

pub fn stray<'a>(texts: impl IntoIterator<Item = &'a str>) -> Result<(), BroadcastError> {
    for text in texts {
        let found = PLACES
            .into_iter()
            .find(|name| text.contains(&format!("{{{name}}}")));
        if let Some(name) = found {
            return Err(invalid(format!(
                "Текст: на месте {{{name}}} должны быть данные промокода, а «Промокод» в правиле выключен. \
                 Включите его или уберите {{{name}}}"
            )));
        }
    }
    Ok(())
}

pub async fn set(db: &mut impl Db, rule: i64, promo: Option<&RulePromo>) -> StoreResult<()> {
    let Some(promo) = promo else {
        sqlx::query("DELETE FROM auto_broadcast_promos WHERE rule_id = $1")
            .bind(rule)
            .execute(db.conn())
            .await?;
        return Ok(());
    };
    let (_, amount, currency) = promo.discount().columns();
    sqlx::query(
        "INSERT INTO auto_broadcast_promos (rule_id, percent, days, repeat_days, amount_minor, currency) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (rule_id) DO UPDATE SET percent = EXCLUDED.percent, days = EXCLUDED.days, \
         repeat_days = EXCLUDED.repeat_days, amount_minor = EXCLUDED.amount_minor, \
         currency = EXCLUDED.currency",
    )
    .bind(rule)
    .bind(small(promo.percent))
    .bind(small(promo.days))
    .bind(small(promo.repeat_days))
    .bind(amount)
    .bind(currency)
    .execute(db.conn())
    .await?;
    Ok(())
}

fn small(value: u16) -> i16 {
    i16::try_from(value).unwrap_or(i16::MAX)
}

fn unspent(promo: &str, now: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM promo_codes up WHERE up.id = {promo} AND up.active \
         AND (up.valid_until IS NULL OR up.valid_until > {now}) \
         AND NOT EXISTS (SELECT 1 FROM promo_redemptions ur WHERE ur.promo_id = up.id AND ur.status = 'used'))"
    )
}

pub fn vacant(client: &str, repeat_days: u16) -> String {
    format!(
        " AND NOT EXISTS (SELECT 1 FROM auto_broadcast_codes w WHERE w.client_id = {client} \
         AND (w.state = 'waiting' OR (w.state IN ('issued', 'sent') \
             AND (w.issued_at > $1 - make_interval(days => {repeat_days}) OR {unspent}))))",
        unspent = unspent("w.promo_id", "$1")
    )
}

pub async fn reserve(
    db: &mut impl Db,
    batch: i64,
    rule: i64,
    promo: &RulePromo,
    clients: &[ClientId],
) -> StoreResult<Vec<i64>> {
    let mut ids: Vec<i64> = clients.iter().map(|client| client.0).collect();
    ids.sort_unstable();
    ids.dedup();
    let (_, amount, currency) = promo.discount().columns();
    Ok(sqlx::query_scalar(
        "INSERT INTO auto_broadcast_codes (broadcast_id, client_id, rule_id, percent, days, amount_minor, currency) \
         SELECT $1, t.c, $2, $3, $4, $6, $7 FROM unnest($5::bigint[]) AS t(c) \
         ON CONFLICT DO NOTHING RETURNING client_id",
    )
    .bind(batch)
    .bind(rule)
    .bind(small(promo.percent))
    .bind(small(promo.days))
    .bind(&ids)
    .bind(amount)
    .bind(currency)
    .fetch_all(db.conn())
    .await?)
}

pub async fn close(db: &mut impl Db, rule: Option<i64>) -> StoreResult<u64> {
    Ok(sqlx::query(
        "WITH closed AS ( \
             UPDATE auto_broadcast_codes k SET state = CASE WHEN k.state = 'issued' AND EXISTS ( \
                 SELECT 1 FROM broadcast_recipients r WHERE r.broadcast_id = k.broadcast_id \
                     AND r.client_id = k.client_id \
                     AND (r.state = 'sent' OR (r.state = 'failed' AND r.error = $2))) \
                 THEN 'sent' ELSE 'dropped' END \
             WHERE k.state IN ('waiting', 'issued') AND ($1::bigint IS NULL OR k.rule_id = $1) \
             AND NOT EXISTS (SELECT 1 FROM broadcast_recipients r WHERE r.broadcast_id = k.broadcast_id \
                 AND r.client_id = k.client_id AND r.state IN ('pending', 'sending')) \
             RETURNING k.state, k.promo_id) \
         UPDATE promo_codes p SET active = false, disabled_at = COALESCE(p.disabled_at, now()) \
         FROM closed c WHERE c.state = 'dropped' AND p.id = c.promo_id AND p.active",
    )
    .bind(rule)
    .bind(store::INTERRUPTED)
    .execute(db.conn())
    .await?
    .rows_affected())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct PromoCount {
    pub issued: i64,
    pub used: i64,
}

pub async fn counts(db: &mut impl Db, rules: &[i64]) -> StoreResult<HashMap<i64, PromoCount>> {
    let rows: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT k.rule_id, count(*), count(*) FILTER (WHERE EXISTS (SELECT 1 FROM promo_redemptions r \
             WHERE r.promo_id = k.promo_id AND r.status = 'used')) \
         FROM auto_broadcast_codes k WHERE k.rule_id = ANY($1) AND k.state IN ('issued', 'sent') \
         GROUP BY k.rule_id",
    )
    .bind(rules)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(rule, issued, used)| (rule, PromoCount { issued, used }))
        .collect())
}

pub async fn marked(db: &mut impl Db, broadcast: i64) -> StoreResult<Option<Locale>> {
    let locale: Option<Option<String>> = sqlx::query_scalar(
        "SELECT b.rule_locale FROM broadcasts b WHERE b.id = $1 \
         AND EXISTS (SELECT 1 FROM auto_broadcast_codes k WHERE k.broadcast_id = b.id)",
    )
    .bind(broadcast)
    .fetch_optional(db.conn())
    .await?;
    Ok(locale.map(|value| {
        value
            .and_then(|value| Locale::parse(&value).ok())
            .unwrap_or_default()
    }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer {
    Code(Coupon),
    Skip(&'static str),
    Hold,
}

#[derive(sqlx::FromRow)]
struct OfferRow {
    state: String,
    percent: i16,
    amount_minor: Option<i64>,
    currency: Option<String>,
    rule_percent: Option<i16>,
    rule_amount: Option<i64>,
    rule_currency: Option<String>,
    days: i16,
    trigger: String,
    running: bool,
    offered: bool,
    alive: bool,
    stopped: bool,
    unsubscribed: bool,
    bought: bool,
    subscribed: bool,
    other: bool,
    code: Option<String>,
    valid_until: Option<DateTime<Utc>>,
    unspent: bool,
}

impl OfferRow {
    fn waiting(&self) -> bool {
        self.state == "waiting"
    }

    fn trigger(&self) -> Option<Trigger> {
        Trigger::parse(&self.trigger)
    }

    fn own(&self) -> StoreResult<Discount> {
        stored(self.percent, self.amount_minor, self.currency.as_deref())
    }

    fn rule(&self) -> StoreResult<Option<Discount>> {
        self.rule_percent
            .map(|percent| stored(percent, self.rule_amount, self.rule_currency.as_deref()))
            .transpose()
    }

    fn discount(&self, currency: Currency) -> StoreResult<Option<Discount>> {
        let fits = |discount: &Discount| discount.mismatch(currency).is_none();
        let own = self.own()?;
        if fits(&own) {
            return Ok(Some(own));
        }
        Ok(self.rule()?.filter(|rule| self.waiting() && fits(rule)))
    }

    fn refusal(&self, lane: Lane) -> Option<&'static str> {
        if !self.running {
            return Some(RULE_OFF);
        }
        if !self.alive {
            return Some(CLOSED);
        }
        if lane == Lane::Bot && self.stopped {
            return Some(STOPPED);
        }
        if lane == Lane::Email && self.unsubscribed {
            return Some(UNSUBSCRIBED);
        }
        if self.bought {
            return Some(BOUGHT);
        }
        if self.subscribed && self.trigger().is_some_and(Trigger::without_subscription) {
            return Some(SUBSCRIBED);
        }
        if self.waiting() {
            if !self.offered {
                return Some(PROMO_OFF);
            }
            return self.other.then_some(HAS_CODE);
        }
        match self.state.as_str() {
            "issued" | "sent" if self.unspent => None,
            "issued" | "sent" => Some(SPENT),
            _ => Some(LOST),
        }
    }
}

fn stored(percent: i16, minor: Option<i64>, currency: Option<&str>) -> StoreResult<Discount> {
    let amount = match (minor, currency) {
        (Some(minor), Some(currency)) => Some(Money::new(minor, Currency::parse(currency)?)),
        _ => None,
    };
    Ok(Discount::of(
        u16::try_from(percent).unwrap_or_default(),
        amount,
    ))
}

async fn offer_row(
    db: &mut impl Db,
    broadcast: i64,
    client: ClientId,
) -> StoreResult<Option<OfferRow>> {
    let sql = format!(
        "SELECT k.state, k.percent, k.amount_minor, k.currency, x.percent AS rule_percent, \
             x.amount_minor AS rule_amount, x.currency AS rule_currency, k.days, a.trigger, \
             (a.enabled AND a.deleted_at IS NULL) AS running, \
             x.rule_id IS NOT NULL AS offered, \
             (c.deleted_at IS NULL AND c.status = 'active') AS alive, \
             c.bot_unreachable AS stopped, \
             EXISTS (SELECT 1 FROM broadcast_recipients r JOIN broadcast_unsubscribes u ON u.email = r.email \
                 WHERE r.broadcast_id = k.broadcast_id AND r.client_id = k.client_id) AS unsubscribed, \
             EXISTS (SELECT 1 FROM orders o WHERE o.client_id = k.client_id AND o.paid_at >= k.created_at \
                 AND o.kind IN ('new', 'renewal', 'change')) AS bought, \
             EXISTS (SELECT 1 FROM subscriptions s WHERE s.client_id = k.client_id AND s.ended_at IS NULL \
                 AND s.remna_missing_at IS NULL AND s.expire_at > now() \
                 AND (s.status IS NULL OR s.status IN ('active', 'limited'))) AS subscribed, \
             EXISTS (SELECT 1 FROM auto_broadcast_codes w WHERE w.client_id = k.client_id \
                 AND w.broadcast_id <> k.broadcast_id AND w.state IN ('issued', 'sent') \
                 AND (w.issued_at > now() - make_interval(days => x.repeat_days::int) OR {other})) AS other, \
             p.code, p.valid_until, COALESCE({mine}, false) AS unspent \
         FROM auto_broadcast_codes k \
         JOIN auto_broadcasts a ON a.id = k.rule_id \
         JOIN clients c ON c.id = k.client_id \
         LEFT JOIN auto_broadcast_promos x ON x.rule_id = k.rule_id \
         LEFT JOIN promo_codes p ON p.id = k.promo_id \
         WHERE k.broadcast_id = $1 AND k.client_id = $2 FOR UPDATE OF k",
        other = unspent("w.promo_id", "now()"),
        mine = unspent("k.promo_id", "now()")
    );
    Ok(sqlx::query_as(&sql)
        .bind(broadcast)
        .bind(client.0)
        .fetch_optional(db.conn())
        .await?)
}

pub async fn offer(
    ctx: &ModuleContext,
    lane: Lane,
    broadcast: i64,
    client: ClientId,
) -> Result<Offer, ModuleError> {
    let mut tx = ctx.store.begin().await?;
    if !prize::promo_enabled(&mut tx).await? {
        return Ok(Offer::Hold);
    }
    tx.lock(LockSpace::Client, client.0).await?;
    let Some(row) = offer_row(&mut tx, broadcast, client).await? else {
        return Ok(Offer::Skip(LOST));
    };
    if let Some(reason) = row.refusal(lane) {
        return Ok(Offer::Skip(reason));
    }
    let Some(discount) = row.discount(installation_currency(&mut tx).await?)? else {
        return Ok(if row.waiting() {
            Offer::Hold
        } else {
            Offer::Skip(OTHER_CURRENCY)
        });
    };
    if let (false, Some(code), Some(until)) = (row.waiting(), &row.code, row.valid_until) {
        return Ok(Offer::Code(Coupon {
            code: code.clone(),
            discount,
            until,
        }));
    }
    let now = db_now(&mut tx).await?;
    let until = until(
        now,
        u16::try_from(row.days).unwrap_or_default(),
        ctx.core.core_settings().remna_offset(),
    );
    let note = format!(
        "Авторассылка «{}», клиент #{}",
        row.trigger().map_or("", Trigger::title),
        client.0
    );
    let code = promo::issue_sale(&mut tx, discount.kind(), until, &note, client).await?;
    let (percent, amount, currency) = discount.columns();
    sqlx::query(
        "UPDATE auto_broadcast_codes SET state = 'issued', promo_id = $3, issued_at = $4, \
         percent = COALESCE($5, percent), amount_minor = $6, currency = $7 \
         WHERE broadcast_id = $1 AND client_id = $2",
    )
    .bind(broadcast)
    .bind(client.0)
    .bind(code.id)
    .bind(now)
    .bind(percent)
    .bind(amount)
    .bind(currency)
    .execute(tx.conn())
    .await
    .map_err(StoreError::from)?;
    tx.commit().await?;
    Ok(Offer::Code(Coupon {
        code: code.code,
        discount,
        until,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(locale: Locale) -> Words {
        Words::new(
            &Coupon {
                code: "SALE-AB23CD45".into(),
                discount: Discount::Percent(20),
                until: "2026-12-17T21:00:00Z".parse().unwrap(),
            },
            locale,
            FixedOffset::east_opt(3 * 3600).unwrap(),
            "2026-12-10T12:00:00Z".parse().unwrap(),
        )
    }

    #[test]
    fn код_встаёт_на_место_подстановки_и_копируется_нажатием() {
        let ru = words(Locale::Ru);
        assert_eq!(
            ru.html("Скидка {discount}: {promo}, {until}"),
            "Скидка 20%: <code>SALE-AB23CD45</code>, до 17\u{a0}декабря"
        );
        assert_eq!(
            ru.plain("{discount} по коду {promo} {until}"),
            "20% по коду SALE-AB23CD45 до 17\u{a0}декабря"
        );
        assert_eq!(
            words(Locale::En).html("Use <b>{promo}</b>, valid {until}"),
            "Use <b><code>SALE-AB23CD45</code></b>, valid until December\u{a0}17"
        );
    }

    #[test]
    fn без_подстановки_код_добавляется_в_конец_на_языке_сообщения() {
        assert_eq!(
            words(Locale::Ru).html("Возвращайтесь"),
            "Возвращайтесь\n\nВаш промокод: <code>SALE-AB23CD45</code> — скидка 20%, действует до 17\u{a0}декабря."
        );
        assert_eq!(
            words(Locale::En).html("Come back"),
            "Come back\n\nYour promo code: <code>SALE-AB23CD45</code> — 20% off, valid until December\u{a0}17."
        );
    }

    #[test]
    fn код_не_вкладывается_в_готовый_моноширинный_текст_и_в_адрес_ссылки() {
        let ru = words(Locale::Ru);
        assert_eq!(
            ru.html("<code>{promo}</code>"),
            "<code>SALE-AB23CD45</code>"
        );
        assert_eq!(
            ru.html("<pre><code class=\"language-x\">{promo}</code></pre> {promo}"),
            "<pre><code class=\"language-x\">SALE-AB23CD45</code></pre> <code>SALE-AB23CD45</code>"
        );
        let linked = ru.html("<a href=\"https://example.com/?p={promo}\">тут</a>");
        assert!(
            linked.starts_with("<a href=\"https://example.com/?p=SALE-AB23CD45\">тут</a>\n\n"),
            "{linked}"
        );
        assert_eq!(
            ru.html("{promo} {имя} {code} { {promo"),
            "<code>SALE-AB23CD45</code> {имя} {code} { {promo"
        );
    }

    #[test]
    fn срок_считается_до_конца_последнего_дня() {
        let moscow = FixedOffset::east_opt(3 * 3600).unwrap();
        let now: DateTime<Utc> = "2026-12-10T12:00:00Z".parse().unwrap();
        assert_eq!(
            until(now, 7, moscow),
            "2026-12-17T21:00:00Z".parse::<DateTime<Utc>>().unwrap()
        );
        let late: DateTime<Utc> = "2026-12-10T22:30:00Z".parse().unwrap();
        assert_eq!(
            until(late, 1, moscow),
            "2026-12-12T21:00:00Z".parse::<DateTime<Utc>>().unwrap()
        );
        assert!(until(now, 1, moscow) >= now + Duration::days(1));
    }

    #[test]
    fn пределы_скидки_срока_и_повтора() {
        let start = RulePromo::default();
        assert_eq!((start.percent, start.days, start.repeat_days), (20, 7, 90));
        assert!(start.checked().is_ok());
        for (percent, days, repeat_days, fits) in [
            (1, 1, 1, true),
            (90, 90, 365, true),
            (0, 7, 90, false),
            (91, 7, 90, false),
            (100, 7, 90, false),
            (20, 0, 90, false),
            (20, 91, 90, false),
            (20, 7, 0, false),
            (20, 7, 366, false),
        ] {
            let promo = RulePromo {
                percent,
                days,
                repeat_days,
                ..start
            };
            assert_eq!(promo.checked().is_ok(), fits, "{promo:?}");
        }
        assert_eq!(
            serde_json::from_str::<RulePromo>("{}").unwrap(),
            RulePromo::default()
        );
    }

    #[test]
    fn подстановка_без_включённого_промокода_не_сохраняется() {
        assert!(stray(["Привет", "{имя}", "{code}"]).is_ok());
        for text in ["{promo}", "скидка {discount}", "{until}"] {
            let err = stray(["Привет", text]).unwrap_err().to_string();
            assert!(err.contains("«Промокод» в правиле выключен"), "{err}");
        }
    }
}
