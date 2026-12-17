use super::auto::{Localized, RuleContent, Trigger};
use super::auto_store::{Found, RuleRow};
use super::{BroadcastError, MediaKind, clean_caption, invalid};
use chrono::NaiveDate;
use sn_domain::bot_content::{CAPTION_MAX, TEXT_MAX, escape, normalize_markup, visible_len};
use sn_domain::client::Locale;
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::settings::{TRIAL_NAME, TrialSettings};
use sn_store::{Db, StoreResult};
use std::collections::{HashMap, HashSet};

pub const PLACE: &str = "{tariff}";

const fn unnamed(locale: Locale) -> &'static str {
    match locale {
        Locale::Ru => "Подписка",
        Locale::En => "Subscription",
    }
}

pub const fn example(locale: Locale) -> &'static str {
    match locale {
        Locale::Ru => "🚀 Стандарт",
        Locale::En => "🚀 Standard",
    }
}

pub fn wanted(text: &str) -> bool {
    text.contains(PLACE)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Asked {
    subject: bool,
    text: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wants {
    ru: Asked,
    en: Asked,
}

impl Wants {
    pub fn of(trigger: Trigger, row: &RuleRow, en: Option<&Localized>) -> Self {
        if !trigger.has_tariff() {
            return Wants::default();
        }
        let ru = Asked {
            subject: row.subject.as_deref().is_some_and(wanted),
            text: wanted(&row.text),
        };
        Wants {
            ru,
            en: en.map_or(ru, |en| Asked {
                subject: en
                    .subject
                    .as_deref()
                    .filter(|subject| !subject.is_empty())
                    .map_or(ru.subject, wanted),
                text: wanted(&en.text),
            }),
        }
    }

    const fn asked(self, locale: Locale) -> Asked {
        match locale {
            Locale::Ru => self.ru,
            Locale::En => self.en,
        }
    }

    pub const fn apart(self, locale: Locale, email: bool) -> bool {
        let asked = self.asked(locale);
        asked.text || (asked.subject && email)
    }

    pub const fn in_text(self, locale: Locale) -> bool {
        self.asked(locale).text
    }

    pub fn shared(self, email: bool) -> Option<&'static str> {
        match (self.apart(Locale::Ru, email), self.apart(Locale::En, email)) {
            (true, true) => Some("true"),
            (true, false) => Some("NOT ($8 AND c.locale = 'en')"),
            (false, true) => Some("($8 AND c.locale = 'en')"),
            (false, false) => None,
        }
    }
}

fn clean(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Debug, Default)]
pub struct Titles {
    subscriptions: HashMap<i64, String>,
    tariffs: HashMap<i64, String>,
}

impl Titles {
    pub async fn load(
        db: &mut impl Db,
        trial: &TrialSettings,
        found: &[&Found],
    ) -> StoreResult<Self> {
        let picked: HashSet<i64> = found.iter().filter_map(|f| f.named_tariff_id).collect();
        let held: HashSet<i64> = found
            .iter()
            .filter(|f| f.named_tariff_id.is_none())
            .filter_map(|f| f.subscription_id)
            .collect();
        let mut titles = Titles::default();
        if !picked.is_empty() {
            let rows: Vec<(i64, String)> = sqlx::query_as(
                "SELECT id, name FROM tariffs WHERE id = ANY($1) AND deleted_at IS NULL",
            )
            .bind(picked.into_iter().collect::<Vec<_>>())
            .fetch_all(db.conn())
            .await?;
            titles.tariffs = rows.into_iter().collect();
        }
        if held.is_empty() {
            return Ok(titles);
        }
        let rows: Vec<(i64, bool, Option<String>)> = sqlx::query_as(
            "SELECT s.id, s.kind = 'trial', t.name FROM subscriptions s \
             LEFT JOIN tariffs t ON t.id = s.tariff_id AND t.deleted_at IS NULL WHERE s.id = ANY($1)",
        )
        .bind(held.into_iter().collect::<Vec<_>>())
        .fetch_all(db.conn())
        .await?;
        let trials: Vec<SubscriptionId> = rows
            .iter()
            .filter(|(_, is_trial, _)| *is_trial && trial.each_variant)
            .map(|(id, ..)| SubscriptionId(*id))
            .collect();
        titles.subscriptions = rows
            .into_iter()
            .filter_map(|(id, _, name)| Some((id, name?)))
            .collect();
        if !trials.is_empty() {
            let named = db.trials().names_of(&trials).await?;
            titles.subscriptions.extend(
                named
                    .into_iter()
                    .filter(|(_, name)| name != TRIAL_NAME)
                    .map(|(id, name)| (id.0, name)),
            );
        }
        Ok(titles)
    }

    pub fn of(&self, found: &Found) -> String {
        let name = match (found.named_tariff_id, found.subscription_id) {
            (Some(tariff), _) => self.tariffs.get(&tariff),
            (None, Some(subscription)) => self.subscriptions.get(&subscription),
            (None, None) => None,
        };
        name.map(|name| clean(name))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| unnamed(found.locale()).to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum About {
    Subscription(i64),
    Title(String),
}

impl About {
    pub fn of(subscription: Option<i64>, title: &str) -> Self {
        match subscription {
            Some(id) => About::Subscription(id),
            None => About::Title(title.to_string()),
        }
    }
}

#[derive(Debug, Default)]
pub struct Parts {
    taken: HashMap<(i64, Locale), HashMap<About, i32>>,
}

type PartRow = (i64, String, i32, Option<i64>, String);

impl Parts {
    pub async fn load(
        db: &mut impl Db,
        rule: i64,
        day: NaiveDate,
        version: i32,
        clients: &[i64],
    ) -> StoreResult<Self> {
        let rows: Vec<PartRow> = sqlx::query_as(
            "SELECT t.client_id, b.rule_locale, b.rule_part, t.subscription_id, t.title \
             FROM auto_broadcast_tariffs t JOIN broadcasts b ON b.id = t.broadcast_id \
             WHERE t.client_id = ANY($4) AND b.rule_id = $1 AND b.rule_day = $2 AND b.rule_version = $3",
        )
        .bind(rule)
        .bind(day)
        .bind(version)
        .bind(clients)
        .fetch_all(db.conn())
        .await?;
        let mut parts = Parts::default();
        for (client, locale, part, subscription, title) in rows {
            parts
                .taken
                .entry((client, Locale::parse(&locale).unwrap_or_default()))
                .or_default()
                .insert(About::of(subscription, &title), part);
        }
        Ok(parts)
    }

    pub fn place(&mut self, client: i64, locale: Locale, about: About) -> i32 {
        let taken = self.taken.entry((client, locale)).or_default();
        let next = taken.values().max().map_or(0, |last| last + 1);
        *taken.entry(about).or_insert(next)
    }
}

pub struct Note {
    pub batch: i64,
    pub client_id: ClientId,
    pub subscription_id: Option<i64>,
    pub title: String,
    pub code_batch: Option<i64>,
}

pub async fn note(db: &mut impl Db, notes: &[Note]) -> StoreResult<()> {
    if notes.is_empty() {
        return Ok(());
    }
    let batches: Vec<i64> = notes.iter().map(|n| n.batch).collect();
    let clients: Vec<i64> = notes.iter().map(|n| n.client_id.0).collect();
    let subscriptions: Vec<Option<i64>> = notes.iter().map(|n| n.subscription_id).collect();
    let titles: Vec<&str> = notes.iter().map(|n| n.title.as_str()).collect();
    let codes: Vec<Option<i64>> = notes.iter().map(|n| n.code_batch).collect();
    sqlx::query(
        "INSERT INTO auto_broadcast_tariffs (broadcast_id, client_id, subscription_id, title, code_broadcast_id) \
         SELECT t.b, t.c, s.id, t.n, t.k \
         FROM unnest($1::bigint[], $2::bigint[], $3::bigint[], $4::text[], $5::bigint[]) AS t(b, c, s, n, k) \
         LEFT JOIN subscriptions s ON s.id = t.s \
         ON CONFLICT DO NOTHING",
    )
    .bind(&batches)
    .bind(&clients)
    .bind(&subscriptions)
    .bind(&titles)
    .bind(&codes)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub fn elsewhere(order: &str, subscription: &str) -> String {
    format!(
        "COALESCE({order}.kind IN ('renewal', 'change') AND {order}.subscription_id <> {subscription}, false)"
    )
}

fn url_part(value: &str) -> String {
    let mut out = String::with_capacity(value.len() * 3);
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

pub fn plain(text: &str, title: &str) -> String {
    text.replace(PLACE, title)
}

pub fn html(text: &str, title: &str) -> String {
    if !wanted(text) {
        return text.to_string();
    }
    let shown = escape(title);
    let linked = url_part(title);
    let mut out = String::with_capacity(text.len() + shown.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at].replace(PLACE, &shown));
        rest = &rest[at..];
        let Some(close) = rest.find('>') else {
            break;
        };
        out.push_str(&rest[..=close].replace(PLACE, &linked));
        rest = &rest[close + 1..];
    }
    out.push_str(&rest.replace(PLACE, &shown));
    out
}

pub fn sample(raw: &str, title: &str) -> String {
    match normalize_markup(raw.trim()) {
        Ok(text) if wanted(&text) => html(&text, title),
        _ => raw.to_string(),
    }
}

fn shorter(title: &str, room: usize) -> String {
    let mut out = String::new();
    let mut length = 1;
    for ch in title.chars() {
        length += ch.len_utf16();
        if length > room {
            break;
        }
        out.push(ch);
    }
    let kept = out
        .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '\u{200d}' | '\u{fe0f}'))
        .len();
    out.truncate(kept);
    out.push('…');
    out
}

pub fn fitted(text: &str, title: &str, media: bool) -> String {
    let max = if media { CAPTION_MAX } else { TEXT_MAX };
    let full = html(text, title);
    let excess = visible_len(&full).saturating_sub(max);
    if excess == 0 {
        return full;
    }
    let long: usize = title.chars().map(char::len_utf16).sum();
    let bare = visible_len(&html(text, ""));
    let places = (visible_len(&full) - bare) / long.max(1);
    let room = long.saturating_sub(excess.div_ceil(places.max(1)));
    html(text, &shorter(title, room))
}

pub fn absent<'a>(
    trigger: Trigger,
    texts: impl IntoIterator<Item = &'a str>,
) -> Result<(), BroadcastError> {
    if trigger.has_tariff() || !texts.into_iter().any(wanted) {
        return Ok(());
    }
    Err(invalid(format!(
        "Текст: у события «{}» нет подписки, и на место {PLACE} вставить нечего. \
         Уберите {PLACE} или выберите другое событие",
        trigger.title()
    )))
}

async fn longest(db: &mut impl Db, trial: &TrialSettings, locale: Locale) -> StoreResult<String> {
    let names: Vec<String> =
        sqlx::query_scalar("SELECT name FROM tariffs WHERE deleted_at IS NULL")
            .fetch_all(db.conn())
            .await?;
    Ok(names
        .iter()
        .map(String::as_str)
        .chain(trial.variants.iter().map(|variant| variant.name.as_str()))
        .chain([unnamed(locale)])
        .map(clean)
        .max_by_key(|name| name.encode_utf16().count())
        .unwrap_or_default())
}

pub async fn fits(
    db: &mut impl Db,
    trial: &TrialSettings,
    content: &RuleContent,
    media: Option<MediaKind>,
    worded: impl Fn(Locale, &str) -> String,
) -> Result<(), BroadcastError> {
    let texts = [
        (Locale::Ru, Some(content.text.as_str())),
        (Locale::En, content.en.as_ref().map(|en| en.text.as_str())),
    ];
    for (locale, text) in texts {
        let Some(text) = text.filter(|text| wanted(text)) else {
            continue;
        };
        let title = longest(db, trial, locale).await?;
        clean_caption(&html(&worded(locale, text), &title), media).map_err(|err| match err {
            BroadcastError::Rejected { code, message } => BroadcastError::Rejected {
                code,
                message: format!(
                    "{}Вместе с названием тарифа «{title}». {message}",
                    match locale {
                        Locale::Ru => "",
                        Locale::En => "Текст на английском. ",
                    }
                ),
            },
            other => other,
        })?;
    }
    Ok(())
}
