use crate::state::AppState;
use crate::web::escape_html;
use chrono::Datelike;
use serde::Deserialize;
use sn_domain::client::Locale;
use sn_domain::documents::plain_text;
use sn_domain::faq::Question;
use sn_domain::image::ImageKind;
use sn_domain::landing::{
    Art, Block, BlockKind, Cta, Footer, Hero, Item, LandingImage, Link, ListBlock, Plans, Servers,
    TARGET_BOT, TARGET_CABINET, TARGET_SUPPORT, Term, Text, featured_term, image_path, plans_block,
};
use sn_domain::landing_markup;
use sn_domain::module::ModuleId;
use sn_domain::money::{Currency, Money};
use sn_domain::tariff::PeriodOffer;
use sn_domain::traffic::{TrafficPolicy, TrafficReset};
use sn_services::checkout::PublicOffer;
use sn_services::documents::{PublicDocument, public_list};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const FRESH: Duration = Duration::from_secs(60);
const PATIENCE: Duration = Duration::from_secs(2);
const NBSP: char = '\u{a0}';
const MINUS: char = '\u{2212}';
const GB: f64 = 1_073_741_824.0;
const MONTH_DAYS: u32 = 28;
const SHORT_PERIOD_DAYS: u32 = 28;

const HERO_LINKS: [(&str, &str); 2] = [
    ("link.start_cabinet", TARGET_CABINET),
    ("link.start_bot", TARGET_BOT),
];
const CTA_LINKS: [(&str, &str); 2] = [("link.cabinet", TARGET_CABINET), ("link.bot", TARGET_BOT)];
const FOOTER_LINKS: [(&str, &str); 3] = [
    ("link.support", TARGET_SUPPORT),
    ("link.bot", TARGET_BOT),
    ("link.cabinet", TARGET_CABINET),
];

#[derive(Default, Deserialize)]
struct Country {
    ru: String,
    en: String,
    #[serde(default, rename = "in")]
    inside: Option<String>,
    #[serde(default)]
    the: bool,
}

#[derive(Default, Deserialize)]
struct Texts {
    words: HashMap<String, [String; 2]>,
    plurals: HashMap<String, ([String; 3], [String; 2])>,
    apps: Vec<String>,
    countries: HashMap<String, Country>,
}

static TEXTS: LazyLock<Texts> =
    LazyLock::new(|| serde_json::from_str(include_str!("landing_texts.json")).unwrap_or_default());

static KNOWN: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    TEXTS
        .words
        .values()
        .map(|[ru, en]| (ru.as_str(), en.as_str()))
        .collect()
});

type Cached = (Instant, u64, Arc<Inputs>);

#[derive(Default)]
pub struct StaticLanding {
    inputs: Mutex<HashMap<Locale, Cached>>,
}

#[derive(Default)]
struct Inputs {
    bot: Option<String>,
    offers: Vec<PublicOffer>,
}

impl StaticLanding {
    pub async fn html(&self, state: &AppState, lang: Locale) -> String {
        self.with_view(state, lang, render).await
    }

    pub async fn questions(&self, state: &AppState) -> Vec<Question> {
        let published = state.services.modules().is_enabled(ModuleId::Landing);
        let russian = self
            .with_view(state, Locale::Ru, |view| questions(view, published))
            .await;
        if russian.is_empty() || !state.services.settings().languages.several() {
            return russian
                .iter()
                .map(|(title, text)| Question::from_plain((title, text), ("", "")))
                .collect();
        }
        let english = self
            .with_view(state, Locale::En, |view| questions(view, published))
            .await;
        russian
            .iter()
            .zip(&english)
            .map(|(ru, en)| Question::from_plain((&ru.0, &ru.1), (&en.0, &en.1)))
            .collect()
    }

    async fn with_view<R>(
        &self,
        state: &AppState,
        lang: Locale,
        read: impl FnOnce(&View) -> R,
    ) -> R {
        let inputs = self.inputs(state, lang).await;
        let settings = state.services.settings();
        let blocks = settings.landing.with_urls().arranged().blocks;
        let trial = &settings.trial;
        let trial_days = if trial.is_offered() {
            trial
                .shortest_days()
                .or(trial.first().map(|variant| variant.days))
                .unwrap_or(0)
        } else {
            0
        };
        let documents = public_list(&state.services.bot_content().documents);
        read(&View {
            lang,
            brand: &settings.brand_name,
            currency: settings.currency,
            trial: trial_days,
            bot: inputs.bot.as_deref().map(bot_link),
            support: settings.support_link(),
            year: state.services.now().year(),
            blocks: &blocks,
            offers: &inputs.offers,
            documents: &documents,
        })
    }

    pub async fn offers(&self, state: &AppState, lang: Locale) -> Vec<PublicOffer> {
        let cached = self.inputs(state, lang).await.offers.clone();
        if cached.is_empty() {
            return sn_domain::lang::scope(lang, catalog(state)).await;
        }
        cached
    }

    async fn inputs(&self, state: &AppState, lang: Locale) -> Arc<Inputs> {
        let epoch = state.services.squad_countries_epoch();
        let mut cached = self.inputs.lock().await;
        if let Some((at, seen, inputs)) = cached.get(&lang)
            && at.elapsed() < FRESH
            && *seen == epoch
        {
            return inputs.clone();
        }
        let fresh = Arc::new(
            tokio::time::timeout(PATIENCE, sn_domain::lang::scope(lang, load(state)))
                .await
                .unwrap_or_default(),
        );
        cached.insert(lang, (Instant::now(), epoch, fresh.clone()));
        fresh
    }
}

async fn catalog(state: &AppState) -> Vec<PublicOffer> {
    match state.services.checkout().public_catalog().await {
        Ok(offers) => offers,
        Err(err) => {
            tracing::warn!(error = %err, "каталог для разметки лендинга не загрузился");
            Vec::new()
        }
    }
}

async fn load(state: &AppState) -> Inputs {
    let bot = crate::routes::system::bot_username(state).await;
    let offers = catalog(state).await;
    Inputs { bot, offers }
}

fn bot_link(username: &str) -> String {
    format!(
        "https://t.me/{}",
        username.strip_prefix('@').unwrap_or(username)
    )
}

pub struct View<'a> {
    pub lang: Locale,
    pub brand: &'a str,
    pub currency: Currency,
    pub trial: u32,
    pub bot: Option<String>,
    pub support: Option<&'a str>,
    pub year: i32,
    pub blocks: &'a [Block],
    pub offers: &'a [PublicOffer],
    pub documents: &'a [PublicDocument],
}

pub fn render(view: &View) -> String {
    let page = Page::new(view);
    let mut out = String::from("<div class=\"sn-static\">\n<main>\n");
    for block in view.blocks {
        page.block(block, &mut out);
    }
    out.push_str("</main>\n");
    let footer = view.blocks.iter().find_map(|block| match block {
        Block::Footer(footer) => Some(footer.clone()),
        _ => None,
    });
    page.footer(&footer.unwrap_or_default(), &mut out);
    out.push_str("</div>\n");
    out
}

fn questions(view: &View, published: bool) -> Vec<(String, String)> {
    let page = Page::new(view);
    view.blocks
        .iter()
        .filter_map(|block| match block {
            Block::Faq(list) if list.items.is_some() || (published && list.on) => Some(list),
            _ => None,
        })
        .flat_map(|list| page.items(BlockKind::Faq, list))
        .filter(|item| !item.title.is_empty() && !item.text.is_empty())
        .map(|item| (item.title, item.text))
        .collect()
}

fn word(key: &str, lang: Locale) -> &'static str {
    TEXTS.words.get(key).map_or("", |[ru, en]| match lang {
        Locale::Ru => ru.as_str(),
        Locale::En => en.as_str(),
    })
}

fn fill(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let found = after.find('}').and_then(|close| {
            vars.iter()
                .find(|(name, _)| *name == &after[..close])
                .map(|(_, value)| (close, *value))
        });
        match found {
            Some((close, value)) => {
                out.push_str(value);
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn words_in(value: &Text, lang: Locale, standard: bool) -> Option<String> {
    if lang == Locale::Ru {
        return value.ru.clone();
    }
    if let Some(en) = &value.en {
        return Some(en.clone());
    }
    match value.ru.as_deref() {
        None => None,
        Some("") => Some(String::new()),
        Some(ru) => match KNOWN.get(ru) {
            Some(english) => Some((*english).to_string()),
            None if standard => None,
            None => Some(ru.to_string()),
        },
    }
}

fn group_digits(value: u64, lang: Locale) -> String {
    let digits = value.to_string();
    let separator = match lang {
        Locale::Ru => NBSP,
        Locale::En => ',',
    };
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 * 2);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(separator);
        }
        out.push(digit);
    }
    out
}

fn plural(n: u64, key: &str, lang: Locale) -> &'static str {
    let Some((ru, en)) = TEXTS.plurals.get(key) else {
        return "";
    };
    match lang {
        Locale::En => {
            if n == 1 {
                &en[0]
            } else {
                &en[1]
            }
        }
        Locale::Ru => {
            let (mod10, mod100) = (n % 10, n % 100);
            if mod10 == 1 && mod100 != 11 {
                &ru[0]
            } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
                &ru[1]
            } else {
                &ru[2]
            }
        }
    }
}

fn count(n: u64, key: &str, lang: Locale) -> String {
    format!("{}{NBSP}{}", group_digits(n, lang), plural(n, key, lang))
}

pub(crate) fn money(value: Money, lang: Locale) -> String {
    let sign = if value.minor < 0 {
        MINUS.to_string()
    } else {
        String::new()
    };
    let abs = value.minor.unsigned_abs();
    match value.currency {
        Currency::Rub => {
            let whole = group_digits((abs + 50) / 100, lang);
            match lang {
                Locale::Ru => format!("{sign}{whole}{NBSP}₽"),
                Locale::En => format!("{sign}₽{whole}"),
            }
        }
        Currency::Usd => format!("{sign}${}.{:02}", group_digits(abs / 100, lang), abs % 100),
    }
}

fn join_and(items: &[String], lang: Locale) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [head @ .., last] => format!("{} {} {last}", head.join(", "), word("and", lang)),
    }
}

fn country_name(code: &str, lang: Locale) -> String {
    let upper = code.to_ascii_uppercase();
    if upper.is_empty() || upper == "XX" {
        return String::new();
    }
    match TEXTS.countries.get(&upper) {
        Some(country) => match lang {
            Locale::Ru => country.ru.clone(),
            Locale::En => country.en.clone(),
        },
        None => code.to_string(),
    }
}

fn country_names(codes: &[String], lang: Locale) -> Vec<String> {
    codes.iter().map(|code| country_name(code, lang)).collect()
}

fn countries_in(codes: &[String], lang: Locale) -> Option<String> {
    let names = codes
        .iter()
        .map(|code| {
            let country = TEXTS.countries.get(&code.to_ascii_uppercase());
            match lang {
                Locale::Ru => country.and_then(|country| country.inside.clone()),
                Locale::En => {
                    let name = country_name(code, lang);
                    if name.is_empty() {
                        None
                    } else if country.is_some_and(|country| country.the) {
                        Some(format!("the {name}"))
                    } else {
                        Some(name)
                    }
                }
            }
        })
        .collect::<Option<Vec<String>>>()?;
    (!names.is_empty()).then(|| join_and(&names, lang))
}

fn servers_where(codes: &[String], lang: Locale) -> Option<String> {
    if codes.is_empty() {
        return None;
    }
    Some(match countries_in(codes, lang) {
        Some(named) => fill(word("servers.in", lang), &[("where", &named)]),
        None => fill(
            word("servers.list", lang),
            &[("list", &join_and(&country_names(codes, lang), lang))],
        ),
    })
}

pub(crate) fn traffic_text(policy: &TrafficPolicy, lang: Locale) -> String {
    let limit = policy.limit_bytes.unwrap_or(0);
    if limit == 0 {
        return word("traffic.unlimited", lang).to_string();
    }
    let traffic = format!(
        "{}{NBSP}{}",
        (limit as f64 / GB).round() as u64,
        word("traffic.gb", lang)
    );
    let key = match policy.reset {
        TrafficReset::Month | TrafficReset::MonthRolling => "traffic.month",
        TrafficReset::Week => "traffic.week",
        TrafficReset::Day => "traffic.day",
        TrafficReset::OnPayment => "traffic.on_payment",
        TrafficReset::NoReset => "traffic.no_reset",
    };
    fill(word(key, lang), &[("traffic", &traffic)])
}

fn traits(offer: &PublicOffer, lang: Locale) -> [Option<String>; 3] {
    [
        Some(count(offer.tariff.devices.included.into(), "device", lang)),
        Some(traffic_text(&offer.tariff.traffic, lang)),
        servers_where(&offer.countries, lang),
    ]
}

fn everywhere_of(parts: &[String], lang: Locale) -> String {
    fill(
        word("plans.everywhere", lang),
        &[("list", &parts.join(", "))],
    )
}

fn everywhere(offer: &PublicOffer, lang: Locale) -> String {
    let parts: Vec<String> = traits(offer, lang).into_iter().flatten().collect();
    everywhere_of(&parts, lang)
}

fn in_tariff(offer: &PublicOffer, lang: Locale) -> String {
    let parts: Vec<String> = traits(offer, lang).into_iter().flatten().collect();
    fill(word("plans.own", lang), &[("list", &parts.join(", "))])
}

fn row_traits(row: &[&PublicOffer], lang: Locale) -> (Vec<String>, Vec<Vec<String>>) {
    let all: Vec<[Option<String>; 3]> = row.iter().map(|offer| traits(offer, lang)).collect();
    let mut common = Vec::new();
    let mut own = vec![Vec::new(); row.len()];
    for at in 0..3 {
        let Some(first) = all.first().map(|parts| &parts[at]) else {
            break;
        };
        if all.iter().all(|parts| parts[at] == *first) {
            common.extend(first.clone());
            continue;
        }
        for (place, parts) in own.iter_mut().zip(&all) {
            place.extend(parts[at].clone());
        }
    }
    (common, own)
}

pub(crate) fn devices_text(devices: u32, lang: Locale) -> String {
    count(devices.into(), "device", lang)
}

pub(crate) fn month_text(price: Money, lang: Locale) -> String {
    fill(
        word("plans.per_month", lang),
        &[("price", &money(price, lang))],
    )
}

pub(crate) fn term_name(period: &PeriodOffer, lang: Locale) -> String {
    if period.days >= MONTH_DAYS {
        count(period.months.into(), "month", lang)
    } else {
        count(period.days.into(), "day", lang)
    }
}

fn flat(offers: &[PublicOffer], lang: Locale) -> bool {
    let Some(first) = offers.first() else {
        return false;
    };
    if offers.len() < 2 || offers.iter().any(|offer| offer.periods.len() != 1) {
        return false;
    }
    let mut days: Vec<u32> = offers
        .iter()
        .filter_map(|offer| offer.periods.first().map(|period| period.days))
        .collect();
    days.sort_unstable();
    days.dedup();
    if days.len() != offers.len() {
        return false;
    }
    let same = everywhere(first, lang);
    offers.iter().all(|offer| everywhere(offer, lang) == same)
}

fn server_lines(offers: &[&PublicOffer], lang: Locale) -> Vec<(String, String)> {
    let mut seen = Vec::new();
    let mut lines = Vec::new();
    for offer in offers {
        if seen.contains(&offer.tariff.id) {
            continue;
        }
        seen.push(offer.tariff.id);
        if offer.countries.is_empty() {
            continue;
        }
        let text = join_and(&country_names(&offer.countries, lang), lang);
        if !text.is_empty() {
            lines.push((offer.tariff.name.clone(), text));
        }
    }
    lines
}

fn apps_of(servers: &Servers) -> &[String] {
    servers.apps.as_deref().unwrap_or(&TEXTS.apps)
}

fn anchor(kind: BlockKind) -> Option<&'static str> {
    match kind {
        BlockKind::Features => Some("ways"),
        BlockKind::Steps => Some("steps"),
        BlockKind::Plans => Some("plans"),
        BlockKind::Servers => Some("servers"),
        BlockKind::Faq => Some("faq"),
        BlockKind::Cta => Some("start"),
        BlockKind::Hero | BlockKind::Footer => None,
    }
}

fn web_link(to: &str) -> bool {
    let lower = to.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    rest.is_some_and(|rest| !rest.is_empty()) && !to.chars().any(char::is_whitespace)
}

fn document_title(document: &PublicDocument, lang: Locale) -> String {
    let english = document
        .title_en
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty());
    match (lang, english) {
        (Locale::En, Some(english)) => english.to_string(),
        _ => document.title.clone(),
    }
}

fn element(out: &mut String, tag: &str, text: &str) {
    if !text.trim().is_empty() {
        out.push_str(&format!("<{tag}>{}</{tag}>\n", escape_html(text)));
    }
}

fn picture(out: &mut String, image: &LandingImage) {
    if image.tag.is_empty() {
        return;
    }
    let src = image
        .url
        .clone()
        .unwrap_or_else(|| image_path(&image.tag, image.kind.unwrap_or(ImageKind::Png)));
    out.push_str(&format!(
        "<img src=\"{}\" alt=\"\" loading=\"lazy\"",
        escape_html(&src)
    ));
    if image.width > 0 {
        out.push_str(&format!(" width=\"{}\"", image.width));
    }
    if image.height > 0 {
        out.push_str(&format!(" height=\"{}\"", image.height));
    }
    out.push_str(">\n");
}

fn note_lines(html: &str) -> String {
    html.lines()
        .map(|line| plain_text(line).trim().to_string())
        .filter(|line| !line.is_empty())
        .map(|line| escape_html(&line))
        .collect::<Vec<_>>()
        .join("<br>")
}

fn description(out: &mut String, html: &str) {
    let lines = note_lines(html);
    if !lines.is_empty() {
        out.push_str(&format!("<p>{lines}</p>\n"));
    }
}

struct Resolved {
    label: String,
    href: String,
}

fn links(out: &mut String, tag: &str, links: &[Resolved]) {
    if links.is_empty() {
        return;
    }
    let anchors: Vec<String> = links
        .iter()
        .map(|link| {
            format!(
                "<a href=\"{}\">{}</a>",
                escape_html(&link.href),
                escape_html(&link.label)
            )
        })
        .collect();
    out.push_str(&format!("<{tag}>{}</{tag}>\n", anchors.join(" ")));
}

struct Shown {
    title: String,
    text: String,
    link: Option<Resolved>,
    image: Option<LandingImage>,
}

struct Standard {
    title: String,
    text: String,
    link: Option<(&'static str, &'static str)>,
}

struct Page<'a> {
    view: &'a View<'a>,
    lang: Locale,
    flat: bool,
    row: Option<Vec<&'a PublicOffer>>,
    offer: Option<&'a PublicOffer>,
    extra: Option<Money>,
    from: Option<Money>,
    lines: Vec<(String, String)>,
    sections: Vec<BlockKind>,
}

impl<'a> Page<'a> {
    fn new(view: &'a View<'a>) -> Page<'a> {
        let lang = view.lang;
        let featured = featured_term(view.blocks);
        let row = plans_block(view.blocks)
            .and_then(|plans| plans.row(view.offers, |offer| offer.tariff.id.get()));
        let shown: Vec<&PublicOffer> = match &row {
            Some(row) => row.clone(),
            None => view.offers.iter().collect(),
        };
        let flat = row.is_none() && flat(view.offers, lang);
        let offer = if let Some(row) = &row {
            featured
                .and_then(|term| {
                    row.iter().copied().find(|offer| {
                        offer
                            .periods
                            .iter()
                            .any(|period| Term::of(period.days, period.months) == term)
                    })
                })
                .or_else(|| row.first().copied())
        } else if flat {
            featured
                .and_then(|term| {
                    view.offers.iter().find(|offer| {
                        offer
                            .periods
                            .first()
                            .is_some_and(|period| Term::of(period.days, period.months) == term)
                    })
                })
                .or_else(|| view.offers.first())
        } else {
            view.offers.first()
        };
        let extra = offer
            .and_then(|offer| offer.tariff.devices.extra.as_ref())
            .filter(|extra| extra.max > 0)
            .and_then(|extra| extra.monthly.get(view.currency))
            .filter(|price| price.minor != 0);
        let from = shown
            .iter()
            .flat_map(|offer| &offer.periods)
            .map(|period| period.per_month)
            .min_by_key(|price| price.minor);
        let lines = server_lines(&shown, lang);
        let sections = view
            .blocks
            .iter()
            .filter(|block| block.on() && anchor(block.kind()).is_some())
            .filter(|block| match block {
                Block::Servers(servers) => !lines.is_empty() || !apps_of(servers).is_empty(),
                _ => true,
            })
            .map(Block::kind)
            .collect();
        Page {
            view,
            lang,
            flat,
            row,
            offer,
            extra,
            from,
            lines,
            sections,
        }
    }

    fn title_or(&self, value: &Text, key: &str) -> String {
        words_in(value, self.lang, true)
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| word(key, self.lang).to_string())
    }

    fn standard_text(&self, value: &Text, key: &str) -> String {
        words_in(value, self.lang, true).unwrap_or_else(|| word(key, self.lang).to_string())
    }

    fn target(&self, to: &str) -> Option<String> {
        match to {
            TARGET_CABINET => Some("/cabinet".to_string()),
            TARGET_BOT => self.view.bot.clone(),
            TARGET_SUPPORT => self.view.support.map(str::to_string),
            _ => {
                if let Some(kind) = to.strip_prefix('#') {
                    let kind = BlockKind::parse(kind)?;
                    let anchor = anchor(kind)?;
                    return self.sections.contains(&kind).then(|| format!("#{anchor}"));
                }
                web_link(to).then(|| to.to_string())
            }
        }
    }

    fn resolve(&self, label: &str, to: &str) -> Option<Resolved> {
        let href = self.target(to)?;
        (!label.trim().is_empty()).then(|| Resolved {
            label: label.to_string(),
            href,
        })
    }

    fn resolve_all(&self, own: Option<&[Link]>, standard: &[(&str, &str)]) -> Vec<Resolved> {
        match own {
            Some(own) => own
                .iter()
                .filter_map(|link| {
                    let label = words_in(&link.label, self.lang, false).unwrap_or_default();
                    self.resolve(&label, &link.to)
                })
                .collect(),
            None => standard
                .iter()
                .filter_map(|(key, to)| self.resolve(word(key, self.lang), to))
                .collect(),
        }
    }

    fn devices_answer(&self) -> String {
        let lang = self.lang;
        let Some(offer) = self.offer else {
            return word("faq.devices.unknown", lang).to_string();
        };
        let devices = count(offer.tariff.devices.included.into(), "device", lang);
        let extra = offer
            .tariff
            .devices
            .extra
            .as_ref()
            .filter(|extra| extra.max > 0);
        match (extra, self.extra) {
            (Some(extra), Some(price)) => fill(
                word("faq.devices.extra", lang),
                &[
                    ("devices", &devices),
                    ("extra", &extra.max.to_string()),
                    ("price", &money(price, lang)),
                ],
            ),
            _ => fill(word("faq.devices.included", lang), &[("devices", &devices)]),
        }
    }

    fn standard_item(&self, kind: BlockKind, key: &str) -> Option<Standard> {
        let lang = self.lang;
        let rub = self.view.currency == Currency::Rub;
        let plain = |title: &str, text: &str| Standard {
            title: word(title, lang).to_string(),
            text: word(text, lang).to_string(),
            link: None,
        };
        Some(match (kind, key) {
            (BlockKind::Features, "cabinet") => Standard {
                link: Some(("link.open_cabinet", TARGET_CABINET)),
                ..plain("features.cabinet.title", "features.cabinet.text")
            },
            (BlockKind::Features, "bot") => Standard {
                link: Some(("link.open_bot", TARGET_BOT)),
                ..plain("features.bot.title", "features.bot.text")
            },
            (BlockKind::Steps, "pick") => plain("steps.pick.title", "steps.pick.text"),
            (BlockKind::Steps, "pay") => plain(
                "steps.pay.title",
                if rub {
                    "steps.pay.rub"
                } else {
                    "steps.pay.other"
                },
            ),
            (BlockKind::Steps, "connect") => plain("steps.connect.title", "steps.connect.text"),
            (BlockKind::Faq, "channels") => plain("faq.channels.title", "faq.channels.text"),
            (BlockKind::Faq, "devices") => Standard {
                title: word("faq.devices.title", lang).to_string(),
                text: self.devices_answer(),
                link: None,
            },
            (BlockKind::Faq, "renewal") => plain(
                "faq.renewal.title",
                if rub {
                    "faq.renewal.rub"
                } else {
                    "faq.renewal.other"
                },
            ),
            (BlockKind::Faq, "refund") => plain("faq.refund.title", "faq.refund.text"),
            (BlockKind::Faq, "privacy") => plain("faq.privacy.title", "faq.privacy.text"),
            _ => return None,
        })
    }

    fn item(&self, kind: BlockKind, item: &Item) -> Option<Shown> {
        let lang = self.lang;
        let (title, text, link, image) = match &item.std {
            Some(key) => {
                let standard = self.standard_item(kind, key)?;
                let link = standard
                    .link
                    .map(|(label, to)| (word(label, lang).to_string(), to.to_string()));
                (standard.title, standard.text, link, None)
            }
            None => (
                words_in(&item.title, lang, false).unwrap_or_default(),
                words_in(&item.text, lang, false).unwrap_or_default(),
                item.link.as_ref().map(|link| {
                    (
                        words_in(&link.label, lang, false).unwrap_or_default(),
                        link.to.clone(),
                    )
                }),
                item.image.clone(),
            ),
        };
        let link = match link {
            Some((label, to)) => Some(self.resolve(&label, &to)?),
            None => None,
        };
        Some(Shown {
            title,
            text,
            link,
            image,
        })
    }

    fn items(&self, kind: BlockKind, list: &ListBlock) -> Vec<Shown> {
        match &list.items {
            Some(items) => items
                .iter()
                .filter_map(|item| self.item(kind, item))
                .collect(),
            None => kind
                .std_items()
                .iter()
                .filter_map(|key| {
                    let item = Item {
                        std: Some((*key).to_string()),
                        ..Item::default()
                    };
                    self.item(kind, &item)
                })
                .collect(),
        }
    }

    fn block(&self, block: &Block, out: &mut String) {
        if !block.on() {
            return;
        }
        match block {
            Block::Hero(hero) => self.hero(hero, out),
            Block::Features(list) => self.features(list, out),
            Block::Steps(list) => self.steps(list, out),
            Block::Plans(plans) => self.plans(plans, out),
            Block::Servers(servers) => self.servers(servers, out),
            Block::Faq(list) => self.faq(list, out),
            Block::Cta(cta) => self.cta(cta, out),
            Block::Footer(_) => {}
        }
    }

    fn hero(&self, hero: &Hero, out: &mut String) {
        let lang = self.lang;
        out.push_str("<section>\n");
        element(out, "h1", &self.standard_text(&hero.title, "hero.title"));
        element(out, "p", &self.standard_text(&hero.lead, "hero.lead"));
        links(
            out,
            "p",
            &self.resolve_all(hero.buttons.as_deref(), &HERO_LINKS),
        );
        let note = match words_in(&hero.note, lang, true) {
            Some(note) => note,
            None if self.view.trial > 0 => fill(
                word("hero.note", lang),
                &[("days", &count(self.view.trial.into(), "day", lang))],
            ),
            None => String::new(),
        };
        element(out, "p", &note);
        if hero.art == Some(Art::Image)
            && let Some(image) = &hero.image
        {
            picture(out, image);
        }
        out.push_str("</section>\n");
    }

    fn features(&self, list: &ListBlock, out: &mut String) {
        out.push_str("<section id=\"ways\">\n");
        element(out, "h2", &self.title_or(&list.title, "features.title"));
        for item in self.items(BlockKind::Features, list) {
            if let Some(image) = &item.image {
                picture(out, image);
            }
            element(out, "h3", &item.title);
            element(out, "p", &item.text);
            links(out, "p", item.link.as_slice());
        }
        out.push_str("</section>\n");
    }

    fn steps(&self, list: &ListBlock, out: &mut String) {
        out.push_str("<section id=\"steps\">\n");
        element(out, "h2", &self.title_or(&list.title, "steps.title"));
        let items = self.items(BlockKind::Steps, list);
        if !items.is_empty() {
            out.push_str("<ol>\n");
            for item in items {
                out.push_str("<li>\n");
                element(out, "h3", &item.title);
                element(out, "p", &item.text);
                out.push_str("</li>\n");
            }
            out.push_str("</ol>\n");
        }
        out.push_str("</section>\n");
    }

    fn plans(&self, plans: &Plans, out: &mut String) {
        let lang = self.lang;
        let offers = self.view.offers;
        if self.row.as_ref().map_or(offers.is_empty(), Vec::is_empty) {
            return;
        }
        out.push_str("<section id=\"plans\">\n");
        element(out, "h2", &self.title_or(&plans.title, "plans.title"));
        element(
            out,
            "p",
            &words_in(&plans.text, lang, false).unwrap_or_default(),
        );
        let label =
            words_in(&plans.featured_label, lang, false).filter(|label| !label.trim().is_empty());
        if let Some(row) = &self.row {
            self.row_terms(plans, row, label.as_deref(), out);
            out.push_str("</section>\n");
            return;
        }
        if self.flat {
            self.terms(plans, label.as_deref(), out);
            out.push_str("</section>\n");
            return;
        }
        let grouped = offers
            .iter()
            .any(|offer| offer.category.id != offers[0].category.id);
        let mut category = None;
        for offer in offers {
            if grouped && category != Some(offer.category.id) {
                category = Some(offer.category.id);
                element(out, "h3", &offer.category.name);
            }
            let siblings = offers
                .iter()
                .filter(|other| other.category.id == offer.category.id)
                .count();
            if siblings > 1 {
                element(out, if grouped { "h4" } else { "h3" }, &offer.tariff.name);
            }
            if let Some(html) = &offer.tariff.description {
                description(out, html);
            }
            let traits = if offers.len() > 1 {
                in_tariff(offer, lang)
            } else {
                everywhere(offer, lang)
            };
            element(out, "p", &traits);
            if !offer.periods.is_empty() {
                let featured = plans.featured.and_then(|term| {
                    offer
                        .periods
                        .iter()
                        .position(|period| Term::of(period.days, period.months) == term)
                });
                out.push_str("<ul>\n");
                for (index, period) in offer.periods.iter().enumerate() {
                    let tag = label.as_deref().filter(|_| featured == Some(index));
                    out.push_str(&format!("<li>{}</li>\n", self.period(period, tag)));
                }
                out.push_str("</ul>\n");
            }
        }
        out.push_str("</section>\n");
    }

    fn terms(&self, plans: &Plans, label: Option<&str>, out: &mut String) {
        let offers = self.view.offers;
        let notes: Vec<&str> = offers
            .iter()
            .map(|offer| offer.tariff.description.as_deref().map_or("", str::trim))
            .collect();
        let shared = notes.iter().all(|note| *note == notes[0]);
        if shared {
            description(out, notes[0]);
        }
        element(out, "p", &everywhere(&offers[0], self.lang));
        let featured = plans.featured.and_then(|term| {
            offers.iter().position(|offer| {
                offer
                    .periods
                    .first()
                    .is_some_and(|period| Term::of(period.days, period.months) == term)
            })
        });
        out.push_str("<ul>\n");
        for (index, (offer, note)) in offers.iter().zip(&notes).enumerate() {
            let Some(period) = offer.periods.first() else {
                continue;
            };
            let mut line = self.period(period, label.filter(|_| featured == Some(index)));
            let note = note_lines(note);
            if !shared && !note.is_empty() {
                line.push_str(&format!("<br>{note}"));
            }
            out.push_str(&format!("<li>{line}</li>\n"));
        }
        out.push_str("</ul>\n");
    }

    fn row_terms(
        &self,
        plans: &Plans,
        row: &[&PublicOffer],
        label: Option<&str>,
        out: &mut String,
    ) {
        let lang = self.lang;
        let notes: Vec<&str> = row
            .iter()
            .map(|offer| offer.tariff.description.as_deref().map_or("", str::trim))
            .collect();
        let shared = notes.iter().all(|note| *note == notes[0]);
        if shared {
            description(out, notes[0]);
        }
        let (common, own) = row_traits(row, lang);
        if !common.is_empty() {
            element(out, "p", &everywhere_of(&common, lang));
        }
        let cards: Vec<(usize, &PeriodOffer)> = row
            .iter()
            .enumerate()
            .flat_map(|(at, offer)| offer.periods.iter().map(move |period| (at, period)))
            .collect();
        let marked = plans.featured.and_then(|term| {
            cards
                .iter()
                .position(|(_, period)| Term::of(period.days, period.months) == term)
        });
        out.push_str("<ul>\n");
        for (index, (at, period)) in cards.iter().enumerate() {
            let mut line = format!(
                "{}, {}",
                escape_html(&row[*at].tariff.name),
                self.period(period, label.filter(|_| marked == Some(index)))
            );
            if !own[*at].is_empty() {
                line.push_str(&format!("<br>{}", escape_html(&own[*at].join(", "))));
            }
            let note = note_lines(notes[*at]);
            if !shared && !note.is_empty() {
                line.push_str(&format!("<br>{note}"));
            }
            out.push_str(&format!("<li>{line}</li>\n"));
        }
        out.push_str("</ul>\n");
    }

    fn period(&self, period: &PeriodOffer, tag: Option<&str>) -> String {
        let lang = self.lang;
        let mut line = escape_html(&term_name(period, lang));
        if let Some(tag) = tag {
            line.push_str(&format!(" ({})", escape_html(tag)));
        }
        line.push_str(" — ");
        if let Some(promotion) = &period.promotion {
            line.push_str(&format!(
                "<s>{}</s> ",
                escape_html(&money(promotion.full_price, lang))
            ));
        }
        line.push_str(&escape_html(&money(period.price, lang)));
        if period.days >= SHORT_PERIOD_DAYS {
            let monthly = fill(
                word("plans.per_month", lang),
                &[("price", &money(period.per_month, lang))],
            );
            line.push_str(&format!(", {}", escape_html(&monthly)));
            if let Some(percent) = period
                .savings_percent
                .filter(|percent| *percent > 0 && period.promotion.is_none())
            {
                let savings = fill(word("plans.savings", lang), &[("n", &percent.to_string())]);
                line.push_str(&format!(", {}", escape_html(&savings)));
            }
        }
        line
    }

    fn servers(&self, servers: &Servers, out: &mut String) {
        let lang = self.lang;
        let apps = apps_of(servers);
        if self.lines.is_empty() && apps.is_empty() {
            return;
        }
        out.push_str("<section id=\"servers\">\n");
        if !self.lines.is_empty() {
            element(
                out,
                "h2",
                &self.title_or(&servers.servers_title, "servers.title"),
            );
            let mut text = self
                .lines
                .iter()
                .map(|(name, countries)| format!("{name}: {countries}."))
                .collect::<Vec<_>>()
                .join(" ");
            let note = self.standard_text(&servers.servers_note, "servers.note");
            if !note.is_empty() {
                text.push(' ');
                text.push_str(&note);
            }
            element(out, "p", &text);
        }
        if !apps.is_empty() {
            element(out, "h2", &self.title_or(&servers.apps_title, "apps.title"));
            let note = self.standard_text(&servers.apps_note, "apps.note");
            let mut text = format!("{}.", join_and(apps, lang));
            if !note.is_empty() {
                text.push(' ');
                text.push_str(&note);
            }
            element(out, "p", &text);
        }
        out.push_str("</section>\n");
    }

    fn faq(&self, list: &ListBlock, out: &mut String) {
        out.push_str("<section id=\"faq\">\n");
        element(out, "h2", &self.title_or(&list.title, "faq.title"));
        for item in self.items(BlockKind::Faq, list) {
            element(out, "h3", &item.title);
            element(out, "p", &item.text);
        }
        out.push_str("</section>\n");
    }

    fn cta_title(&self) -> String {
        let lang = self.lang;
        if self.view.trial > 0 {
            fill(
                word("cta.trial", lang),
                &[("days", &count(self.view.trial.into(), "day", lang))],
            )
        } else if let Some(from) = self.from {
            fill(word("cta.from", lang), &[("price", &money(from, lang))])
        } else {
            word("cta.plain", lang).to_string()
        }
    }

    fn cta(&self, cta: &Cta, out: &mut String) {
        let lang = self.lang;
        let title = words_in(&cta.title, lang, true)
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| self.cta_title());
        let text_key = if self.view.trial > 0 {
            "cta.text.trial"
        } else {
            "cta.text.plain"
        };
        out.push_str("<section id=\"start\">\n");
        element(out, "h2", &title);
        element(out, "p", &self.standard_text(&cta.text, text_key));
        links(
            out,
            "p",
            &self.resolve_all(cta.buttons.as_deref(), &CTA_LINKS),
        );
        out.push_str("</section>\n");
    }

    fn footer(&self, footer: &Footer, out: &mut String) {
        let lang = self.lang;
        let year = self.view.year.to_string();
        out.push_str("<footer>\n");
        match words_in(&footer.text, lang, false) {
            Some(text) if text.trim().is_empty() => {}
            Some(text) => out.push_str(&format!(
                "<p>{}</p>\n",
                landing_markup::html(&text.replace("{year}", &year))
            )),
            None => element(
                out,
                "p",
                &format!("© {year} {}", self.view.brand.to_uppercase()),
            ),
        }
        let mut all = self.resolve_all(footer.links.as_deref(), &FOOTER_LINKS);
        all.extend(self.view.documents.iter().map(|document| Resolved {
            label: document_title(document, lang),
            href: document.url.clone(),
        }));
        links(out, "nav", &all);
        out.push_str("</footer>\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sn_domain::ids::{CategoryId, PeriodId, TariffId};
    use sn_domain::landing::{LandingConfig, PlansLayout};
    use sn_domain::tariff::{Category, CurrencyPrices, DevicePolicy, ExtraDevices};
    use sn_services::checkout::PublicTariff;

    fn period(id: i64, days: u32, months: u32, price: i64, per_month: i64) -> PeriodOffer {
        PeriodOffer {
            traffic_limit_bytes: None,
            period_id: PeriodId(id),
            days,
            months,
            price: Money::new(price, Currency::Rub),
            per_month: Money::new(per_month, Currency::Rub),
            savings_percent: None,
            stars: None,
            stars_per_month: None,
            stars_savings_percent: None,
            promotion: None,
        }
    }

    fn in_usd(mut period: PeriodOffer) -> PeriodOffer {
        period.price.currency = Currency::Usd;
        period.per_month.currency = Currency::Usd;
        period
    }

    fn offer(id: i64, name: &str, countries: &[&str], periods: Vec<PeriodOffer>) -> PublicOffer {
        PublicOffer {
            category: Category {
                id: CategoryId(1),
                name: "Основные".into(),
                sort: 0,
                visible: true,
                subscription_limit: None,
            },
            tariff: PublicTariff {
                id: TariffId(id),
                category_id: CategoryId(1),
                name: name.into(),
                description: None,
                devices: DevicePolicy {
                    included: 3,
                    extra: None,
                },
                traffic: TrafficPolicy::UNLIMITED,
            },
            periods,
            countries: countries.iter().map(|code| (*code).to_string()).collect(),
        }
    }

    fn documents() -> Vec<PublicDocument> {
        vec![PublicDocument {
            title: "Оферта".into(),
            title_en: Some(" Terms ".into()),
            url: "/offer".into(),
            page: true,
        }]
    }

    fn view<'a>(
        lang: Locale,
        blocks: &'a [Block],
        offers: &'a [PublicOffer],
        documents: &'a [PublicDocument],
    ) -> View<'a> {
        View {
            lang,
            brand: "Тихий VPN",
            currency: Currency::Rub,
            trial: 3,
            bot: Some(bot_link("@quiet_bot")),
            support: Some("https://t.me/quiet_help"),
            year: 2026,
            blocks,
            offers,
            documents,
        }
    }

    fn readable(html: String) -> String {
        html.replace(NBSP, " ")
    }

    fn assert_has(html: &str, parts: &[&str]) {
        for part in parts {
            assert!(html.contains(part), "нет «{part}» в\n{html}");
        }
    }

    #[test]
    fn таблица_текстов_читается_целиком() {
        assert!(TEXTS.words.len() >= 60, "{}", TEXTS.words.len());
        assert!(
            TEXTS
                .words
                .values()
                .all(|[ru, en]| !ru.is_empty() && !en.is_empty())
        );
        assert_eq!(TEXTS.plurals.len(), 3);
        assert_eq!(TEXTS.apps.len(), 6);
        assert!(TEXTS.countries.len() >= 40);
        assert_eq!(KNOWN.get("Личный кабинет"), Some(&"Your account"));
    }

    #[test]
    fn стандартный_лендинг_по_русски_со_всеми_блоками() {
        let blocks = LandingConfig::standard().blocks;
        let mut quarter = period(2, 90, 3, 49_900, 16_633);
        quarter.savings_percent = Some(16);
        let offers = vec![offer(
            1,
            "Стандарт",
            &["NL", "de"],
            vec![period(1, 30, 1, 19_900, 19_900), quarter],
        )];
        let documents = documents();
        let html = readable(render(&view(Locale::Ru, &blocks, &offers, &documents)));
        assert!(
            html.starts_with(
                "<div class=\"sn-static\">\n<main>\n<section>\n<h1>Подключение за минуту</h1>\n"
            ),
            "{html}"
        );
        assert_has(
            &html,
            &[
                "<p>Купите подписку в личном кабинете на сайте или в Telegram-боте, как вам удобнее.",
                "<p><a href=\"/cabinet\">Начать в браузере</a> <a href=\"https://t.me/quiet_bot\">Начать в Telegram</a></p>",
                "<p>Первые 3 дня бесплатно, оплата не нужна</p>",
                "<section id=\"ways\">\n<h2>Где удобнее, там и пользуйтесь</h2>\n<h3>Личный кабинет в браузере</h3>",
                "<p><a href=\"/cabinet\">Открыть кабинет</a></p>",
                "<h3>Telegram-бот и мини-приложение</h3>",
                "<p><a href=\"https://t.me/quiet_bot\">Открыть бота</a></p>",
                "<section id=\"steps\">\n<h2>Как подключиться</h2>\n<ol>\n<li>\n<h3>Выберите тариф</h3>",
                "<p>Через СБП, картой российского банка, ЮMoney или звёздами Telegram.</p>",
                "<section id=\"plans\">\n<h2>Тарифы</h2>\n<p>Во всех вариантах: 3 устройства, трафик без лимита, серверы в Нидерландах и Германии.</p>",
                "<li>1 месяц — 199 ₽, 199 ₽ в месяц</li>",
                "<li>3 месяца — 499 ₽, 166 ₽ в месяц, выгоднее на 16%</li>",
                "<h2>Серверы</h2>\n<p>Стандарт: Нидерланды и Германия. Переключаться между странами можно в приложении.</p>",
                "<h2>Приложения</h2>\n<p>Happ, v2rayTun, Hiddify, Streisand, Clash Verge и NekoBox. Кабинет и бот подскажут, какое поставить на ваше устройство.</p>",
                "<h3>Чем кабинет отличается от бота?</h3>",
                "<h3>Сколько устройств можно подключить?</h3>\n<p>В тариф входят 3 устройства.</p>",
                "<p>Напомним заранее в боте. Если включено автопродление, оплата спишется с баланса или сохранённой карты.</p>",
                "<section id=\"start\">\n<h2>3 дня бесплатно</h2>\n<p>Откройте кабинет или бота и включите пробный период.</p>\n<p><a href=\"/cabinet\">Личный кабинет</a> <a href=\"https://t.me/quiet_bot\">Telegram-бот</a></p>",
                "</main>\n<footer>\n<p>© 2026 ТИХИЙ VPN</p>\n<nav><a href=\"https://t.me/quiet_help\">Поддержка</a> <a href=\"https://t.me/quiet_bot\">Telegram-бот</a> <a href=\"/cabinet\">Личный кабинет</a> <a href=\"/offer\">Оферта</a></nav>\n</footer>\n</div>\n",
            ],
        );
        let order: Vec<usize> = [
            "<h1>",
            "id=\"ways\"",
            "id=\"steps\"",
            "id=\"plans\"",
            "id=\"servers\"",
            "id=\"faq\"",
            "id=\"start\"",
            "<footer>",
        ]
        .iter()
        .map(|part| html.find(part).unwrap())
        .collect();
        assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{html}");
    }

    #[test]
    fn флаги_стран_не_меняют_текст_для_поисковиков() {
        let offers = vec![offer(
            1,
            "Стандарт",
            &["NL", "FI"],
            vec![period(1, 30, 1, 19_900, 19_900)],
        )];
        let standard = LandingConfig::standard().blocks;
        let flags = LandingConfig::parse(&[
            serde_json::json!({ "kind": "plans", "flags": true }),
            serde_json::json!({ "kind": "servers", "flags": true }),
        ])
        .unwrap()
        .blocks;
        assert_ne!(standard, flags);
        let html = render(&view(Locale::Ru, &flags, &offers, &[]));
        assert_eq!(html, render(&view(Locale::Ru, &standard, &offers, &[])));
        assert!(
            readable(html).contains("серверы в Нидерландах и Финляндии"),
            "флаги не убирают названия стран"
        );
    }

    #[test]
    fn стандартный_лендинг_по_английски_в_долларах() {
        let blocks = LandingConfig::standard().blocks;
        let offers = vec![offer(
            1,
            "Standard",
            &["NL", "DE", "XY"],
            vec![
                in_usd(period(1, 30, 1, 199, 199)),
                in_usd(period(2, 7, 0, 99_999, 99_999)),
            ],
        )];
        let documents = documents();
        let mut english = view(Locale::En, &blocks, &offers, &documents);
        english.currency = Currency::Usd;
        english.trial = 1;
        let html = readable(render(&english));
        assert_has(
            &html,
            &[
                "<h1>Connect in a minute</h1>",
                "<p>First 1 day free, no payment needed</p>",
                "<a href=\"/cabinet\">Start in the browser</a>",
                "<h2>Use it wherever suits you</h2>",
                "<p>With crypto (USDT, TON, BTC), a Visa or Mastercard from any country, or Telegram Stars.</p>",
                "<p>Every option includes 3 devices, unlimited traffic, servers in the Netherlands, Germany and XY.</p>",
                "<li>1 month — $1.99, $1.99 a month</li>",
                "<li>7 days — $999.99</li>",
                "<p>Standard: Netherlands, Germany and XY. You can switch between countries in the app.</p>",
                "<p>We&#39;ll remind you in the bot ahead of time. If auto-renewal is on, the payment is taken from your balance.</p>",
                "<h2>1 day free</h2>",
                "<nav><a href=\"https://t.me/quiet_help\">Support</a> <a href=\"https://t.me/quiet_bot\">Telegram bot</a> <a href=\"/cabinet\">Your account</a> <a href=\"/offer\">Terms</a></nav>",
            ],
        );
        assert!(!html.contains("Подключение"), "{html}");
    }

    #[test]
    fn свои_тексты_экранируются_а_ссылки_без_цели_пропадают() {
        let blocks = LandingConfig {
            blocks: vec![
                Block::Hero(Hero {
                    title: Text::ru("Тихий <VPN> & \"друзья\""),
                    lead: Text::ru(""),
                    note: Text {
                        ru: Some("Без карты".into()),
                        en: Some("No card".into()),
                    },
                    buttons: Some(vec![
                        Link {
                            label: Text::ru("Тарифы"),
                            to: "#plans".into(),
                        },
                        Link {
                            label: Text::ru("Шаги"),
                            to: "#steps".into(),
                        },
                        Link {
                            label: Text::ru("Сайт"),
                            to: "https://example.com/x?a=1&b=2".into(),
                        },
                        Link {
                            label: Text::ru("Плохая"),
                            to: "javascript:alert(1)".into(),
                        },
                        Link {
                            label: Text::ru(" "),
                            to: "cabinet".into(),
                        },
                    ]),
                    art: Some(Art::Image),
                    image: Some(LandingImage {
                        tag: "0123456789abcdef".into(),
                        kind: Some(ImageKind::Webp),
                        width: 640,
                        height: 480,
                        url: None,
                    }),
                }),
                Block::Steps(ListBlock {
                    on: false,
                    ..ListBlock::default()
                }),
                Block::Features(ListBlock {
                    items: Some(vec![
                        Item {
                            title: Text::ru("Через бота"),
                            link: Some(Link {
                                label: Text::ru("Бот"),
                                to: TARGET_BOT.into(),
                            }),
                            ..Item::default()
                        },
                        Item {
                            title: Text::ru("Своё приложение"),
                            text: Text::ru("Ставится <сразу>"),
                            image: Some(LandingImage {
                                tag: "fedcba9876543210".into(),
                                kind: Some(ImageKind::Png),
                                url: Some("/api/public/landing/fedcba9876543210.png".into()),
                                ..LandingImage::default()
                            }),
                            ..Item::default()
                        },
                        Item {
                            std: Some("unknown".into()),
                            ..Item::default()
                        },
                    ]),
                    ..ListBlock::default()
                }),
                Block::Footer(Footer {
                    text: Text::ru("© {year} Тихий"),
                    links: Some(Vec::new()),
                }),
            ],
            css: Default::default(),
        }
        .arranged()
        .blocks;
        let offers = Vec::new();
        let documents = Vec::new();
        let mut russian = view(Locale::Ru, &blocks, &offers, &documents);
        russian.bot = None;
        let html = readable(render(&russian));
        assert_has(
            &html,
            &[
                "<h1>Тихий &lt;VPN&gt; &amp; &quot;друзья&quot;</h1>\n<p><a href=\"#plans\">Тарифы</a> <a href=\"https://example.com/x?a=1&amp;b=2\">Сайт</a></p>\n<p>Без карты</p>\n<img src=\"/api/public/landing/0123456789abcdef.webp\" alt=\"\" loading=\"lazy\" width=\"640\" height=\"480\">\n</section>",
                "<section id=\"ways\">\n<h2>Где удобнее, там и пользуйтесь</h2>\n<img src=\"/api/public/landing/fedcba9876543210.png\" alt=\"\" loading=\"lazy\">\n<h3>Своё приложение</h3>\n<p>Ставится &lt;сразу&gt;</p>\n</section>",
                "<footer>\n<p>© 2026 Тихий</p>\n</footer>",
            ],
        );
        for absent in [
            "Купите подписку",
            "Шаги",
            "javascript",
            "Через бота",
            "id=\"steps\"",
            "id=\"plans\"",
            "Подключение за минуту",
            "<nav>",
        ] {
            assert!(!html.contains(absent), "{absent}\n{html}");
        }
        let html = readable(render(&View {
            lang: Locale::En,
            ..russian
        }));
        assert_has(
            &html,
            &[
                "<h1>Connect in a minute</h1>",
                "<a href=\"#plans\">Plans</a> <a href=\"https://example.com/x?a=1&amp;b=2\">Сайт</a>",
                "<p>No card</p>",
                "<h3>Своё приложение</h3>",
            ],
        );
    }

    #[test]
    fn без_тарифов_бота_и_пробного_периода() {
        let blocks = LandingConfig::standard().blocks;
        let offers = Vec::new();
        let documents = Vec::new();
        let mut empty = view(Locale::Ru, &blocks, &offers, &documents);
        empty.bot = None;
        empty.support = None;
        empty.trial = 0;
        empty.currency = Currency::Usd;
        let html = readable(render(&empty));
        assert_has(
            &html,
            &[
                "<p><a href=\"/cabinet\">Начать в браузере</a></p>\n</section>",
                "<section id=\"servers\">\n<h2>Приложения</h2>",
                "<h3>Сколько устройств можно подключить?</h3>\n<p>Сколько устройств входит, указано в тарифе.</p>",
                "<h2>Оформите подписку</h2>\n<p>Откройте кабинет или бота и выберите тариф.</p>",
                "<nav><a href=\"/cabinet\">Личный кабинет</a></nav>",
            ],
        );
        for absent in [
            "id=\"plans\"",
            "<h2>Серверы</h2>",
            "Telegram-бот и мини-приложение",
            "бесплатно",
            "t.me",
        ] {
            assert!(!html.contains(absent), "{absent}\n{html}");
        }
        let mut no_apps = LandingConfig::standard().blocks;
        for block in &mut no_apps {
            if let Block::Servers(servers) = block {
                servers.apps = Some(Vec::new());
            }
        }
        let html = render(&View {
            blocks: &no_apps,
            ..empty
        });
        assert!(!html.contains("id=\"servers\""), "{html}");
    }

    #[test]
    fn у_одинаковых_тарифов_с_разными_сроками_ответ_про_устройства_по_выделенному_или_первому() {
        let mut blocks = LandingConfig::standard().blocks;
        let mut second = offer(2, "Квартал", &[], vec![period(2, 90, 3, 49_900, 16_633)]);
        second.tariff.devices.extra = Some(ExtraDevices {
            max: 2,
            monthly: CurrencyPrices {
                usd: Some(199),
                rub: Some(9_900),
            },
            monthly_stars: None,
            offer_new: true,
        });
        let mut offers = vec![
            offer(1, "Месяц", &[], vec![period(1, 30, 1, 19_900, 19_900)]),
            second,
        ];
        let documents = Vec::new();
        let html = readable(render(&view(Locale::Ru, &blocks, &offers, &documents)));
        assert!(
            html.contains("<p>В тариф входят 3 устройства.</p>"),
            "{html}"
        );
        for block in &mut blocks {
            if let Block::Plans(plans) = block {
                plans.featured = Some(Term::Months(3));
            }
        }
        let html = readable(render(&view(Locale::Ru, &blocks, &offers, &documents)));
        assert!(
            html.contains("<p>В тариф входят 3 устройства. Ещё 2 можно докупить в кабинете или в боте, 99 ₽ в месяц за каждое.</p>"),
            "{html}"
        );
        assert!(html.contains("<h2>3 дня бесплатно</h2>"));
        offers[0].periods.push(period(3, 365, 12, 159_900, 13_325));
        let mut paid = view(Locale::Ru, &blocks, &offers, &documents);
        paid.trial = 0;
        let html = readable(render(&paid));
        assert!(
            html.contains("<p>В тариф входят 3 устройства.</p>"),
            "{html}"
        );
        assert!(html.contains("<h2>От 133 ₽ в месяц</h2>"), "{html}");
    }

    #[test]
    fn тарифы_разных_категорий_и_описание_без_разметки() {
        let blocks = LandingConfig::standard().blocks;
        let mut family = offer(2, "Семья", &[], vec![period(2, 30, 1, 29_900, 29_900)]);
        family.category.id = CategoryId(2);
        family.category.name = "Для семьи".into();
        family.tariff.description =
            Some("<b>Быстрый</b> &amp; надёжный\n\n<i>Без логов</i>".into());
        family.tariff.traffic = TrafficPolicy {
            limit_bytes: Some(50 * 1_073_741_824),
            reset: TrafficReset::Month,
        };
        let offers = vec![
            offer(1, "Один", &[], vec![period(1, 30, 1, 19_900, 19_900)]),
            offer(3, "Два", &[], vec![period(3, 30, 1, 24_900, 24_900)]),
            family,
        ];
        let documents = Vec::new();
        let html = readable(render(&view(Locale::Ru, &blocks, &offers, &documents)));
        assert_has(
            &html,
            &[
                "<h2>Тарифы</h2>\n<h3>Основные</h3>\n<h4>Один</h4>",
                "<h4>Два</h4>",
                "<h3>Для семьи</h3>\n<p>Быстрый &amp; надёжный<br>Без логов</p>\n<p>В этом тарифе: 3 устройства, 50 ГБ в месяц.</p>",
            ],
        );
        assert!(!html.contains("Семья</h"), "{html}");
    }

    #[test]
    fn у_тарифов_с_одним_сроком_описание_стоит_у_своего_срока() {
        let blocks = LandingConfig {
            blocks: vec![Block::Plans(Plans {
                featured: Some(Term::Months(12)),
                featured_label: Text {
                    ru: Some("Выгоднее всего".into()),
                    en: None,
                },
                ..Plans::default()
            })],
            css: Default::default(),
        }
        .arranged()
        .blocks;
        let mut offers = vec![
            offer(1, "Месяц", &[], vec![period(1, 30, 1, 15_000, 15_000)]),
            offer(2, "Два месяца", &[], vec![period(2, 60, 2, 28_000, 14_000)]),
            offer(3, "Год", &[], vec![period(3, 365, 12, 144_000, 12_000)]),
            offer(4, "Год+", &[], vec![period(4, 366, 12, 144_000, 12_000)]),
        ];
        offers[1].tariff.description = Some(" Скидка -5% ".into());
        offers[2].tariff.description = Some(
            "<b>Скидка -20%</b>\n\nПлюс <a href=\"https://example.com/promo\">2 недели</a> в подарок"
                .into(),
        );
        let documents = Vec::new();
        let html = readable(render(&view(Locale::Ru, &blocks, &offers, &documents)));
        assert_has(
            &html,
            &[
                "<section id=\"plans\">\n<h2>Тарифы</h2>\n<p>Во всех вариантах: 3 устройства, трафик без лимита.</p>\n<ul>\n<li>1 месяц — 150 ₽, 150 ₽ в месяц</li>\n<li>2 месяца — 280 ₽, 140 ₽ в месяц<br>Скидка -5%</li>\n<li>12 месяцев (Выгоднее всего) — 1 440 ₽, 120 ₽ в месяц<br>Скидка -20%<br>Плюс 2 недели в подарок</li>\n<li>12 месяцев — 1 440 ₽, 120 ₽ в месяц</li>\n</ul>\n</section>",
            ],
        );
        for offer in &mut offers {
            offer.tariff.description = Some("Одно описание на всех\n".into());
        }
        offers[0].tariff.description = Some(" Одно описание на всех".into());
        let html = readable(render(&view(Locale::Ru, &blocks, &offers, &documents)));
        assert_has(
            &html,
            &[
                "<section id=\"plans\">\n<h2>Тарифы</h2>\n<p>Одно описание на всех</p>\n<p>Во всех вариантах: 3 устройства, трафик без лимита.</p>\n<ul>\n<li>1 месяц — 150 ₽, 150 ₽ в месяц</li>\n<li>2 месяца — 280 ₽, 140 ₽ в месяц</li>\n",
            ],
        );
        assert_eq!(html.matches("Одно описание на всех").count(), 1, "{html}");
    }

    #[test]
    fn тарифы_одним_рядом_идут_по_списку_без_скрытых() {
        let mut blocks = LandingConfig {
            blocks: vec![Block::Plans(Plans {
                featured: Some(Term::Months(12)),
                featured_label: Text {
                    ru: Some("Выгоднее всего".into()),
                    en: None,
                },
                layout: PlansLayout::Row,
                order: vec![3, 1],
                hidden: vec![2],
                ..Plans::default()
            })],
            css: Default::default(),
        }
        .arranged()
        .blocks;
        let mut family = offer(
            3,
            "Семья",
            &["NL"],
            vec![
                period(5, 30, 1, 44_900, 44_900),
                period(6, 365, 12, 429_000, 35_800),
            ],
        );
        family.category.id = CategoryId(2);
        family.category.name = "Для семьи".into();
        family.tariff.devices.included = 10;
        family.tariff.description = Some("Можно <b>поделиться</b>".into());
        let offers = vec![
            offer(
                1,
                "Старт",
                &["NL"],
                vec![
                    period(1, 30, 1, 19_900, 19_900),
                    period(2, 365, 12, 179_000, 14_900),
                ],
            ),
            offer(2, "Скрытый", &["NL"], vec![period(3, 30, 1, 9_900, 9_900)]),
            family,
            offer(4, "Новый", &["NL"], vec![period(7, 90, 3, 49_900, 16_600)]),
        ];
        let documents = Vec::new();
        let mut shown = view(Locale::Ru, &blocks, &offers, &documents);
        shown.trial = 0;
        let html = readable(render(&shown));
        assert_has(
            &html,
            &[
                "<section id=\"plans\">\n<h2>Тарифы</h2>\n<p>Во всех вариантах: трафик без лимита, серверы в Нидерландах.</p>\n<ul>\n<li>Семья, 1 месяц — 449 ₽, 449 ₽ в месяц<br>10 устройств<br>Можно поделиться</li>\n<li>Семья, 12 месяцев (Выгоднее всего) — 4 290 ₽, 358 ₽ в месяц<br>10 устройств<br>Можно поделиться</li>\n<li>Старт, 1 месяц — 199 ₽, 199 ₽ в месяц<br>3 устройства</li>\n<li>Старт, 12 месяцев — 1 790 ₽, 149 ₽ в месяц<br>3 устройства</li>\n<li>Новый, 3 месяца — 499 ₽, 166 ₽ в месяц<br>3 устройства</li>\n</ul>\n</section>",
                "<p>В тариф входят 10 устройств.</p>",
                "<h2>От 149 ₽ в месяц</h2>",
            ],
        );
        assert!(!html.contains("Скрытый"), "{html}");
        assert!(!html.contains("Для семьи"), "{html}");
        for block in &mut blocks {
            if let Block::Plans(plans) = block {
                plans.hidden = vec![1, 2, 3, 4];
            }
        }
        let html = readable(render(&view(Locale::Ru, &blocks, &offers, &documents)));
        assert!(!html.contains("<section id=\"plans\">"), "{html}");
    }

    #[test]
    fn разметка_подвала_и_подпись_выделенного_срока() {
        let blocks = LandingConfig {
            blocks: vec![
                Block::Plans(Plans {
                    featured: Some(Term::Months(12)),
                    featured_label: Text {
                        ru: Some("Выгоднее <всего>".into()),
                        en: Some("Best value".into()),
                    },
                    ..Plans::default()
                }),
                Block::Footer(Footer {
                    text: Text {
                        ru: Some(
                            "© {year} <b>ООО «Тихий»</b> & <a href=\"https://example.com/?a=1&amp;b=2\">сайт</a> <img src=x onerror=alert(1)>"
                                .into(),
                        ),
                        en: Some("<i>Quiet</i> <a href=\"javascript:alert(1)\">x</a>".into()),
                    },
                    links: Some(Vec::new()),
                }),
            ],
            css: Default::default(),
        }
        .arranged()
        .blocks;
        let offers = vec![
            offer(
                1,
                "Стандарт",
                &[],
                vec![
                    period(1, 30, 1, 19_900, 19_900),
                    period(2, 365, 12, 159_900, 13_325),
                    period(3, 366, 12, 159_900, 13_325),
                ],
            ),
            offer(2, "Неделя", &[], vec![period(4, 7, 0, 9_900, 9_900)]),
        ];
        let documents = Vec::new();
        let html = readable(render(&view(Locale::Ru, &blocks, &offers, &documents)));
        assert_has(
            &html,
            &[
                "<li>1 месяц — 199 ₽, 199 ₽ в месяц</li>\n<li>12 месяцев (Выгоднее &lt;всего&gt;) — 1 599 ₽, 133 ₽ в месяц</li>\n<li>12 месяцев — 1 599 ₽",
                "<li>7 дней — 99 ₽</li>",
                "<footer>\n<p>© 2026 <b>ООО «Тихий»</b> &amp; <a href=\"https://example.com/?a=1&amp;b=2\">сайт</a> &lt;img src=x onerror=alert(1)&gt;</p>\n</footer>",
            ],
        );
        let html = readable(render(&view(Locale::En, &blocks, &offers, &documents)));
        assert_has(
            &html,
            &[
                "12 months (Best value) — ",
                "<footer>\n<p><i>Quiet</i> x</p>\n</footer>",
            ],
        );
        let mut days = blocks.clone();
        for block in &mut days {
            if let Block::Plans(plans) = block {
                plans.featured = Some(Term::Days(7));
                plans.featured_label = Text::default();
            }
        }
        let html = readable(render(&view(Locale::Ru, &days, &offers, &documents)));
        assert!(html.contains("<li>7 дней — 99 ₽</li>"), "{html}");
        assert!(!html.contains(" ("), "{html}");
    }

    #[test]
    fn числа_деньги_и_подстановки_как_на_сайте() {
        assert_eq!(group_digits(1_990, Locale::Ru), format!("1{NBSP}990"));
        assert_eq!(group_digits(1_234_567, Locale::En), "1,234,567");
        assert_eq!(group_digits(999, Locale::Ru), "999");
        assert_eq!(
            money(Money::new(199_000, Currency::Rub), Locale::Ru),
            format!("1{NBSP}990{NBSP}₽")
        );
        assert_eq!(
            money(Money::new(199_050, Currency::Rub), Locale::En),
            "₽1,991"
        );
        assert_eq!(money(Money::new(699, Currency::Usd), Locale::Ru), "$6.99");
        assert_eq!(
            money(Money::new(123_456, Currency::Usd), Locale::En),
            "$1,234.56"
        );
        assert_eq!(
            money(Money::new(-500, Currency::Usd), Locale::En),
            "\u{2212}$5.00"
        );
        for (n, ru, en) in [
            (1, "1 день", "1 day"),
            (2, "2 дня", "2 days"),
            (5, "5 дней", "5 days"),
            (11, "11 дней", "11 days"),
            (21, "21 день", "21 days"),
            (22, "22 дня", "22 days"),
            (112, "112 дней", "112 days"),
        ] {
            assert_eq!(readable(count(n, "day", Locale::Ru)), ru);
            assert_eq!(readable(count(n, "day", Locale::En)), en);
        }
        assert_eq!(
            fill("{a} и {b} {c} {", &[("a", "{b}"), ("b", "2")]),
            "{b} и 2 {c} {"
        );
        assert_eq!(bot_link("quiet_bot"), "https://t.me/quiet_bot");
        assert!(web_link("HTTPS://Example.com/a"));
        assert!(!web_link("https://"));
        assert!(!web_link("https://a b"));
        assert!(!web_link("/cabinet"));
        assert_eq!(
            countries_in(&["nl".into(), "ph".into()], Locale::En).as_deref(),
            Some("the Netherlands and the Philippines")
        );
        assert_eq!(countries_in(&["PH".into()], Locale::Ru), None);
        assert_eq!(country_name("XX", Locale::Ru), "");
    }
}
