use crate::access::Permission;
use crate::cabinet_css::CabinetCss;
use crate::client::Languages;
use crate::ids::SquadId;
use crate::image::{FAVICON_RULES, ImageKind, ImageRules, LOGO_RULES};
use crate::landing::LandingConfig;
use crate::miniapp::MiniAppConfig;
use crate::money::{Currency, Money};
use crate::payment::providers;
use crate::pricing::{TopUpLimits, topup_presets};
use crate::traffic::TrafficPolicy;
use crate::username_template::UsernameTemplate;
use chrono::{DateTime, FixedOffset, Offset, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FieldKind {
    Text,
    Secret,
    Number,
    Flag,
    Url,
    Select { options: &'static [&'static str] },
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FieldCase {
    pub when: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<&'static str>,
}

impl FieldCase {
    pub const fn new(when: &'static str) -> Self {
        FieldCase {
            when,
            hint: None,
            placeholder: None,
        }
    }

    pub const fn hint(mut self, hint: &'static str) -> Self {
        self.hint = Some(hint);
        self
    }

    pub const fn placeholder(mut self, placeholder: &'static str) -> Self {
        self.placeholder = Some(placeholder);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FieldDepends {
    pub on: &'static str,
    pub cases: &'static [FieldCase],
    pub reset: bool,
}

impl FieldDepends {
    pub fn case(&self, value: &str) -> Option<&'static FieldCase> {
        self.cases.iter().find(|c| c.when == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SettingField {
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub kind: FieldKind,
    pub required: bool,
    pub default: Option<&'static str>,
    pub large: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<&'static [&'static str]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depends: Option<FieldDepends>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub need: Option<Permission>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub origin: bool,
}

impl SettingField {
    const fn base(
        key: &'static str,
        label: &'static str,
        hint: &'static str,
        kind: FieldKind,
        required: bool,
    ) -> Self {
        SettingField {
            key,
            label,
            hint,
            kind,
            required,
            default: None,
            large: false,
            labels: None,
            depends: None,
            need: None,
            origin: false,
        }
    }

    pub const fn text(key: &'static str, label: &'static str, hint: &'static str) -> Self {
        Self::base(key, label, hint, FieldKind::Text, true)
    }

    pub const fn secret(key: &'static str, label: &'static str, hint: &'static str) -> Self {
        Self::base(key, label, hint, FieldKind::Secret, true)
    }

    pub const fn number(key: &'static str, label: &'static str, hint: &'static str) -> Self {
        Self::base(key, label, hint, FieldKind::Number, false)
    }

    pub const fn flag(key: &'static str, label: &'static str, hint: &'static str) -> Self {
        Self::base(key, label, hint, FieldKind::Flag, false)
    }

    pub const fn url(key: &'static str, label: &'static str, hint: &'static str) -> Self {
        Self::base(key, label, hint, FieldKind::Url, true)
    }

    pub const fn select(
        key: &'static str,
        label: &'static str,
        hint: &'static str,
        options: &'static [&'static str],
    ) -> Self {
        Self::base(key, label, hint, FieldKind::Select { options }, true)
    }

    pub const fn list(key: &'static str, label: &'static str, hint: &'static str) -> Self {
        Self::base(key, label, hint, FieldKind::List, false)
    }

    pub const fn optional(mut self) -> Self {
        self.required = false;
        self
    }

    pub const fn with_default(mut self, value: &'static str) -> Self {
        self.default = Some(value);
        self
    }

    pub const fn large(mut self) -> Self {
        self.large = true;
        self
    }

    pub const fn labels(mut self, labels: &'static [&'static str]) -> Self {
        self.labels = Some(labels);
        self
    }

    pub const fn depends(
        mut self,
        on: &'static str,
        cases: &'static [FieldCase],
        reset: bool,
    ) -> Self {
        self.depends = Some(FieldDepends { on, cases, reset });
        self
    }

    pub const fn need(mut self, permission: Permission) -> Self {
        self.need = Some(permission);
        self
    }

    pub const fn origin(mut self) -> Self {
        self.origin = true;
        self
    }

    pub const fn is_secret(&self) -> bool {
        matches!(self.kind, FieldKind::Secret)
    }
}

pub fn missing_required(
    schema: &[SettingField],
    config: &serde_json::Map<String, serde_json::Value>,
) -> Vec<&'static str> {
    schema
        .iter()
        .filter(|f| f.required && f.default.is_none())
        .filter(|f| match config.get(f.key) {
            None | Some(serde_json::Value::Null) => true,
            Some(serde_json::Value::String(s)) => s.trim().is_empty(),
            Some(_) => false,
        })
        .map(|f| f.key)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoRenewSettings {
    pub charge_days_before: u32,
    pub notice_hours_before: u32,
    pub retry_days: u32,
    pub enable_for_new: bool,
    pub use_saved_card: bool,
    pub grace_days: u32,
    pub grace_squad: Option<SquadId>,
    pub grace_traffic_bytes: Option<u64>,
    pub grace_traffic_notify: bool,
}

impl Default for AutoRenewSettings {
    fn default() -> Self {
        AutoRenewSettings {
            charge_days_before: 1,
            notice_hours_before: 0,
            retry_days: 3,
            enable_for_new: true,
            use_saved_card: true,
            grace_days: 0,
            grace_squad: None,
            grace_traffic_bytes: None,
            grace_traffic_notify: false,
        }
    }
}

pub const TRIAL_VARIANTS_MAX: usize = 10;
pub const TRIAL_NAME_MAX: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrialVariant {
    #[serde(default)]
    pub id: u32,
    pub name: String,
    pub enabled: bool,
    pub days: u32,
    pub squads: Vec<SquadId>,
    pub traffic: TrafficPolicy,
    pub devices: u32,
}

impl Default for TrialVariant {
    fn default() -> Self {
        TrialVariant {
            id: 1,
            name: String::new(),
            enabled: true,
            days: 3,
            squads: Vec::new(),
            traffic: TrafficPolicy::UNLIMITED,
            devices: 1,
        }
    }
}

impl TrialVariant {
    pub fn offered(&self) -> bool {
        self.enabled && self.days > 0 && !self.squads.is_empty()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrialAfter {
    #[default]
    Home,
    Connect,
}

impl TrialAfter {
    pub fn is_home(&self) -> bool {
        *self == TrialAfter::Home
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "StoredTrial", into = "StoredTrial")]
pub struct TrialSettings {
    pub enabled: bool,
    pub after: TrialAfter,
    pub each_variant: bool,
    pub with_subscription: bool,
    pub retired: Vec<RetiredVariant>,
    pub variants: Vec<TrialVariant>,
}

impl Default for TrialSettings {
    fn default() -> Self {
        TrialSettings {
            enabled: false,
            after: TrialAfter::default(),
            each_variant: false,
            with_subscription: false,
            retired: Vec::new(),
            variants: vec![TrialVariant::default()],
        }
    }
}

impl TrialSettings {
    pub fn single(
        enabled: bool,
        days: u32,
        squads: Vec<SquadId>,
        traffic: TrafficPolicy,
        devices: u32,
    ) -> Self {
        TrialSettings {
            enabled,
            variants: vec![TrialVariant {
                days,
                squads,
                traffic,
                devices,
                ..TrialVariant::default()
            }],
            ..TrialSettings::default()
        }
    }

    pub fn offered(&self) -> Vec<&TrialVariant> {
        if !self.enabled {
            return Vec::new();
        }
        self.variants.iter().filter(|v| v.offered()).collect()
    }

    pub fn is_offered(&self) -> bool {
        self.enabled && self.variants.iter().any(TrialVariant::offered)
    }

    pub fn offered_variant(&self, id: u32) -> Option<&TrialVariant> {
        self.offered().into_iter().find(|v| v.id == id)
    }

    pub fn shortest_days(&self) -> Option<u32> {
        self.offered().into_iter().map(|v| v.days).min()
    }

    pub fn first(&self) -> Option<&TrialVariant> {
        self.variants.first()
    }

    pub fn after_subscription(&self) -> bool {
        self.each_variant && self.is_offered()
    }

    pub fn beside_subscription(&self, multi: bool) -> bool {
        self.after_subscription() && self.with_subscription && multi
    }

    pub fn top_id(&self) -> u32 {
        self.variants
            .iter()
            .map(|v| v.id)
            .chain(self.retired.iter().map(|v| v.id))
            .max()
            .unwrap_or(0)
    }

    pub fn numbers_named(&self, name: &str) -> Vec<u32> {
        let name = same_name(name);
        self.variants
            .iter()
            .map(|v| (v.id, &v.name))
            .chain(self.retired.iter().map(|v| (v.id, &v.name)))
            .filter(|(_, known)| same_name(sold_as(known)) == name)
            .map(|(id, _)| id)
            .collect()
    }

    pub fn sold(&self, name: &str) -> Option<&TrialVariant> {
        match self.variants.as_slice() {
            [only] => Some(only),
            many => many.iter().find(|v| sold_as(&v.name) == name),
        }
    }

    pub fn numbers_of(&self, variant: &TrialVariant) -> Vec<u32> {
        let name = same_name(&variant.name);
        self.retired
            .iter()
            .filter(|v| same_name(&v.name) == name)
            .map(|v| v.id)
            .chain([variant.id])
            .collect()
    }
}

pub const TRIAL_NAME: &str = "Пробный период";

pub fn sold_as(name: &str) -> &str {
    if name.is_empty() { TRIAL_NAME } else { name }
}

fn same_name(name: &str) -> String {
    name.trim().to_lowercase()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetiredVariant {
    pub id: u32,
    pub name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct StoredTrial {
    enabled: bool,
    #[serde(skip_serializing_if = "TrialAfter::is_home")]
    after: TrialAfter,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    each_variant: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    with_subscription: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    retired: Vec<RetiredVariant>,
    variants: Vec<TrialVariant>,
    days: u32,
    squads: Vec<SquadId>,
    traffic: TrafficPolicy,
    devices: u32,
}

impl Default for StoredTrial {
    fn default() -> Self {
        let first = TrialVariant::default();
        StoredTrial {
            enabled: false,
            after: TrialAfter::default(),
            each_variant: false,
            with_subscription: false,
            retired: Vec::new(),
            variants: Vec::new(),
            days: first.days,
            squads: first.squads,
            traffic: first.traffic,
            devices: first.devices,
        }
    }
}

impl From<StoredTrial> for TrialSettings {
    fn from(stored: StoredTrial) -> Self {
        if !stored.variants.is_empty() {
            return TrialSettings {
                enabled: stored.enabled,
                after: stored.after,
                each_variant: stored.each_variant,
                with_subscription: stored.with_subscription,
                retired: stored.retired,
                variants: stored.variants,
            };
        }
        TrialSettings {
            after: stored.after,
            each_variant: stored.each_variant,
            with_subscription: stored.with_subscription,
            retired: stored.retired,
            ..TrialSettings::single(
                stored.enabled,
                stored.days,
                stored.squads,
                stored.traffic,
                stored.devices,
            )
        }
    }
}

impl From<TrialSettings> for StoredTrial {
    fn from(trial: TrialSettings) -> Self {
        let first = trial
            .variants
            .iter()
            .find(|v| v.offered())
            .or(trial.variants.first())
            .cloned()
            .unwrap_or_default();
        StoredTrial {
            enabled: trial.enabled,
            after: trial.after,
            each_variant: trial.each_variant,
            with_subscription: trial.with_subscription,
            retired: trial.retired,
            days: first.days,
            squads: first.squads,
            traffic: first.traffic,
            devices: first.devices,
            variants: trial.variants,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopUpSettings {
    pub min_minor: i64,
    pub max_minor: i64,
}

impl TopUpSettings {
    pub const fn default_for(currency: Currency) -> Self {
        match currency {
            Currency::Usd => TopUpSettings {
                min_minor: 100,
                max_minor: 100_000,
            },
            Currency::Rub => TopUpSettings {
                min_minor: 10_000,
                max_minor: 10_000_000,
            },
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopUpAmounts(pub BTreeMap<Currency, Vec<i64>>);

impl TopUpAmounts {
    pub fn get(&self, currency: Currency) -> &[i64] {
        self.0.get(&currency).map_or(&[], Vec::as_slice)
    }

    pub fn set(&mut self, currency: Currency, amounts: Vec<i64>) {
        if amounts.is_empty() {
            self.0.remove(&currency);
        } else {
            self.0.insert(currency, amounts);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaymentOrder {
    pub usd: Vec<String>,
    pub rub: Vec<String>,
}

impl Default for PaymentOrder {
    fn default() -> Self {
        PaymentOrder {
            usd: [
                providers::CRYPTOPAY,
                providers::HELEKET,
                providers::LAVA,
                providers::STARS,
            ]
            .map(String::from)
            .to_vec(),
            rub: [
                providers::PLATEGA,
                providers::YOOKASSA,
                providers::YOOMONEY,
                providers::STARS,
                providers::CLOUDPAYMENTS,
                providers::OVERPAY,
                providers::CRYPTOPAY,
            ]
            .map(String::from)
            .to_vec(),
        }
    }
}

impl PaymentOrder {
    pub fn for_currency(&self, currency: Currency) -> &[String] {
        match currency {
            Currency::Usd => &self.usd,
            Currency::Rub => &self.rub,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdminDesign {
    #[default]
    Side,
    Top,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdminTheme {
    #[default]
    Dark,
    Light,
    System,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientDesign {
    #[default]
    Accent,
    Mono,
    Amber,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientTheme {
    Dark,
    Light,
    #[default]
    Client,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionNames {
    #[default]
    Tariff,
    Bot,
    Number,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Appearance {
    #[serde(default)]
    pub admin: AdminDesign,
    #[serde(default)]
    pub admin_theme: AdminTheme,
    #[serde(default)]
    pub client: ClientDesign,
    #[serde(default)]
    pub client_theme: ClientTheme,
    #[serde(default)]
    pub subscription_names: SubscriptionNames,
    #[serde(default)]
    pub show_kopecks: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectMode {
    #[default]
    Ours,
    Remnawave,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectSettings {
    #[serde(default)]
    pub mode: ConnectMode,
    #[serde(default)]
    pub page_config: Option<String>,
    #[serde(default)]
    pub happ_crypt4: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ConnectUpdate {
    #[serde(default)]
    pub mode: ConnectMode,
    #[serde(default)]
    pub page_config: Option<String>,
    #[serde(default)]
    pub happ_crypt4: Option<bool>,
}

pub const SITE_TITLE_MAX: usize = 70;
pub const SITE_DESCRIPTION_MAX: usize = 300;

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteSettings {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default = "yes")]
    pub indexing: bool,
}

impl Default for SiteSettings {
    fn default() -> Self {
        SiteSettings {
            title: None,
            description: None,
            indexing: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteImage {
    Logo,
    Favicon,
}

impl SiteImage {
    pub fn name(self) -> &'static str {
        match self {
            SiteImage::Logo => "logo",
            SiteImage::Favicon => "favicon",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            SiteImage::Logo => keys::LOGO,
            SiteImage::Favicon => keys::FAVICON,
        }
    }

    pub fn rules(self) -> &'static ImageRules {
        match self {
            SiteImage::Logo => &LOGO_RULES,
            SiteImage::Favicon => &FAVICON_RULES,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageMeta {
    pub tag: String,
    pub kind: ImageKind,
    pub width: u32,
    pub height: u32,
    pub size: u32,
}

impl ImageMeta {
    pub fn path(&self, image: SiteImage) -> String {
        format!(
            "/api/public/{}/{}.{}",
            image.name(),
            self.tag,
            self.kind.extension()
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreSettings {
    pub currency: Currency,
    pub brand_name: String,
    pub public_url: Option<String>,
    pub support_url: Option<String>,
    #[serde(default)]
    pub support_mode: SupportMode,
    #[serde(default)]
    pub support_auto_close: AutoClose,
    pub remna_utc_offset_minutes: i32,
    #[serde(default)]
    pub username_template: UsernameTemplate,
    pub autorenew: AutoRenewSettings,
    pub trial: TrialSettings,
    pub topup: TopUpSettings,
    #[serde(default)]
    pub topup_amounts: TopUpAmounts,
    pub payment_order: PaymentOrder,
    pub invoice_ttl_minutes: u32,
    #[serde(default)]
    pub appearance: Appearance,
    #[serde(default)]
    pub connect: ConnectSettings,
    #[serde(default)]
    pub connect_apps: Option<crate::connect::ConnectApps>,
    #[serde(default)]
    pub site: SiteSettings,
    #[serde(default)]
    pub counters: crate::counters::Counters,
    #[serde(default)]
    pub logo: Option<ImageMeta>,
    #[serde(default)]
    pub favicon: Option<ImageMeta>,
    #[serde(default)]
    pub landing: LandingConfig,
    #[serde(default)]
    pub miniapp: MiniAppConfig,
    #[serde(default)]
    pub faq: crate::faq::Faq,
    #[serde(default)]
    pub highlights: crate::highlights::Highlights,
    #[serde(default)]
    pub cabinet_css: CabinetCss,
    #[serde(default)]
    pub multi_subscriptions: bool,
    #[serde(default, skip_serializing_if = "RenewalScope::is_any")]
    pub renewal_scope: RenewalScope,
    #[serde(default)]
    pub client_access: ClientAccess,
    #[serde(default)]
    pub languages: Languages,
    #[serde(default)]
    pub bot_updates: BotDelivery,
    #[serde(default)]
    pub bot_flood: FloodSettings,
    #[serde(default)]
    pub bot_channel: crate::channel::ChannelSettings,
    #[serde(default)]
    pub maintenance: crate::maintenance::Maintenance,
    #[serde(default)]
    pub shared_remna: SharedRemna,
    #[serde(default)]
    pub email_reminder: EmailReminder,
    #[serde(default)]
    pub bot_admin: bool,
    #[serde(default)]
    pub telegram_bonus: TelegramBonus,
    #[serde(default)]
    pub mail_layout: crate::mail_layout::MailLayout,
    #[serde(default)]
    pub mail_signs: crate::mail_layout::MailSigns,
    #[serde(default)]
    pub own_site: crate::own_site::OwnSite,
    #[serde(default)]
    pub own_site_fields: crate::own_site::OwnSiteFields,
    #[serde(default)]
    pub themes: crate::theme::Themes,
    #[serde(skip)]
    pub admin_link: Option<AdminLink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminLink {
    pub name: String,
    pub hash: String,
    pub since: DateTime<Utc>,
    #[serde(default)]
    pub by: Option<String>,
}

pub const LINK_DOMAIN_MAX: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedRemna {
    #[serde(default)]
    pub external_squad: Option<SquadId>,
    #[serde(default)]
    pub link_domain: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub former: Vec<SquadId>,
}

pub const FORMER_SQUADS_MAX: usize = 10;

impl SharedRemna {
    pub const fn shared(&self) -> bool {
        self.external_squad.is_some()
    }

    pub fn same_choice(&self, other: &SharedRemna) -> bool {
        self.external_squad == other.external_squad && self.link_domain == other.link_domain
    }

    pub fn switched(&self, squad: Option<SquadId>, link_domain: Option<String>) -> SharedRemna {
        let mut former = self.former.clone();
        if let Some(old) = self.external_squad
            && squad != Some(old)
            && !former.contains(&old)
        {
            former.push(old);
        }
        former.retain(|s| Some(*s) != squad);
        if former.len() > FORMER_SQUADS_MAX {
            let extra = former.len() - FORMER_SQUADS_MAX;
            former.drain(..extra);
        }
        SharedRemna {
            external_squad: squad,
            link_domain,
            former,
        }
    }

    pub fn squad_for(&self, tariff_squad: Option<SquadId>) -> Option<SquadId> {
        tariff_squad.or(self.external_squad)
    }

    pub fn client_link(&self, remna_url: &str, short_uuid: &str) -> String {
        let Some(domain) = self.link_domain.as_deref().filter(|d| !d.is_empty()) else {
            return remna_url.to_string();
        };
        if remna_url.trim().is_empty() {
            return remna_url.to_string();
        }
        let short = Some(short_uuid.trim())
            .filter(|s| !s.is_empty())
            .or_else(|| short_from_url(remna_url));
        match short {
            Some(short) => format!("https://{domain}/{short}"),
            None => remna_url.to_string(),
        }
    }
}

pub fn short_from_url(url: &str) -> Option<&str> {
    let path = url.split(['?', '#']).next()?;
    let (_, rest) = path.split_once("://")?;
    let (_, path) = rest.split_once('/')?;
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
}

fn host_ok(name: &str) -> bool {
    let labels: Vec<&str> = name.split('.').collect();
    name.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
        && labels
            .last()
            .is_some_and(|tld| tld.chars().any(|c| c.is_ascii_alphabetic()))
}

fn segment_ok(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~'))
}

pub fn link_domain(raw: &str) -> Result<Option<String>, String> {
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let lower = value.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &value["https://".len()..]
    } else if lower.starts_with("http://") {
        return Err("Remnawave отдаёт подписку только по https: укажите домен без http://".into());
    } else if value.contains("://") {
        return Err("Укажите домен, например sub2.example.com".into());
    } else {
        value
    };
    let rest = rest.trim_end_matches('/');
    if rest.chars().count() > LINK_DOMAIN_MAX {
        return Err(format!("Адрес длиннее {LINK_DOMAIN_MAX} символов"));
    }
    let (host, path) = match rest.split_once('/') {
        Some((host, path)) => (host, Some(path)),
        None => (rest, None),
    };
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    };
    let name = name.to_ascii_lowercase();
    if !host_ok(&name) {
        return Err(
            "Укажите домен, например sub2.example.com: латинские буквы, цифры, точки и дефисы"
                .into(),
        );
    }
    let port = match port {
        None => None,
        Some(port) => match port.parse::<u16>() {
            Ok(number) if number > 0 && port.chars().all(|c| c.is_ascii_digit()) => Some(number),
            _ => return Err("Порт после двоеточия — число от 1 до 65535".into()),
        },
    };
    if let Some(path) = path
        && !path.split('/').all(segment_ok)
    {
        return Err(
            "В пути после домена допустимы только латинские буквы, цифры и знаки - . _ ~".into(),
        );
    }
    let mut out = name;
    if let Some(port) = port {
        out.push_str(&format!(":{port}"));
    }
    if let Some(path) = path {
        out.push('/');
        out.push_str(path);
    }
    Ok(Some(out))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FloodSettings {
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default = "FloodSettings::start_interval")]
    pub start_interval_secs: u32,
    #[serde(default = "FloodSettings::messages")]
    pub messages_per_minute: u32,
    #[serde(default = "FloodSettings::block_after")]
    pub block_after: u32,
    #[serde(default = "FloodSettings::block_minutes")]
    pub block_minutes: u32,
    #[serde(default = "FloodSettings::registrations")]
    pub registrations_per_minute: u32,
}

impl FloodSettings {
    pub const START_INTERVAL: (u32, u32) = (1, 60);
    pub const MESSAGES: (u32, u32) = (5, 600);
    pub const BLOCK_AFTER: (u32, u32) = (0, 1_000);
    pub const BLOCK_MINUTES: (u32, u32) = (1, 1_440);
    pub const REGISTRATIONS: (u32, u32) = (0, 100_000);

    const fn start_interval() -> u32 {
        3
    }

    const fn messages() -> u32 {
        30
    }

    const fn block_after() -> u32 {
        20
    }

    const fn block_minutes() -> u32 {
        10
    }

    const fn registrations() -> u32 {
        300
    }

    pub fn invalid_field(&self) -> Option<&'static str> {
        let within = |value: u32, (min, max): (u32, u32)| (min..=max).contains(&value);
        if !within(self.start_interval_secs, Self::START_INTERVAL) {
            return Some("start_interval_secs");
        }
        if !within(self.messages_per_minute, Self::MESSAGES) {
            return Some("messages_per_minute");
        }
        if !within(self.block_after, Self::BLOCK_AFTER) {
            return Some("block_after");
        }
        if !within(self.block_minutes, Self::BLOCK_MINUTES) {
            return Some("block_minutes");
        }
        if !within(self.registrations_per_minute, Self::REGISTRATIONS) {
            return Some("registrations_per_minute");
        }
        None
    }
}

impl Default for FloodSettings {
    fn default() -> Self {
        FloodSettings {
            enabled: true,
            start_interval_secs: Self::start_interval(),
            messages_per_minute: Self::messages(),
            block_after: Self::block_after(),
            block_minutes: Self::block_minutes(),
            registrations_per_minute: Self::registrations(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdatesMode {
    #[default]
    Polling,
    Webhook,
}

impl UpdatesMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            UpdatesMode::Polling => "polling",
            UpdatesMode::Webhook => "webhook",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FallbackReason {
    Rejected,
    Undelivered,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookFallback {
    pub at: DateTime<Utc>,
    pub reason: FallbackReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotDelivery {
    #[serde(default)]
    pub mode: UpdatesMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<WebhookFallback>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportMode {
    #[default]
    Tickets,
    Link,
    Both,
}

pub const AUTO_CLOSE_MAX_DAYS: u32 = 365;
pub const AUTO_CLOSE_TEXT_MAX: usize = 1_000;
pub const AUTO_CLOSE_TEXT: &str =
    "Обращение закрыто: от вас не было ответа {days}. Если вопрос остался, напишите нам снова.";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoClose {
    #[serde(default)]
    pub days: u32,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub since: Option<DateTime<Utc>>,
}

impl AutoClose {
    pub const fn on(&self) -> bool {
        self.days > 0
    }

    pub fn message(&self) -> String {
        self.text
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .unwrap_or(AUTO_CLOSE_TEXT)
            .replace("{days}", &crate::format::days(self.days))
    }
}

impl SupportMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            SupportMode::Tickets => "tickets",
            SupportMode::Link => "link",
            SupportMode::Both => "both",
        }
    }

    pub const fn needs_link(self) -> bool {
        matches!(self, SupportMode::Link | SupportMode::Both)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenewalScope {
    #[default]
    Any,
    Category,
    Own,
}

impl RenewalScope {
    pub const fn is_any(&self) -> bool {
        matches!(self, RenewalScope::Any)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            RenewalScope::Any => "any",
            RenewalScope::Category => "category",
            RenewalScope::Own => "own",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MultiSubscriptions {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renewal: Option<RenewalScope>,
}

impl MultiSubscriptions {
    pub fn new(enabled: bool, renewal: RenewalScope) -> Self {
        MultiSubscriptions {
            enabled,
            renewal: (!renewal.is_any()).then_some(renewal),
        }
    }
}

pub const EMAIL_BONUS_LIMIT: i64 = 100_000;
pub const EMAIL_REMINDER_PAUSE_DAYS: i64 = 30;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailReminder {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub bonus: Option<Money>,
}

impl EmailReminder {
    pub fn bonus_in(&self, currency: Currency) -> Option<Money> {
        self.bonus
            .filter(|bonus| self.enabled && bonus.currency == currency && bonus.minor > 0)
    }
}

pub const TELEGRAM_BONUS_LIMIT: i64 = 100_000;
pub const TELEGRAM_REMINDER_PAUSE_DAYS: i64 = 30;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramBonus {
    #[serde(default)]
    pub bonus: Option<Money>,
}

impl TelegramBonus {
    pub fn bonus_in(&self, currency: Currency) -> Option<Money> {
        self.bonus
            .filter(|bonus| bonus.currency == currency && bonus.minor > 0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientAccess {
    #[serde(default = "enabled")]
    pub miniapp: bool,
    #[serde(default)]
    pub miniapp_fullscreen: bool,
    #[serde(default = "enabled")]
    pub menu_button: bool,
    #[serde(default = "enabled")]
    pub site_login: bool,
    #[serde(default = "enabled")]
    pub self_devices: bool,
    #[serde(default = "enabled")]
    pub self_reissue: bool,
    #[serde(default = "enabled")]
    pub locations: bool,
    #[serde(default)]
    pub access_codes: bool,
    #[serde(default)]
    pub site_link: bool,
    #[serde(default)]
    pub buy_ask: bool,
    #[serde(default)]
    pub guest_buy: bool,
    #[serde(default)]
    pub self_delete: bool,
}

const fn enabled() -> bool {
    true
}

impl Default for ClientAccess {
    fn default() -> Self {
        ClientAccess {
            miniapp: true,
            miniapp_fullscreen: false,
            menu_button: true,
            site_login: true,
            self_devices: true,
            self_reissue: true,
            locations: true,
            access_codes: false,
            site_link: false,
            buy_ask: false,
            guest_buy: false,
            self_delete: false,
        }
    }
}

impl Default for CoreSettings {
    fn default() -> Self {
        CoreSettings {
            currency: Currency::Usd,
            brand_name: "STEALTHNET".into(),
            public_url: None,
            support_url: None,
            support_mode: SupportMode::Tickets,
            support_auto_close: AutoClose::default(),
            remna_utc_offset_minutes: 0,
            username_template: UsernameTemplate::default(),
            autorenew: AutoRenewSettings::default(),
            trial: TrialSettings::default(),
            topup: TopUpSettings::default_for(Currency::Usd),
            topup_amounts: TopUpAmounts::default(),
            payment_order: PaymentOrder::default(),
            invoice_ttl_minutes: 60,
            appearance: Appearance::default(),
            connect: ConnectSettings::default(),
            connect_apps: None,
            site: SiteSettings::default(),
            counters: crate::counters::Counters::default(),
            logo: None,
            favicon: None,
            landing: LandingConfig::standard(),
            miniapp: MiniAppConfig::standard(),
            faq: crate::faq::Faq::default(),
            highlights: crate::highlights::Highlights::default(),
            cabinet_css: CabinetCss::default(),
            multi_subscriptions: false,
            renewal_scope: RenewalScope::Any,
            client_access: ClientAccess::default(),
            languages: Languages::default(),
            bot_updates: BotDelivery::default(),
            bot_flood: FloodSettings::default(),
            bot_channel: crate::channel::ChannelSettings::default(),
            maintenance: crate::maintenance::Maintenance::default(),
            shared_remna: SharedRemna::default(),
            email_reminder: EmailReminder::default(),
            bot_admin: false,
            telegram_bonus: TelegramBonus::default(),
            mail_layout: crate::mail_layout::MailLayout::default(),
            mail_signs: crate::mail_layout::MailSigns::default(),
            own_site: crate::own_site::OwnSite::default(),
            own_site_fields: crate::own_site::OwnSiteFields::default(),
            themes: crate::theme::Themes::default(),
            admin_link: None,
        }
    }
}

impl CoreSettings {
    pub fn image(&self, image: SiteImage) -> Option<&ImageMeta> {
        match image {
            SiteImage::Logo => self.logo.as_ref(),
            SiteImage::Favicon => self.favicon.as_ref(),
        }
    }

    pub fn logo_url(&self) -> Option<String> {
        self.logo.as_ref().map(|logo| logo.path(SiteImage::Logo))
    }

    pub fn support_link(&self) -> Option<&str> {
        if !self.support_mode.needs_link() {
            return None;
        }
        self.support_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
    }

    pub fn support_tickets(&self) -> bool {
        self.support_mode != SupportMode::Link || self.support_link().is_none()
    }

    pub fn miniapp_url(&self) -> Option<String> {
        if !self.client_access.miniapp {
            return None;
        }
        let base = self.public_url.as_deref()?.trim().trim_end_matches('/');
        base.starts_with("https://").then(|| format!("{base}/app"))
    }

    pub const fn asks_to_renew(&self) -> bool {
        self.client_access.buy_ask && self.multi_subscriptions
    }

    pub fn support_app_url(&self) -> Option<String> {
        self.miniapp_url()
            .filter(|_| self.support_tickets())
            .map(|app| format!("{app}/support"))
    }
}

impl CoreSettings {
    pub const fn renewal_rule(&self) -> RenewalScope {
        if self.multi_subscriptions {
            self.renewal_scope
        } else {
            RenewalScope::Any
        }
    }

    pub fn remna_offset(&self) -> FixedOffset {
        let seconds = self.remna_utc_offset_minutes.clamp(-1439, 1439) * 60;
        FixedOffset::east_opt(seconds).unwrap_or_else(|| Utc.fix())
    }

    pub const fn topup_limits(&self) -> TopUpLimits {
        TopUpLimits {
            min: Money::new(self.topup.min_minor, self.currency),
            max: Money::new(self.topup.max_minor, self.currency),
        }
    }

    pub fn topup_presets(&self) -> Vec<Money> {
        topup_presets(self.topup_limits(), self.topup_amounts.get(self.currency))
    }
}

pub mod keys {
    pub const PROXY: &str = "egress.proxy";
    pub const CURRENCY: &str = "core.currency";
    pub const BRAND_NAME: &str = "core.brand_name";
    pub const PUBLIC_URL: &str = "core.public_url";
    pub const SUPPORT_URL: &str = "core.support_url";
    pub const SUPPORT_MODE: &str = "core.support_mode";
    pub const SUPPORT_AUTO_CLOSE: &str = "core.support_auto_close";
    pub const REMNA_URL: &str = "remnawave.url";
    pub const REMNA_BROWSER_URL: &str = "remnawave.browser_url";
    pub const REMNA_GUARD: &str = "remnawave.guard";
    pub const REMNA_UTC_OFFSET: &str = "remnawave.utc_offset_minutes";
    pub const REMNA_USERNAME_TEMPLATE: &str = "remnawave.username_template";
    pub const REMNA_SHARED: &str = "remnawave.shared";
    pub const AUTORENEW: &str = "billing.autorenew";
    pub const TRIAL: &str = "billing.trial";
    pub const TOPUP: &str = "billing.topup";
    pub const TOPUP_AMOUNTS: &str = "billing.topup_amounts";
    pub const PAYMENT_ORDER: &str = "billing.payment_order";
    pub const INVOICE_TTL: &str = "billing.invoice_ttl_minutes";
    pub const MULTI_SUBSCRIPTIONS: &str = "billing.multi_subscriptions";
    pub const CLIENT_ACCESS: &str = "core.client_access";
    pub const APPEARANCE: &str = "core.appearance";
    pub const CONNECT: &str = "core.connect";
    pub const CONNECT_APPS: &str = "core.connect_apps";
    pub const BOT_USERNAME: &str = "bot.username";
    pub const SITE: &str = "core.site";
    pub const COUNTERS: &str = "core.counters";
    pub const LOGO: &str = "core.logo";
    pub const FAVICON: &str = "core.favicon";
    pub const LANDING: &str = "core.landing";
    pub const OWN_SITE: &str = "core.own_site";
    pub const OWN_SITE_FIELDS: &str = "core.own_site_fields";
    pub const THEMES: &str = "core.themes";
    pub const MINIAPP: &str = "core.miniapp";
    pub const FAQ: &str = "core.faq";
    pub const HIGHLIGHTS: &str = "core.highlights";
    pub const CABINET_CSS: &str = "core.cabinet_css";
    pub const LANGUAGES: &str = "core.languages";
    pub const BOT_CONTENT: &str = "bot.content";
    pub const BOT_UPDATES: &str = "bot.updates";
    pub const BOT_FLOOD: &str = "bot.flood";
    pub const BOT_CHANNEL: &str = "bot.channel";
    pub const BOT_ADMIN: &str = "bot.admin_menu";
    pub const MAINTENANCE: &str = "core.maintenance";
    pub const EMAIL_REMINDER: &str = "core.email_reminder";
    pub const TELEGRAM_BONUS: &str = "core.telegram_bonus";
    pub const ADMIN_LINK: &str = "core.admin_link";
    pub const MAIL_LAYOUT: &str = "mail.layout";
    pub const MAIL_SIGN_RU: &str = "mail.sign.ru";
    pub const MAIL_SIGN_EN: &str = "mail.sign.en";

    pub fn provider(id: &str) -> String {
        format!("payments.{id}")
    }

    pub const PROVIDER_CHECKS: &str = "payments.check.";

    pub fn provider_check(id: &str) -> String {
        format!("{PROVIDER_CHECKS}{id}")
    }

    pub fn module(id: &str) -> String {
        format!("modules.{id}")
    }
}

pub mod secret_keys {
    pub const REMNA_TOKEN: &str = "remnawave.token";
    pub const REMNA_COOKIE: &str = "remnawave.cookie";
    pub const REMNA_API_KEY: &str = "remnawave.x_api_key";
    pub const REMNA_WEBHOOK_SECRET: &str = "remnawave.webhook_secret";
    pub const BOT_TOKEN: &str = "bot.token";
    pub const BOT_WEBHOOK: &str = "bot.webhook_secret";
    pub const PROXY_PASSWORD: &str = "egress.proxy_password";

    pub fn provider(id: &str, field: &str) -> String {
        format!("payments.{id}.{field}")
    }

    pub fn module(id: &str, field: &str) -> String {
        format!("modules.{id}.{field}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn автозакрытие_выключено_по_умолчанию_и_подставляет_срок() {
        let off = CoreSettings::default().support_auto_close;
        assert!(!off.on());
        let saved: CoreSettings = serde_json::from_value({
            let mut value = serde_json::to_value(CoreSettings::default()).unwrap();
            value.as_object_mut().unwrap().remove("support_auto_close");
            value
        })
        .unwrap();
        assert_eq!(saved.support_auto_close, AutoClose::default());
        let three = AutoClose {
            days: 3,
            ..AutoClose::default()
        };
        assert!(three.on());
        assert_eq!(
            three.message(),
            "Обращение закрыто: от вас не было ответа 3\u{a0}дня. Если вопрос остался, напишите нам снова."
        );
        let own = AutoClose {
            days: 7,
            text: Some("  Закрыли после {days} тишины  ".into()),
            since: None,
        };
        assert_eq!(own.message(), "Закрыли после 7\u{a0}дней тишины");
        let blank = AutoClose {
            days: 1,
            text: Some("   ".into()),
            since: None,
        };
        assert!(blank.message().contains("1\u{a0}день"));
    }

    #[test]
    fn ссылка_поддержки_видна_только_в_режимах_со_ссылкой() {
        let with = |mode, url: Option<&str>| CoreSettings {
            support_mode: mode,
            support_url: url.map(str::to_string),
            ..CoreSettings::default()
        };
        let chat = Some("https://t.me/help_chat");
        let tickets = with(SupportMode::Tickets, chat);
        assert_eq!(
            (tickets.support_link(), tickets.support_tickets()),
            (None, true)
        );
        let link = with(SupportMode::Link, chat);
        assert_eq!((link.support_link(), link.support_tickets()), (chat, false));
        let both = with(SupportMode::Both, chat);
        assert_eq!((both.support_link(), both.support_tickets()), (chat, true));
        let empty = with(SupportMode::Link, None);
        assert_eq!(
            (empty.support_link(), empty.support_tickets()),
            (None, true)
        );
    }

    #[test]
    fn обращения_в_мини_приложении_открываются_когда_их_принимают_и_приложение_доступно() {
        let with = |mode, url: Option<&str>, public: Option<&str>| CoreSettings {
            support_mode: mode,
            support_url: url.map(str::to_string),
            public_url: public.map(str::to_string),
            ..CoreSettings::default()
        };
        let chat = Some("https://t.me/help_chat");
        let site = Some("https://vpn.example.com/");
        let app = Some("https://vpn.example.com/app/support".to_string());
        assert_eq!(
            with(SupportMode::Tickets, None, site).support_app_url(),
            app
        );
        assert_eq!(with(SupportMode::Both, chat, site).support_app_url(), app);
        assert_eq!(with(SupportMode::Link, None, site).support_app_url(), app);
        assert_eq!(with(SupportMode::Link, chat, site).support_app_url(), None);
        assert_eq!(
            with(SupportMode::Tickets, None, Some("http://vpn.example.com")).support_app_url(),
            None
        );
        assert_eq!(
            with(SupportMode::Tickets, None, None).support_app_url(),
            None
        );
        let mut closed = with(SupportMode::Tickets, None, site);
        closed.client_access.miniapp = false;
        assert_eq!(closed.support_app_url(), None);
    }

    #[test]
    fn обязательные_поля_ищутся_по_схеме() {
        let schema = [
            SettingField::secret("api_token", "Токен", ""),
            SettingField::flag("testnet", "Тестовая сеть", ""),
            SettingField::text("shop", "Магазин", "").with_default("main"),
        ];
        let mut config = serde_json::Map::new();
        assert_eq!(missing_required(&schema, &config), ["api_token"]);
        config.insert("api_token".into(), serde_json::json!("  "));
        assert_eq!(missing_required(&schema, &config), ["api_token"]);
        config.insert("api_token".into(), serde_json::json!("abc"));
        assert!(missing_required(&schema, &config).is_empty());
    }

    fn squad(n: u128) -> SquadId {
        SquadId(uuid::Uuid::from_u128(n))
    }

    fn variant(id: u32, name: &str, enabled: bool, days: u32, squads: &[u128]) -> TrialVariant {
        TrialVariant {
            id,
            name: name.into(),
            enabled,
            days,
            squads: squads.iter().map(|n| squad(*n)).collect(),
            traffic: TrafficPolicy::UNLIMITED,
            devices: 1,
        }
    }

    #[test]
    fn прежняя_настройка_пробного_периода_становится_первым_вариантом() {
        let old: TrialSettings = serde_json::from_value(serde_json::json!({
            "enabled": true,
            "days": 5,
            "squads": [squad(9)],
            "traffic": { "limit_bytes": 1_073_741_824u64, "reset": "no_reset" },
            "devices": 2,
        }))
        .unwrap();
        assert!(old.enabled);
        assert_eq!(old.variants.len(), 1);
        let first = &old.variants[0];
        assert_eq!(
            (first.id, first.name.as_str(), first.enabled),
            (1, "", true)
        );
        assert_eq!((first.days, first.devices), (5, 2));
        assert_eq!(first.squads, vec![squad(9)]);
        assert_eq!(first.traffic.limit_bytes, Some(1_073_741_824));
        let off: TrialSettings = serde_json::from_value(serde_json::json!({
            "enabled": false,
            "days": 2,
            "squads": [squad(3)],
        }))
        .unwrap();
        assert!(!off.enabled);
        assert_eq!(off.variants[0].days, 2);
        assert_eq!(off.variants[0].devices, 1);
        assert!(off.offered().is_empty());
        let fresh: TrialSettings = serde_json::from_value(serde_json::json!({
            "enabled": true,
            "variants": [{ "name": "Европа", "squads": [squad(1)] }, { "name": "Россия" }],
        }))
        .unwrap();
        let ids: Vec<u32> = fresh.variants.iter().map(|v| v.id).collect();
        assert_eq!(ids, [0, 0]);
        assert_eq!((fresh.variants[0].days, fresh.variants[0].devices), (3, 1));
        assert!(fresh.variants[1].enabled);
        let empty: TrialSettings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(empty, TrialSettings::default());
        assert_eq!(empty.variants.len(), 1);
        assert!(!empty.is_offered());
    }

    #[test]
    fn варианты_пробного_периода_сохраняются_с_полями_первого_для_старых_версий() {
        let trial = TrialSettings {
            enabled: true,
            variants: vec![
                variant(4, "Черновик", false, 7, &[]),
                variant(2, "Европа", true, 1, &[2]),
                variant(7, "Россия", true, 3, &[1, 5]),
            ],
            ..TrialSettings::default()
        };
        let stored = serde_json::to_value(&trial).unwrap();
        assert!(stored.get("after").is_none());
        assert_eq!(stored["enabled"], true);
        assert_eq!(stored["variants"].as_array().unwrap().len(), 3);
        assert_eq!(stored["days"], 1);
        assert_eq!(stored["squads"], serde_json::json!([squad(2)]));
        assert_eq!(stored["devices"], 1);
        let back: TrialSettings = serde_json::from_value(stored).unwrap();
        assert_eq!(back, trial);
        let ids: Vec<u32> = trial.offered().iter().map(|v| v.id).collect();
        assert_eq!(ids, [2, 7]);
        assert!(trial.is_offered());
        assert_eq!(trial.shortest_days(), Some(1));
        assert_eq!(trial.offered_variant(7).map(|v| v.days), Some(3));
        assert!(trial.offered_variant(4).is_none());
        assert!(trial.offered_variant(99).is_none());
        let off = TrialSettings {
            enabled: false,
            ..trial.clone()
        };
        assert!(off.offered().is_empty());
        assert!(!off.is_offered());
        assert_eq!(off.shortest_days(), None);
        assert!(off.offered_variant(2).is_none());
    }

    #[test]
    fn после_пробного_периода_открывается_главная_пока_не_выбрали_подключение() {
        for old in [
            serde_json::json!({}),
            serde_json::json!({ "enabled": true, "days": 3, "devices": 1 }),
            serde_json::json!({ "enabled": true, "variants": [{ "id": 1, "name": "" }] }),
        ] {
            let trial: TrialSettings = serde_json::from_value(old).unwrap();
            assert_eq!(trial.after, TrialAfter::Home);
        }
        let connect: TrialSettings =
            serde_json::from_value(serde_json::json!({ "after": "connect", "days": 5 })).unwrap();
        assert_eq!(connect.after, TrialAfter::Connect);
        assert_eq!(connect.shortest_days(), None);
        let stored = serde_json::to_value(&connect).unwrap();
        assert_eq!(stored["after"], "connect");
        let back: TrialSettings = serde_json::from_value(stored).unwrap();
        assert_eq!(back, connect);
    }

    #[test]
    fn ссылка_на_сайт_в_кабинете_выключена_пока_её_не_включили() {
        assert!(!ClientAccess::default().site_link);
        let old: ClientAccess =
            serde_json::from_value(serde_json::json!({ "locations": false })).unwrap();
        assert!(!old.site_link);
    }

    #[test]
    fn вопрос_продлить_или_новая_выключен_пока_его_не_включили() {
        assert!(!ClientAccess::default().buy_ask);
        let old: ClientAccess =
            serde_json::from_value(serde_json::json!({ "site_link": true })).unwrap();
        assert!(old.site_link && !old.buy_ask);
        let on: ClientAccess =
            serde_json::from_value(serde_json::json!({ "buy_ask": true })).unwrap();
        assert_eq!(
            on,
            ClientAccess {
                buy_ask: true,
                ..ClientAccess::default()
            }
        );
        assert_eq!(serde_json::to_value(on).unwrap()["buy_ask"], true);
        for (client_access, multi_subscriptions, asks) in [
            (on, true, true),
            (on, false, false),
            (ClientAccess::default(), true, false),
            (ClientAccess::default(), false, false),
        ] {
            let settings = CoreSettings {
                client_access,
                multi_subscriptions,
                ..CoreSettings::default()
            };
            assert_eq!(settings.asks_to_renew(), asks);
        }
    }

    #[test]
    fn полный_экран_мини_приложения_выключен_пока_его_не_включили() {
        let fresh = ClientAccess::default();
        assert!(fresh.miniapp);
        assert!(!fresh.miniapp_fullscreen);
        let old: ClientAccess = serde_json::from_value(serde_json::json!({
            "miniapp": true,
            "site_login": false,
            "self_devices": true,
            "self_reissue": false,
        }))
        .unwrap();
        assert_eq!(
            old,
            ClientAccess {
                miniapp: true,
                miniapp_fullscreen: false,
                menu_button: true,
                site_login: false,
                self_devices: true,
                self_reissue: false,
                locations: true,
                access_codes: false,
                site_link: false,
                buy_ask: false,
                guest_buy: false,
                self_delete: false,
            }
        );
        let empty: ClientAccess = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(empty, fresh);
        let without: ClientAccess =
            serde_json::from_value(serde_json::json!({ "menu_button": false })).unwrap();
        assert!(!without.menu_button && without.miniapp);
        let on: ClientAccess =
            serde_json::from_value(serde_json::json!({ "miniapp_fullscreen": true })).unwrap();
        assert!(on.miniapp_fullscreen && on.miniapp && on.site_login);
        assert_eq!(
            serde_json::to_value(on).unwrap()["miniapp_fullscreen"],
            true
        );
    }

    #[test]
    fn шифрование_ссылки_happ_выключено_пока_его_не_включат() {
        assert!(!ConnectSettings::default().happ_crypt4);
        let old: ConnectSettings = serde_json::from_value(serde_json::json!({
            "mode": "remnawave",
            "page_config": "00000000-0000-0000-0000-000000000001",
        }))
        .unwrap();
        assert_eq!(old.mode, ConnectMode::Remnawave);
        assert!(!old.happ_crypt4);
        let update: ConnectUpdate =
            serde_json::from_value(serde_json::json!({ "mode": "ours" })).unwrap();
        assert_eq!(update.happ_crypt4, None);
        let on: ConnectUpdate =
            serde_json::from_value(serde_json::json!({ "happ_crypt4": true })).unwrap();
        assert_eq!(on.happ_crypt4, Some(true));
    }

    #[test]
    fn вход_по_коду_доступа_выключен_пока_его_не_включат() {
        assert!(!ClientAccess::default().access_codes);
        let old: ClientAccess = serde_json::from_value(serde_json::json!({
            "miniapp": true,
            "site_login": true,
        }))
        .unwrap();
        assert!(!old.access_codes && old.site_login);
        let on: ClientAccess =
            serde_json::from_value(serde_json::json!({ "access_codes": true })).unwrap();
        assert!(on.access_codes);
        assert_eq!(serde_json::to_value(on).unwrap()["access_codes"], true);
    }

    #[test]
    fn локации_показываются_пока_их_не_скрыли() {
        assert!(ClientAccess::default().locations);
        let old: ClientAccess = serde_json::from_value(serde_json::json!({
            "miniapp": true,
            "site_login": true,
            "self_devices": false,
            "self_reissue": true,
        }))
        .unwrap();
        assert!(old.locations && !old.self_devices);
        let hidden: ClientAccess =
            serde_json::from_value(serde_json::json!({ "locations": false })).unwrap();
        assert_eq!(
            hidden,
            ClientAccess {
                locations: false,
                ..ClientAccess::default()
            }
        );
        assert_eq!(serde_json::to_value(hidden).unwrap()["locations"], false);
    }

    #[test]
    fn автопродление_по_умолчанию_как_в_настройках() {
        let s = AutoRenewSettings::default();
        assert_eq!(
            (
                s.charge_days_before,
                s.retry_days,
                s.enable_for_new,
                s.use_saved_card
            ),
            (1, 3, true, true)
        );
        let order = PaymentOrder::default();
        assert_eq!(order.for_currency(Currency::Usd)[0], "cryptopay");
        assert_eq!(order.for_currency(Currency::Rub)[0], "platega");
    }

    #[test]
    fn crypto_pay_есть_в_порядке_способов_для_рублей() {
        let order = PaymentOrder::default();
        assert!(order.rub.iter().any(|id| id == providers::CRYPTOPAY));
        assert_eq!(
            order
                .rub
                .iter()
                .filter(|id| *id == providers::CRYPTOPAY)
                .count(),
            1
        );
        assert_eq!(order.usd[0], providers::CRYPTOPAY);
    }

    #[test]
    fn домен_ссылки_приводится_к_виду_remnawave() {
        let ok = |raw: &str| link_domain(raw).unwrap();
        assert_eq!(ok(""), None);
        assert_eq!(ok("   "), None);
        assert_eq!(ok("Sub2.Example.com"), Some("sub2.example.com".into()));
        assert_eq!(
            ok("https://sub2.example.com/"),
            Some("sub2.example.com".into())
        );
        assert_eq!(
            ok("HTTPS://sub2.example.com/sub/"),
            Some("sub2.example.com/sub".into())
        );
        assert_eq!(
            ok("sub2.example.com:8443/a-b/c_d"),
            Some("sub2.example.com:8443/a-b/c_d".into())
        );
        for bad in [
            "http://sub2.example.com",
            "ftp://sub2.example.com",
            "localhost",
            "203.0.113.7",
            "sub2.example.com:0",
            "sub2.example.com:99999",
            "sub2.example.com:абв",
            "-sub.example.com",
            "sub..example.com",
            "sub2.example.com/a?b=1",
            "sub2.example.com/a#b",
            "sub2.example.com//a",
            "sub2.example.com/../a",
            "user@sub2.example.com",
            "пример.рф",
        ] {
            assert!(link_domain(bad).is_err(), "{bad}");
        }
        assert!(link_domain(&format!("{}.com", "a".repeat(LINK_DOMAIN_MAX))).is_err());
    }

    #[test]
    fn своя_ссылка_строится_из_короткого_номера() {
        let off = SharedRemna::default();
        let url = "https://sub.example.com/sub/AbC123";
        assert_eq!(off.client_link(url, "AbC123"), url);
        let on = SharedRemna {
            link_domain: Some("sub2.example.com/p".into()),
            ..SharedRemna::default()
        };
        assert_eq!(
            on.client_link(url, "AbC123"),
            "https://sub2.example.com/p/AbC123"
        );
        assert_eq!(on.client_link(url, ""), "https://sub2.example.com/p/AbC123");
        assert_eq!(on.client_link("", "AbC123"), "");
        assert_eq!(
            on.client_link("https://sub.example.com", ""),
            "https://sub.example.com"
        );
    }

    #[test]
    fn сквад_тарифа_важнее_сквада_панели() {
        let panel = SquadId(uuid::Uuid::from_u128(1));
        let tariff = SquadId(uuid::Uuid::from_u128(2));
        let off = SharedRemna::default();
        assert_eq!(off.squad_for(None), None);
        assert_eq!(off.squad_for(Some(tariff)), Some(tariff));
        assert!(!off.shared());
        let on = SharedRemna {
            external_squad: Some(panel),
            ..SharedRemna::default()
        };
        assert!(on.shared());
        assert_eq!(on.squad_for(None), Some(panel));
        assert_eq!(on.squad_for(Some(tariff)), Some(tariff));
    }

    #[test]
    fn прежние_сквады_панели_запоминаются() {
        let first = SquadId(uuid::Uuid::from_u128(1));
        let second = SquadId(uuid::Uuid::from_u128(2));
        let start = SharedRemna::default().switched(Some(first), None);
        assert!(start.former.is_empty());
        let moved = start.switched(Some(second), Some("sub2.example.com".into()));
        assert_eq!(moved.former, vec![first]);
        assert!(!moved.same_choice(&start));
        let back = moved.switched(Some(first), None);
        assert_eq!(back.former, vec![second]);
        let off = back.switched(None, None);
        assert_eq!(off.former, vec![second, first]);
        assert!(off.switched(None, None).same_choice(&off));
        let mut many = SharedRemna::default();
        for n in 0..(FORMER_SQUADS_MAX as u128 + 5) {
            many = many.switched(Some(SquadId(uuid::Uuid::from_u128(100 + n))), None);
        }
        assert_eq!(many.former.len(), FORMER_SQUADS_MAX);
        assert!(!many.former.contains(&many.external_squad.unwrap()));
        let parsed: SharedRemna =
            serde_json::from_str(r#"{"external_squad":null,"link_domain":null}"#).unwrap();
        assert!(parsed.former.is_empty());
    }

    #[test]
    fn бонус_за_telegram_выключен_пока_сумма_не_задана_в_валюте_сервиса() {
        assert_eq!(
            CoreSettings::default()
                .telegram_bonus
                .bonus_in(Currency::Rub),
            None
        );
        let set = |minor, currency| TelegramBonus {
            bonus: Some(Money::new(minor, currency)),
        };
        assert_eq!(
            set(5_000, Currency::Rub).bonus_in(Currency::Rub),
            Some(Money::new(5_000, Currency::Rub))
        );
        assert_eq!(set(5_000, Currency::Rub).bonus_in(Currency::Usd), None);
        assert_eq!(set(0, Currency::Rub).bonus_in(Currency::Rub), None);
        let old: CoreSettings = serde_json::from_value(
            serde_json::to_value(CoreSettings::default())
                .map(|mut v| {
                    v.as_object_mut().unwrap().remove("telegram_bonus");
                    v
                })
                .unwrap(),
        )
        .unwrap();
        assert_eq!(old.telegram_bonus, TelegramBonus::default());
    }
}
