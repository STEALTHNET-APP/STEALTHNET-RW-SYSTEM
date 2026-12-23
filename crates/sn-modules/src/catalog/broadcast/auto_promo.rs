use super::auto::Trigger;
use super::{BroadcastError, Lane, auto_tariff, invalid, rejected, store};
use crate::catalog::promo::PromoKind;
use crate::catalog::{db_now, installation_currency, prize, promo, referral};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use chrono::{DateTime, Duration, FixedOffset, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::bot_content::{escape, normalize_markup};
use sn_domain::client::Locale;
use sn_domain::client_discount::ClientDiscountDraft;
use sn_domain::format::{money_compact, money_compact_in};
use sn_domain::ids::ClientId;
use sn_domain::module::ModuleId;
use sn_domain::money::{Currency, Money};
use sn_domain::promotion::until_text;
use sn_store::{
    Db, DiscountSource, LockSpace, NewClientDiscount, StoreError, StoreResult, Tx, discount_live,
    discount_used,
};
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
const PERSONAL_OFF: &str = "Личная скидка в правиле выключена до отправки";
const LOST: &str = "Промокод для клиента не подготовлен";
const CLOSED: &str = "Аккаунт клиента закрыт или заблокирован";
const STOPPED: &str = "Клиент остановил бота до отправки";
const UNSUBSCRIBED: &str = "Клиент отписался до отправки";
const BOUGHT: &str = "Клиент купил подписку до отправки";
const SUBSCRIBED: &str = "У клиента уже есть подписка";
const HAS_CODE: &str = "У клиента уже есть промокод";
const HAS_OFFER: &str = "Клиент недавно уже получал скидку";
const COVERED: &str = "У клиента уже есть личная скидка не меньше";
const SPENT: &str = "Промокод уже использован или выключен";
const PERSONAL_SPENT: &str = "Личная скидка уже использована или отозвана";
const OTHER_CURRENCY: &str = "Промокод выдан в прежней валюте сервиса";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Personal {
    pub once: bool,
}

impl Default for Personal {
    fn default() -> Self {
        Personal { once: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RulePromo {
    pub percent: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<Money>,
    pub days: u16,
    pub repeat_days: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub personal: Option<Personal>,
}

impl Default for RulePromo {
    fn default() -> Self {
        RulePromo {
            percent: 20,
            amount: None,
            days: 7,
            repeat_days: 90,
            personal: None,
        }
    }
}

impl RulePromo {
    fn checked_personal(self) -> Result<Self, BroadcastError> {
        if self.amount.is_some() {
            return Err(invalid("Личная скидка бывает только в процентах"));
        }
        if !(1..=PERCENT_MAX).contains(&self.percent) {
            return Err(invalid(format!("Личная скидка — от 1 до {PERCENT_MAX}%")));
        }
        if self.days > DAYS_MAX {
            return Err(invalid(format!(
                "Личная скидка: срок от 1 до {DAYS_MAX} дней или без срока"
            )));
        }
        if !(1..=REPEAT_MAX).contains(&self.repeat_days) {
            return Err(invalid(format!(
                "Личная скидка: новая не чаще раза в 1–{REPEAT_MAX} дней"
            )));
        }
        Ok(self)
    }

    pub fn checked(self) -> Result<Self, BroadcastError> {
        if self.personal.is_some() {
            return self.checked_personal();
        }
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

    fn once(&self) -> bool {
        self.personal.is_none_or(|personal| personal.once)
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
    if promo.personal.is_none() && !prize::promo_enabled(db).await? {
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
    if promo.personal.is_none() && !prize::promo_enabled(db).await? {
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

fn ends(now: DateTime<Utc>, days: u16, offset: FixedOffset) -> Option<DateTime<Utc>> {
    (days > 0).then(|| until(now, days, offset))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coupon {
    pub code: Option<String>,
    pub discount: Discount,
    pub until: Option<DateTime<Utc>>,
    pub once: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    code: Option<String>,
    discount: String,
    until: Option<String>,
    once: bool,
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
            until: coupon
                .until
                .map(|until| until_text(until, offset, locale, now)),
            once: coupon.once,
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
                code: promo.personal.is_none().then(|| code.to_string()),
                discount: promo.discount(),
                until: ends(now, promo.days, offset),
                once: promo.once(),
            },
            locale,
            offset,
            now,
        )
    }

    pub fn longest(promo: &RulePromo, locale: Locale) -> Self {
        Words {
            code: promo
                .personal
                .is_none()
                .then(|| format!("{}{}", promo::SALE_PREFIX, "0".repeat(8))),
            discount: promo.discount().shown(locale),
            until: (promo.days > 0).then(|| match locale {
                Locale::Ru => "до 30 сентября 2030".into(),
                Locale::En => "until September 30, 2030".into(),
            }),
            once: promo.once(),
            locale,
        }
    }

    fn value(&self, name: &str) -> &str {
        match name {
            PROMO => self.code.as_deref().unwrap_or_default(),
            DISCOUNT => &self.discount,
            _ => self.until.as_deref().unwrap_or_default(),
        }
    }

    fn line(&self) -> String {
        let Some(code) = &self.code else {
            return self.personal_line();
        };
        let (code, until) = (escape(code), self.value(UNTIL));
        match self.locale {
            Locale::Ru => format!(
                "Ваш промокод: <code>{code}</code> — скидка {}, действует {until}.",
                self.discount
            ),
            Locale::En => format!(
                "Your promo code: <code>{code}</code> — {} off, valid {until}.",
                self.discount
            ),
        }
    }

    fn personal_line(&self) -> String {
        let discount = &self.discount;
        match self.locale {
            Locale::Ru => {
                let uses = if self.once {
                    "на одну оплату подписки"
                } else {
                    "на все оплаты подписки"
                };
                let term = self
                    .until
                    .as_ref()
                    .map_or(String::new(), |until| format!(", действует {until}"));
                format!("У вас личная скидка {discount} {uses}{term}. Она применится сама.")
            }
            Locale::En => {
                let uses = if self.once {
                    "on one subscription payment"
                } else {
                    "on every subscription payment"
                };
                let term = self
                    .until
                    .as_ref()
                    .map_or(String::new(), |until| format!(", valid {until}"));
                format!(
                    "You have a personal discount of {discount} {uses}{term}. It applies automatically."
                )
            }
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
        let main = if self.code.is_some() { PROMO } else { DISCOUNT };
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
            if name == main {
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
                "Текст: на месте {{{name}}} должны быть данные скидки, а в правиле её нет. \
                 Выберите промокод или личную скидку либо уберите {{{name}}}"
            )));
        }
    }
    Ok(())
}

pub fn misplaced<'a>(
    promo: &RulePromo,
    texts: impl IntoIterator<Item = &'a str>,
) -> Result<(), BroadcastError> {
    if promo.personal.is_none() {
        return Ok(());
    }
    for text in texts {
        if text.contains("{promo}") {
            return Err(invalid(
                "Текст: у личной скидки нет промокода, она применяется сама. Уберите {promo}",
            ));
        }
        if promo.days == 0 && text.contains("{until}") {
            return Err(invalid(
                "Текст: скидка без срока, и на месте {until} писать нечего. Уберите {until} или укажите срок",
            ));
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
        "INSERT INTO auto_broadcast_promos \
             (rule_id, percent, days, repeat_days, amount_minor, currency, personal, once) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
         ON CONFLICT (rule_id) DO UPDATE SET percent = EXCLUDED.percent, days = EXCLUDED.days, \
         repeat_days = EXCLUDED.repeat_days, amount_minor = EXCLUDED.amount_minor, \
         currency = EXCLUDED.currency, personal = EXCLUDED.personal, once = EXCLUDED.once",
    )
    .bind(rule)
    .bind(small(promo.percent))
    .bind(small(promo.days))
    .bind(small(promo.repeat_days))
    .bind(amount)
    .bind(currency)
    .bind(promo.personal.is_some())
    .bind(promo.once())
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

fn covered(client: &str, percent: &str, days: &str, once: &str, now: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM client_discounts cd WHERE cd.client_id = {client} \
         AND cd.percent >= {percent} AND cardinality(cd.tariff_ids) = 0 AND ((NOT cd.once AND cd.payments IS NULL) OR {once}) \
         AND (cd.ends_at IS NULL OR ({days} > 0 AND cd.ends_at >= {now} + make_interval(days => {days}))) \
         AND {live})",
        live = discount_live("cd", now)
    )
}

pub fn spent(broadcast: &str, client: &str, now: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM auto_broadcast_codes sk WHERE sk.broadcast_id = {broadcast} \
         AND sk.client_id = {client} AND NOT CASE WHEN sk.personal \
             THEN EXISTS (SELECT 1 FROM client_discounts sd WHERE sd.id = sk.discount_id AND {live}) \
             ELSE {unspent} END)",
        live = discount_live("sd", now),
        unspent = unspent("sk.promo_id", now)
    )
}

pub fn vacant(client: &str, promo: &RulePromo) -> String {
    format!(" AND {}", free(client, promo))
}

pub fn vacant_or_shared(promo: &RulePromo, shared: &str) -> String {
    format!(
        " AND ({free} OR ({shared} AND EXISTS ( \
             SELECT 1 FROM auto_broadcast_codes h \
             JOIN auto_broadcast_tariffs ht ON ht.broadcast_id = h.broadcast_id AND ht.client_id = h.client_id \
             WHERE h.client_id = f.client_id AND h.rule_id = $6 AND {alive} \
             AND NOT EXISTS (SELECT 1 FROM auto_broadcast_tariffs t WHERE t.client_id = h.client_id \
                 AND (t.broadcast_id = h.broadcast_id OR t.code_broadcast_id = h.broadcast_id) \
                 AND t.subscription_id IS NOT DISTINCT FROM f.subscription_id))))",
        free = free("f.client_id", promo),
        alive = alive("h", "$1")
    )
}

fn alive(alias: &str, now: &str) -> String {
    format!(
        "({alias}.state = 'waiting' OR ({alias}.state IN ('issued', 'sent') AND CASE WHEN {alias}.personal \
             THEN EXISTS (SELECT 1 FROM client_discounts hd WHERE hd.id = {alias}.discount_id AND {live}) \
             ELSE {unspent} END))",
        live = discount_live("hd", now),
        unspent = unspent(&format!("{alias}.promo_id"), now)
    )
}

pub async fn held(
    db: &mut impl Db,
    rule: i64,
    clients: &[i64],
    now: DateTime<Utc>,
) -> StoreResult<HashMap<i64, i64>> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(&format!(
        "SELECT DISTINCT ON (h.client_id) h.client_id, h.broadcast_id FROM auto_broadcast_codes h \
         WHERE h.rule_id = $1 AND h.client_id = ANY($2) AND {} \
         ORDER BY h.client_id, h.broadcast_id DESC",
        alive("h", "$3")
    ))
    .bind(rule)
    .bind(clients)
    .bind(now)
    .fetch_all(db.conn())
    .await?;
    Ok(rows.into_iter().collect())
}

fn free(client: &str, promo: &RulePromo) -> String {
    let mut sql = format!(
        "(NOT EXISTS (SELECT 1 FROM auto_broadcast_codes w WHERE w.client_id = {client} \
         AND (w.state = 'waiting' OR (w.state IN ('issued', 'sent') \
             AND (w.issued_at > $1 - make_interval(days => {repeat_days}) OR {unspent}))))",
        repeat_days = promo.repeat_days,
        unspent = unspent("w.promo_id", "$1")
    );
    if promo.amount.is_none() {
        sql.push_str(&format!(
            " AND NOT {}",
            covered(
                client,
                &promo.percent.to_string(),
                &promo.days.to_string(),
                if promo.once() { "true" } else { "false" },
                "$1",
            )
        ));
    }
    sql.push(')');
    sql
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
        "INSERT INTO auto_broadcast_codes \
             (broadcast_id, client_id, rule_id, percent, days, amount_minor, currency, personal, once) \
         SELECT $1, t.c, $2, $3, $4, $6, $7, $8, $9 FROM unnest($5::bigint[]) AS t(c) \
         ON CONFLICT DO NOTHING RETURNING client_id",
    )
    .bind(batch)
    .bind(rule)
    .bind(small(promo.percent))
    .bind(small(promo.days))
    .bind(&ids)
    .bind(amount)
    .bind(currency)
    .bind(promo.personal.is_some())
    .bind(promo.once())
    .fetch_all(db.conn())
    .await?)
}

fn carried(state: &str) -> String {
    format!(
        "(EXISTS (SELECT 1 FROM broadcast_recipients r WHERE r.broadcast_id = k.broadcast_id \
             AND r.client_id = k.client_id AND {state}) \
         OR EXISTS (SELECT 1 FROM auto_broadcast_tariffs t JOIN broadcast_recipients r \
             ON r.broadcast_id = t.broadcast_id AND r.client_id = t.client_id \
             WHERE t.code_broadcast_id = k.broadcast_id AND t.client_id = k.client_id AND {state}))"
    )
}

pub async fn close(db: &mut impl Db, rule: Option<i64>) -> StoreResult<u64> {
    Ok(sqlx::query(&format!(
        "WITH closed AS ( \
             UPDATE auto_broadcast_codes k SET state = CASE WHEN k.state = 'issued' AND {delivered} \
                 THEN 'sent' ELSE 'dropped' END \
             WHERE k.state IN ('waiting', 'issued') AND ($1::bigint IS NULL OR k.rule_id = $1) \
             AND NOT {open} \
             RETURNING k.state, k.promo_id, k.discount_id), \
         revoked AS ( \
             UPDATE client_discounts d SET revoked_at = now() FROM closed c \
             WHERE c.state = 'dropped' AND d.id = c.discount_id AND d.revoked_at IS NULL) \
         UPDATE promo_codes p SET active = false, disabled_at = COALESCE(p.disabled_at, now()) \
         FROM closed c WHERE c.state = 'dropped' AND p.id = c.promo_id AND p.active",
        delivered = carried("(r.state = 'sent' OR (r.state = 'failed' AND r.error = $2))"),
        open = carried("r.state IN ('pending', 'sending')")
    ))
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
    let rows: Vec<(i64, i64, i64)> = sqlx::query_as(&format!(
        "SELECT k.rule_id, count(*), count(*) FILTER (WHERE EXISTS (SELECT 1 FROM promo_redemptions r \
             WHERE r.promo_id = k.promo_id AND r.status = 'used') OR {}) \
         FROM auto_broadcast_codes k WHERE k.rule_id = ANY($1) AND k.state IN ('issued', 'sent') \
         GROUP BY k.rule_id",
        discount_used("k.discount_id", "now()")
    ))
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
         AND (EXISTS (SELECT 1 FROM auto_broadcast_codes k WHERE k.broadcast_id = b.id) \
             OR EXISTS (SELECT 1 FROM auto_broadcast_tariffs t WHERE t.broadcast_id = b.id \
                 AND t.code_broadcast_id IS NOT NULL))",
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
    personal: bool,
    once: bool,
    trigger: String,
    running: bool,
    offered: bool,
    alive: bool,
    stopped: bool,
    unsubscribed: bool,
    bought: bool,
    subscribed: bool,
    other: bool,
    covered: bool,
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
            return match (self.offered, self.other, self.covered) {
                (false, ..) if self.personal => Some(PERSONAL_OFF),
                (false, ..) => Some(PROMO_OFF),
                (_, true, _) if self.personal => Some(HAS_OFFER),
                (_, true, _) => Some(HAS_CODE),
                (.., true) => Some(COVERED),
                _ => None,
            };
        }
        match self.state.as_str() {
            "issued" | "sent" if self.unspent => None,
            "issued" | "sent" if self.personal => Some(PERSONAL_SPENT),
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
    carrier: i64,
    client: ClientId,
) -> StoreResult<Option<OfferRow>> {
    let sql = format!(
        "SELECT k.state, k.percent, k.amount_minor, k.currency, x.percent AS rule_percent, \
             x.amount_minor AS rule_amount, x.currency AS rule_currency, k.days, k.personal, k.once, \
             a.trigger, (a.enabled AND a.deleted_at IS NULL) AS running, \
             COALESCE(x.personal = k.personal, false) AS offered, \
             (c.deleted_at IS NULL AND c.status = 'active') AS alive, \
             c.bot_unreachable AS stopped, \
             EXISTS (SELECT 1 FROM broadcast_recipients r JOIN broadcast_unsubscribes u ON u.email = r.email \
                 WHERE r.broadcast_id = $1 AND r.client_id = k.client_id) AS unsubscribed, \
             EXISTS (SELECT 1 FROM orders o WHERE o.client_id = k.client_id \
                 AND o.paid_at >= COALESCE(t.created_at, k.created_at) \
                 AND o.kind IN ('new', 'renewal', 'change') AND NOT {elsewhere}) AS bought, \
             EXISTS (SELECT 1 FROM subscriptions s WHERE s.client_id = k.client_id AND s.ended_at IS NULL \
                 AND s.remna_missing_at IS NULL AND s.expire_at > now() \
                 AND (s.status IS NULL OR s.status IN ('active', 'limited'))) AS subscribed, \
             EXISTS (SELECT 1 FROM auto_broadcast_codes w WHERE w.client_id = k.client_id \
                 AND w.broadcast_id <> k.broadcast_id AND w.state IN ('issued', 'sent') \
                 AND (w.issued_at > now() - make_interval(days => x.repeat_days::int) OR {other})) AS other, \
             (k.amount_minor IS NULL AND {covered}) AS covered, \
             p.code, CASE WHEN k.personal THEN d.ends_at ELSE p.valid_until END AS valid_until, \
             CASE WHEN k.personal THEN COALESCE(d.id IS NOT NULL AND {live}, false) \
                  ELSE COALESCE({mine}, false) END AS unspent \
         FROM auto_broadcast_codes k \
         JOIN auto_broadcasts a ON a.id = k.rule_id \
         JOIN clients c ON c.id = k.client_id \
         LEFT JOIN auto_broadcast_promos x ON x.rule_id = k.rule_id \
         LEFT JOIN promo_codes p ON p.id = k.promo_id \
         LEFT JOIN client_discounts d ON d.id = k.discount_id \
         LEFT JOIN auto_broadcast_tariffs t ON t.broadcast_id = $1 AND t.client_id = k.client_id \
         WHERE k.broadcast_id = $3 AND k.client_id = $2 FOR UPDATE OF k",
        elsewhere = auto_tariff::elsewhere("o", "t.subscription_id"),
        other = unspent("w.promo_id", "now()"),
        covered = covered("k.client_id", "k.percent", "k.days::int", "k.once", "now()"),
        live = discount_live("d", "now()"),
        mine = unspent("k.promo_id", "now()")
    );
    Ok(sqlx::query_as(&sql)
        .bind(broadcast)
        .bind(client.0)
        .bind(carrier)
        .fetch_optional(db.conn())
        .await?)
}

async fn carrier(db: &mut impl Db, broadcast: i64, client: ClientId) -> StoreResult<i64> {
    let shared: Option<Option<i64>> = sqlx::query_scalar(
        "SELECT code_broadcast_id FROM auto_broadcast_tariffs WHERE broadcast_id = $1 AND client_id = $2",
    )
    .bind(broadcast)
    .bind(client.0)
    .fetch_optional(db.conn())
    .await?;
    Ok(shared.flatten().unwrap_or(broadcast))
}

pub async fn offer(
    ctx: &ModuleContext,
    lane: Lane,
    broadcast: i64,
    client: ClientId,
) -> Result<Offer, ModuleError> {
    let mut tx = ctx.store.begin().await?;
    tx.lock(LockSpace::Client, client.0).await?;
    let carrier = carrier(&mut tx, broadcast, client).await?;
    let Some(row) = offer_row(&mut tx, broadcast, carrier, client).await? else {
        return Ok(Offer::Skip(LOST));
    };
    if !row.personal && !prize::promo_enabled(&mut tx).await? {
        return Ok(Offer::Hold);
    }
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
    if !row.waiting() && (row.personal || row.code.is_some()) {
        return Ok(Offer::Code(Coupon {
            code: row.code.clone(),
            discount,
            until: row.valid_until,
            once: row.once,
        }));
    }
    let now = db_now(&mut tx).await?;
    let days = u16::try_from(row.days).unwrap_or_default();
    let offset = ctx.core.core_settings().remna_offset();
    if row.personal {
        let until = ends(now, days, offset);
        give_personal(&mut tx, carrier, client, &row, until, now).await?;
        tx.commit().await?;
        return Ok(Offer::Code(Coupon {
            code: None,
            discount,
            until,
            once: row.once,
        }));
    }
    let until = until(now, days, offset);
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
    .bind(carrier)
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
        code: Some(code.code),
        discount,
        until: Some(until),
        once: true,
    }))
}

async fn give_personal(
    tx: &mut Tx,
    broadcast: i64,
    client: ClientId,
    row: &OfferRow,
    until: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Result<(), ModuleError> {
    let draft = ClientDiscountDraft {
        percent: u8::try_from(row.percent).unwrap_or_default(),
        once: row.once,
        payments: None,
        tariff_ids: Vec::new(),
        ends_at: until,
        reason: row.trigger().map(|trigger| trigger.title().to_string()),
    }
    .checked(now)
    .map_err(|err| ModuleError::Core(err.to_string()))?;
    let given = tx
        .client_discounts()
        .create(&NewClientDiscount {
            client_id: client,
            draft: &draft,
            source: DiscountSource::Auto,
            invited_by: None,
            request_id: None,
            created_by: None,
        })
        .await?;
    sqlx::query(
        "UPDATE auto_broadcast_codes SET state = 'issued', discount_id = $3, issued_at = $4 \
         WHERE broadcast_id = $1 AND client_id = $2",
    )
    .bind(broadcast)
    .bind(client.0)
    .bind(given.discount.id)
    .bind(now)
    .execute(tx.conn())
    .await
    .map_err(StoreError::from)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(locale: Locale) -> Words {
        Words::new(
            &Coupon {
                code: Some("SALE-AB23CD45".into()),
                discount: Discount::Percent(20),
                until: Some("2026-12-17T21:00:00Z".parse().unwrap()),
                once: true,
            },
            locale,
            FixedOffset::east_opt(3 * 3600).unwrap(),
            "2026-12-10T12:00:00Z".parse().unwrap(),
        )
    }

    fn own(locale: Locale, once: bool, days: u16) -> Words {
        let promo = RulePromo {
            percent: 15,
            days,
            personal: Some(Personal { once }),
            ..RulePromo::default()
        };
        Words::example(
            &promo.checked().unwrap(),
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
            assert!(err.contains("данные скидки, а в правиле её нет"), "{err}");
        }
    }

    #[test]
    fn личная_скидка_дописывается_в_конец_если_о_ней_не_сказано() {
        assert_eq!(
            own(Locale::Ru, true, 7).html("Возвращайтесь"),
            "Возвращайтесь\n\nУ вас личная скидка 15% на одну оплату подписки, действует до 17\u{a0}декабря. Она применится сама."
        );
        assert_eq!(
            own(Locale::Ru, false, 0).html("Возвращайтесь"),
            "Возвращайтесь\n\nУ вас личная скидка 15% на все оплаты подписки. Она применится сама."
        );
        assert_eq!(
            own(Locale::En, false, 7).html("Come back"),
            "Come back\n\nYou have a personal discount of 15% on every subscription payment, valid until December\u{a0}17. It applies automatically."
        );
        assert_eq!(
            own(Locale::En, true, 0).html("Come back"),
            "Come back\n\nYou have a personal discount of 15% on one subscription payment. It applies automatically."
        );
        assert_eq!(
            own(Locale::Ru, true, 7).html("Скидка <b>{discount}</b> {until}"),
            "Скидка <b>15%</b> до 17\u{a0}декабря"
        );
    }

    #[test]
    fn у_личной_скидки_нет_кода_а_без_срока_нет_и_даты() {
        let own = RulePromo {
            personal: Some(Personal::default()),
            ..RulePromo::default()
        };
        let endless = RulePromo { days: 0, ..own };
        assert!(misplaced(&own, ["Скидка {discount} {until}"]).is_ok());
        assert!(misplaced(&endless, ["Скидка {discount}"]).is_ok());
        assert!(misplaced(&RulePromo::default(), ["{promo} {until}"]).is_ok());
        let code = misplaced(&own, ["Привет", "Код {promo}"])
            .unwrap_err()
            .to_string();
        assert!(code.contains("Уберите {promo}"), "{code}");
        let date = misplaced(&endless, ["{until}"]).unwrap_err().to_string();
        assert!(date.contains("Уберите {until}"), "{date}");
    }

    #[test]
    fn пределы_личной_скидки() {
        let start = RulePromo {
            personal: Some(Personal::default()),
            ..RulePromo::default()
        };
        assert!(start.once());
        for (percent, days, repeat_days, fits) in [
            (1, 0, 1, true),
            (90, 90, 365, true),
            (0, 7, 90, false),
            (91, 7, 90, false),
            (20, 91, 90, false),
            (20, 7, 0, false),
        ] {
            let promo = RulePromo {
                percent,
                days,
                repeat_days,
                ..start
            };
            assert_eq!(promo.checked().is_ok(), fits, "{promo:?}");
        }
        let sum = RulePromo {
            amount: Some(Money::new(10_000, Currency::Rub)),
            ..start
        };
        assert!(sum.checked().is_err());
        assert_eq!(
            serde_json::to_value(RulePromo::default()).unwrap(),
            serde_json::json!({ "percent": 20, "days": 7, "repeat_days": 90 })
        );
        assert_eq!(
            serde_json::from_str::<RulePromo>("{\"personal\":{\"once\":false},\"days\":0}")
                .unwrap(),
            RulePromo {
                days: 0,
                personal: Some(Personal { once: false }),
                ..RulePromo::default()
            }
        );
    }
}
