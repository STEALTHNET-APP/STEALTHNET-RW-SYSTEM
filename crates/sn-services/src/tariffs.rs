use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use serde::{Deserialize, Serialize};
use sn_domain::DomainError;
use sn_domain::format::{self, plural_ru};
use sn_domain::ids::{
    AdminId, CategoryId, PeriodId, RemnaUserId, SquadId, SubscriptionId, TariffId,
};
use sn_domain::money::{Currency, Stars};
use sn_domain::renewal::{RenewalRules, RenewalTraffic, TrafficAfterEnd};
use sn_domain::tariff::{
    Category, CurrencyPrices, DeviceDiscount, DevicePolicy, ExtraDevices, Tariff, TariffChannels,
    TariffPeriod, TrafficAddon, check_device_discounts, check_subscription_limit,
    clean_description, same_term_reason,
};
use sn_domain::tariff_texts::TariffTexts;
use sn_domain::traffic::{TrafficPolicy, with_extra};
use sn_remnawave::{BulkSquadsRequest, BulkUpdateRequest, BulkUserFields, RemnawaveApi};
use sn_store::{
    Db, LockSpace, NewCategory, NewPeriod, NewTariff, StoreError, TariffUsage, TariffUser,
};
use std::collections::{BTreeMap, HashMap, HashSet};

const MENU_PREFIX: &str = "bot.category_menu.";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OptionNote {
    pub text: String,
    pub text_en: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_en: Option<String>,
}

impl OptionNote {
    fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
            && self.text_en.trim().is_empty()
            && self.label.is_none()
            && self.label_en.is_none()
    }
}

pub const MAX_LABEL_CHARS: usize = 40;

fn check_label(field: &str, label: Option<&str>) -> ServiceResult<()> {
    let Some(label) = label else { return Ok(()) };
    if label.chars().any(char::is_control) {
        return Err(invalid(field, "одна строка без переносов"));
    }
    if label.trim().chars().count() > MAX_LABEL_CHARS {
        return Err(invalid(field, format!("до {MAX_LABEL_CHARS} символов")));
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CategoryMenu {
    pub enabled: bool,
    pub show_price: bool,
    pub text: String,
    pub text_en: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub notes: BTreeMap<TariffId, OptionNote>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub use_tariff_descriptions: bool,
}

impl CategoryMenu {
    fn validate(&self) -> ServiceResult<()> {
        let check = |label, value: &str| {
            if value.contains('\0') {
                return Err(invalid(label, "недопустимый символ"));
            }
            clean_description(value).map_err(|err| invalid_from(label, err))?;
            Ok(())
        };
        check("Описание категории", &self.text)?;
        check("Описание категории на английском", &self.text_en)?;
        for note in self.notes.values() {
            check("Пояснение к тарифу", &note.text)?;
            check("Пояснение к тарифу на английском", &note.text_en)?;
            check_label("Подпись кнопки", note.label.as_deref())?;
            check_label("Подпись кнопки на английском", note.label_en.as_deref())?;
        }
        Ok(())
    }

    fn over(&self, saved: Option<&CategoryMenu>) -> CategoryMenu {
        let mut menu = self.clone();
        for (tariff, old) in saved.iter().flat_map(|saved| &saved.notes) {
            if old.label.is_none() && old.label_en.is_none() {
                continue;
            }
            let note = menu.notes.entry(*tariff).or_default();
            if note.label.is_none() {
                note.label = old.label.clone();
            }
            if note.label_en.is_none() {
                note.label_en = old.label_en.clone();
            }
        }
        for note in menu.notes.values_mut() {
            for label in [&mut note.label, &mut note.label_en] {
                *label = label
                    .take()
                    .map(|text| text.trim().to_string())
                    .filter(|text| !text.is_empty());
            }
        }
        menu.notes.retain(|_, note| !note.is_empty());
        menu
    }
}

async fn read_menus(db: &mut impl Db) -> ServiceResult<BTreeMap<CategoryId, CategoryMenu>> {
    let mut menus = BTreeMap::new();
    for (key, value) in db.settings().with_prefix(MENU_PREFIX).await? {
        if let Some(id) = key.strip_prefix(MENU_PREFIX).and_then(|s| s.parse().ok())
            && let Ok(menu) = serde_json::from_value::<CategoryMenu>(value)
            && menu.validate().is_ok()
        {
            menus.insert(CategoryId(id), menu);
        }
    }
    Ok(menus)
}

async fn save_texts(
    db: &mut impl Db,
    id: TariffId,
    texts: Option<&TariffTexts>,
    admin: AdminId,
) -> ServiceResult<Vec<&'static str>> {
    let Some(texts) = texts else {
        return Ok(Vec::new());
    };
    let changed = texts.changed(&db.settings().tariff_texts_of(id).await?);
    if !changed.is_empty() {
        db.settings()
            .set_tariff_texts(id, texts, Some(admin))
            .await?;
    }
    Ok(changed)
}

async fn save_menu(
    db: &mut impl Db,
    id: CategoryId,
    menu: Option<&CategoryMenu>,
    admin: AdminId,
) -> ServiceResult<()> {
    let Some(menu) = menu else { return Ok(()) };
    let key = format!("{MENU_PREFIX}{id}");
    if menu == &CategoryMenu::default() {
        db.settings().delete(&key).await?;
    } else {
        db.settings().set_as(&key, menu, Some(admin)).await?;
    }
    Ok(())
}

struct CategoryMove {
    from: String,
    to: String,
    sort: i32,
}

async fn move_category(
    db: &mut impl Db,
    tariff: TariffId,
    from: CategoryId,
    to: CategoryId,
    admin: AdminId,
) -> ServiceResult<CategoryMove> {
    let found = db.tariffs().lock_categories(&[from, to]).await?;
    let name = |id| found.iter().find(|c| c.id == id).map(|c| c.name.clone());
    let target =
        name(to).ok_or_else(|| invalid("Категория", "такой уже нет, обновите страницу"))?;
    let mut menus = read_menus(db).await?;
    if let Some(mut source) = menus.remove(&from)
        && let Some(note) = source.notes.remove(&tariff)
    {
        save_menu(db, from, Some(&source), admin).await?;
        let mut menu = menus.remove(&to).unwrap_or_default();
        menu.notes.insert(tariff, note);
        save_menu(db, to, Some(&menu), admin).await?;
    }
    Ok(CategoryMove {
        from: name(from).unwrap_or_default(),
        to: target,
        sort: db.tariffs().next_tariff_sort(to).await?,
    })
}

pub const MAX_NAME_CHARS: usize = 100;
pub const MAX_PERIOD_DAYS: u32 = 3_650;
pub const MAX_DEVICES: u32 = 100;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PeriodInput {
    #[serde(default)]
    pub id: Option<PeriodId>,
    #[serde(default)]
    pub traffic_limit_bytes: Option<u64>,
    pub days: u32,
    #[serde(default)]
    pub prices: CurrencyPrices,
    #[serde(default)]
    pub stars: Option<Stars>,
    #[serde(default)]
    pub sort: i32,
    #[serde(default = "enabled")]
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TariffInput {
    pub category_id: CategoryId,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default = "enabled")]
    pub on_sale: bool,
    #[serde(default)]
    pub sort: i32,
    pub devices: DevicesInput,
    #[serde(default)]
    pub traffic: TrafficPolicy,
    #[serde(default)]
    pub traffic_addon: Option<TrafficAddon>,
    pub squads: Vec<SquadId>,
    #[serde(default)]
    pub external_squad: Option<SquadId>,
    pub periods: Vec<PeriodInput>,
    #[serde(default)]
    pub device_discounts: Vec<DeviceDiscount>,
    #[serde(default)]
    pub renewal: Option<RenewalInput>,
    #[serde(default)]
    pub texts: Option<TariffTexts>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct RenewalInput {
    pub traffic: RenewalTraffic,
    pub after_end: TrafficAfterEnd,
    pub min_days: Option<u32>,
    pub from_other: Option<bool>,
    pub when_hidden: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DevicesInput {
    pub included: u32,
    pub extra: Option<ExtraDevicesInput>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExtraDevicesInput {
    pub max: u32,
    pub monthly: CurrencyPrices,
    pub monthly_stars: Option<Stars>,
    pub offer_new: Option<bool>,
}

impl DevicesInput {
    fn policy(&self, offered: bool) -> DevicePolicy {
        DevicePolicy {
            included: self.included,
            extra: self.extra.as_ref().map(|extra| ExtraDevices {
                max: extra.max,
                monthly: extra.monthly,
                monthly_stars: extra.monthly_stars,
                offer_new: extra.offer_new.unwrap_or(offered),
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CategoryInput {
    pub name: String,
    #[serde(default)]
    pub sort: Option<i32>,
    #[serde(default = "enabled")]
    pub visible: bool,
    #[serde(default)]
    pub subscription_limit: Option<u32>,
    #[serde(default)]
    pub bot_menu: Option<CategoryMenu>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TariffStats {
    pub tariff_id: TariffId,
    pub sales_30d: i64,
    pub channels: TariffChannels,
}

fn prices_text(periods: &[&TariffPeriod], currency: Currency) -> String {
    let parts: Vec<String> = periods
        .iter()
        .map(|p| {
            let price = match (p.price(currency), p.stars) {
                (Some(money), _) => format::money_compact(money),
                (None, Some(stars)) => format!(
                    "{}\u{a0}{}",
                    stars.0,
                    format::plural_ru(stars.0.unsigned_abs(), "звезда", "звезды", "звёзд")
                ),
                (None, None) => "без цены".to_string(),
            };
            let traffic = p
                .traffic_limit_bytes
                .map(|bytes| format!(" · {}", format::traffic(bytes)))
                .unwrap_or_default();
            format!(
                "{price} за {}\u{a0}{}{traffic}",
                p.days,
                format::plural_ru(u64::from(p.days), "день", "дня", "дней")
            )
        })
        .collect();
    parts.join(", ")
}

pub(crate) fn update_details(
    name: &str,
    before: &[TariffPeriod],
    after: &[TariffPeriod],
    currency: Currency,
    moved: Option<(&str, &str)>,
) -> serde_json::Value {
    let mut pairs: Vec<(&TariffPeriod, &TariffPeriod)> = after
        .iter()
        .filter(|p| p.active)
        .filter_map(|new| {
            let old = before
                .iter()
                .find(|p| p.active && p.id == new.id)
                .or_else(|| {
                    before.iter().find(|p| {
                        p.active
                            && p.days == new.days
                            && p.traffic_limit_bytes == new.traffic_limit_bytes
                    })
                })?;
            let changed = old.traffic_limit_bytes != new.traffic_limit_bytes
                || match (old.price(currency), new.price(currency)) {
                    (None, None) => old.stars != new.stars,
                    (was, now) => was != now,
                };
            changed.then_some((old, new))
        })
        .collect();
    pairs.sort_by_key(|(old, _)| old.days);
    let mut from = serde_json::Map::new();
    let mut to = serde_json::Map::new();
    if let Some((old, new)) = moved {
        from.insert("category".into(), old.into());
        to.insert("category".into(), new.into());
    }
    if !pairs.is_empty() {
        let (old, new): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
        from.insert("prices".into(), prices_text(&old, currency).into());
        to.insert("prices".into(), prices_text(&new, currency).into());
    }
    if from.is_empty() {
        return serde_json::json!({ "name": name });
    }
    serde_json::json!({ "name": name, "from": from, "to": to })
}

pub const IN_USE: &str = "tariff.in_use";
pub const HOLDERS_SHOWN: i64 = 20;

fn count(n: i64, one: &str, few: &str, many: &str) -> String {
    let n = u64::try_from(n).unwrap_or_default();
    format!("{n} {}", plural_ru(n, one, few, many))
}

pub fn held(usage: &TariffUsage) -> String {
    match (usage.active, usage.ended) {
        (active, 0) => count(
            active,
            "действующая подписка",
            "действующие подписки",
            "действующих подписок",
        ),
        (0, ended) => count(
            ended,
            "закончившаяся подписка",
            "закончившиеся подписки",
            "закончившихся подписок",
        ),
        (_, ended) => format!(
            "{}, из них {} {ended}",
            count(usage.total(), "подписка", "подписки", "подписок"),
            plural_ru(
                u64::try_from(ended).unwrap_or_default(),
                "закончилась",
                "закончились",
                "закончились"
            )
        ),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TariffsView {
    pub currency: Currency,
    pub categories: Vec<Category>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub bot_menus: BTreeMap<CategoryId, CategoryMenu>,
    pub tariffs: Vec<Tariff>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub texts: BTreeMap<TariffId, TariffTexts>,
    pub english: bool,
    pub stats: Vec<TariffStats>,
    pub renewals: Vec<crate::renewals::BoundTerm>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApplyReport {
    pub users: usize,
    pub failed: usize,
    pub squads: bool,
    pub traffic: bool,
    pub devices: bool,
    pub external: bool,
    pub own_traffic: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SquadBrief {
    pub uuid: SquadId,
    pub name: String,
    pub nodes: Option<usize>,
}

const APPLY_BATCH: usize = 500;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Limits {
    devices: Option<u32>,
    traffic: Option<u64>,
}

struct LimitsEdit<'t> {
    before: &'t Tariff,
    after: &'t Tariff,
    traffic: bool,
    devices: bool,
    external: Option<Option<SquadId>>,
}

impl LimitsEdit<'_> {
    fn changes_traffic(&self, user: &TariffUser) -> bool {
        self.traffic
            && self.before.traffic_for(user.period_id) != self.after.traffic_for(user.period_id)
    }

    fn limits(&self, user: &TariffUser) -> Limits {
        let devices = self.devices.then(|| {
            user.device_limit.unwrap_or_else(|| {
                self.after
                    .devices
                    .included
                    .saturating_add(user.extra_devices)
            })
        });
        let traffic = (self.changes_traffic(user) && !user.own_traffic).then(|| {
            let base = self.after.traffic_for(user.period_id).remna_limit_bytes();
            with_extra(base, user.extra_traffic)
        });
        Limits { devices, traffic }
    }
}

const fn enabled() -> bool {
    true
}

fn invalid(field: &str, reason: impl Into<String>) -> ServiceError {
    ServiceError::rejected("tariff.invalid", format!("{field}: {}", reason.into()))
}

fn check_prices(field: &str, prices: &CurrencyPrices) -> ServiceResult<()> {
    for (currency, value) in [(Currency::Usd, prices.usd), (Currency::Rub, prices.rub)] {
        let Some(value) = value else {
            continue;
        };
        if value < 0 {
            return Err(invalid(field, "цена не может быть отрицательной"));
        }
        if currency == Currency::Rub && value % Currency::Rub.rounding_step() != 0 {
            return Err(invalid(field, "цена в рублях задаётся целыми рублями"));
        }
    }
    Ok(())
}

fn invalid_from(field: &str, err: DomainError) -> ServiceError {
    match err {
        DomainError::InvalidValue { reason, .. } => invalid(field, reason),
        other => other.into(),
    }
}

fn check_stars(field: &str, stars: Option<Stars>) -> ServiceResult<()> {
    if stars.is_some_and(|s| s.0 <= 0) {
        return Err(invalid(field, "цена в звёздах должна быть больше нуля"));
    }
    Ok(())
}

impl TariffInput {
    pub fn validate(&self) -> ServiceResult<()> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
            return Err(invalid("Название", "от 1 до 100 символов"));
        }
        if let Some(description) = self.description.as_deref() {
            clean_description(description).map_err(|err| invalid_from("Описание", err))?;
        }
        self.clean_texts()?;
        if self.periods.is_empty() {
            return Err(invalid("Сроки", "нужен хотя бы один срок"));
        }
        let by_period = self
            .periods
            .iter()
            .any(|p| p.active && p.traffic_limit_bytes.is_some());
        let mut terms: Vec<(u32, Option<u64>)> = Vec::with_capacity(self.periods.len());
        for period in &self.periods {
            if period.days == 0 || period.days > MAX_PERIOD_DAYS {
                return Err(invalid("Срок", "от 1 до 3650 дней"));
            }
            if period.traffic_limit_bytes == Some(0) {
                return Err(invalid(
                    "Трафик срока",
                    "оставьте поле пустым, чтобы действовал общий лимит",
                ));
            }
            let term = (
                period.days,
                period.traffic_limit_bytes.or(self.traffic.limit_bytes),
            );
            if period.active {
                if terms.contains(&term) {
                    return Err(invalid("Срок", same_term_reason(period.days, by_period)));
                }
                terms.push(term);
            }
            check_prices("Цена", &period.prices)?;
            check_stars("Цена в звёздах", period.stars)?;
        }
        if self.devices.included == 0 || self.devices.included > MAX_DEVICES {
            return Err(invalid("Устройств в тарифе", "от 1 до 100"));
        }
        if let Some(extra) = &self.devices.extra {
            if extra.max == 0 || extra.max > MAX_DEVICES {
                return Err(invalid("Доп. устройств не больше", "от 1 до 100"));
            }
            check_prices("Цена за устройство в месяц", &extra.monthly)?;
            check_stars("Цена устройства в звёздах", extra.monthly_stars)?;
            check_device_discounts(&self.device_discounts, extra.max)
                .map_err(|err| invalid_from("Скидка за доп. устройства", err))?;
        }
        self.traffic.validate()?;
        if let Some(addon) = &self.traffic_addon {
            for pack in &addon.packs {
                check_prices("Цена пакета трафика", &pack.prices)?;
                check_stars("Цена пакета в звёздах", pack.stars)?;
            }
        }
        if self.squads.is_empty() {
            return Err(invalid(
                "Сквады",
                "выберите хотя бы один сквад, иначе у клиентов не будет серверов",
            ));
        }
        let mut squads = self.squads.clone();
        squads.sort();
        squads.dedup();
        if squads.len() != self.squads.len() {
            return Err(invalid("Сквады", "сквад указан дважды"));
        }
        self.preview().validate()?;
        self.renewal_over(RenewalRules::default())?;
        Ok(())
    }

    fn preview(&self) -> Tariff {
        Tariff {
            traffic_addon: self.addon(),
            id: TariffId(0),
            category_id: self.category_id,
            name: self.name.trim().to_string(),
            description: self.description.clone(),
            on_sale: self.on_sale,
            sort: self.sort,
            periods: self
                .periods
                .iter()
                .map(|p| TariffPeriod {
                    traffic_limit_bytes: p.traffic_limit_bytes,
                    id: PeriodId(0),
                    days: p.days,
                    prices: p.prices,
                    stars: p.stars,
                    sort: p.sort,
                    active: p.active,
                })
                .collect(),
            devices: self.devices.policy(true),
            traffic: self.traffic,
            squads: self.squads.clone(),
            external_squad: self.external_squad,
            device_discounts: self.discounts(),
            renewal: self.renewal_of(RenewalRules::default()),
        }
    }

    fn renewal_of(&self, saved: RenewalRules) -> RenewalRules {
        let Some(input) = self.renewal else {
            return RenewalRules {
                when_hidden: saved.when_hidden && !self.on_sale,
                ..saved
            };
        };
        let from_other = input.from_other.unwrap_or(saved.from_other);
        RenewalRules {
            traffic: input.traffic,
            after_end: input.after_end,
            min_days: input.min_days,
            from_other: from_other && input.traffic == RenewalTraffic::Transfer,
            when_hidden: input.when_hidden.unwrap_or(saved.when_hidden) && !self.on_sale,
        }
    }

    fn renewal_over(&self, saved: RenewalRules) -> ServiceResult<RenewalRules> {
        let rules = self.renewal_of(saved);
        let shortest = self
            .periods
            .iter()
            .filter(|p| p.active)
            .map(|p| p.days)
            .min();
        rules
            .validate(shortest)
            .map_err(|err| invalid_from("Продлевать не чаще чем раз в", err))?;
        Ok(rules)
    }

    pub fn discounts(&self) -> Vec<DeviceDiscount> {
        match &self.devices.extra {
            Some(extra) => {
                check_device_discounts(&self.device_discounts, extra.max).unwrap_or_default()
            }
            None => Vec::new(),
        }
    }

    fn clean_texts(&self) -> ServiceResult<Option<TariffTexts>> {
        self.texts
            .as_ref()
            .map(TariffTexts::clean)
            .transpose()
            .map_err(|(field, err)| invalid_from(field, err))
    }

    fn addon(&self) -> Option<TrafficAddon> {
        self.traffic_addon
            .clone()
            .filter(|addon| !addon.packs.is_empty())
    }

    pub fn to_new(&self) -> NewTariff {
        NewTariff {
            traffic_addon: self.addon(),
            category_id: self.category_id,
            name: self.name.trim().to_string(),
            description: self
                .description
                .as_deref()
                .and_then(|d| clean_description(d).ok().flatten()),
            on_sale: self.on_sale,
            sort: self.sort,
            devices: self.devices.policy(true),
            traffic: self.traffic,
            squads: self.squads.clone(),
            external_squad: self.external_squad,
            periods: self
                .periods
                .iter()
                .map(|p| NewPeriod {
                    id: p.id,
                    traffic_limit_bytes: p.traffic_limit_bytes,
                    days: p.days,
                    prices: p.prices,
                    stars: p.stars,
                    sort: p.sort,
                    active: p.active,
                })
                .collect(),
        }
    }
}

impl CategoryInput {
    pub fn to_new(&self) -> ServiceResult<NewCategory> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 60 {
            return Err(invalid("Категория", "название от 1 до 60 символов"));
        }
        if let Some(menu) = &self.bot_menu {
            menu.validate()?;
        }
        check_subscription_limit(self.subscription_limit)
            .map_err(|err| invalid_from("Подписок этой категории у клиента", err))?;
        Ok(NewCategory {
            name: name.to_string(),
            sort: self.sort.unwrap_or(0),
            visible: self.visible,
        })
    }
}

pub struct TariffAdmin<'a> {
    services: &'a Services,
}

impl<'a> TariffAdmin<'a> {
    pub fn new(services: &'a Services) -> Self {
        TariffAdmin { services }
    }

    pub async fn bot_menus(&self) -> ServiceResult<BTreeMap<CategoryId, CategoryMenu>> {
        let mut conn = self.services.store().conn().await?;
        read_menus(&mut conn).await
    }

    pub async fn list(&self) -> ServiceResult<TariffsView> {
        let mut conn = self.services.store().conn().await?;
        let tariffs = conn.tariffs().list(true).await?;
        let ids: Vec<TariffId> = tariffs.iter().map(|t| t.id).collect();
        let channels = conn.tariffs().channels(&ids).await?;
        let since = self.services.now() - chrono::Duration::days(30);
        let sales: HashMap<TariffId, i64> = conn
            .tariffs()
            .sales_since(since)
            .await?
            .into_iter()
            .collect();
        let stats = ids
            .iter()
            .map(|id| TariffStats {
                tariff_id: *id,
                sales_30d: sales.get(id).copied().unwrap_or(0),
                channels: channels.get(id).copied().unwrap_or_default(),
            })
            .collect();
        Ok(TariffsView {
            currency: self.services.settings().currency,
            categories: conn.tariffs().categories(true).await?,
            bot_menus: read_menus(&mut conn).await?,
            tariffs,
            texts: conn.settings().tariff_texts().await?,
            english: self.services.settings().languages.several(),
            stats,
            renewals: crate::renewals::bound_terms(self.services),
        })
    }

    pub async fn set_channels(
        &self,
        id: TariffId,
        channels: TariffChannels,
        admin: AdminId,
    ) -> ServiceResult<TariffChannels> {
        if !channels.any() {
            return Err(invalid(
                "Где показывать",
                "оставьте хотя бы одно место или снимите тариф с продажи",
            ));
        }
        let mut tx = self.services.store().begin().await?;
        tx.tariffs().get(id).await?;
        tx.tariffs().set_channels(id, channels).await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "tariff.channels",
                "tariff",
                Some(id.0),
                serde_json::json!({ "channels": channels }),
            ))
            .await?;
        tx.commit().await?;
        Ok(channels)
    }

    pub async fn usage(&self, id: TariffId, people: bool) -> ServiceResult<TariffUsage> {
        let mut conn = self.services.store().conn().await?;
        conn.tariffs().get(id).await?;
        let shown = if people { HOLDERS_SHOWN } else { 0 };
        Ok(conn.tariffs().usage(id, self.services.now(), shown).await?)
    }

    pub async fn delete(&self, id: TariffId, admin: AdminId) -> ServiceResult<()> {
        let mut tx = self.services.store().begin().await?;
        let tariff = tx.tariffs().get(id).await?;
        let usage = tx.tariffs().usage(id, self.services.now(), 0).await?;
        if usage.total() > 0 {
            return Err(ServiceError::rejected(
                IN_USE,
                format!(
                    "На тарифе {}. Удалить его можно, когда подписок на нём не останется: переведите клиентов на другой тариф или удалите их подписки в карточке клиента",
                    held(&usage)
                ),
            ));
        }
        tx.tariffs().soft_delete(id).await?;
        tx.settings()
            .set_tariff_texts(id, &TariffTexts::default(), Some(admin))
            .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "tariff.delete",
                "tariff",
                Some(id.0),
                serde_json::json!({ "name": tariff.name }),
            ))
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn delete_category(
        &self,
        id: CategoryId,
        move_to: Option<CategoryId>,
        admin: AdminId,
    ) -> ServiceResult<()> {
        const TARGET: &str = "Куда перенести тарифы";
        if move_to == Some(id) {
            return Err(invalid(TARGET, "выберите другую категорию"));
        }
        let ids: Vec<CategoryId> = std::iter::once(id).chain(move_to).collect();
        let mut tx = self.services.store().begin().await?;
        let found = tx.tariffs().lock_categories(&ids).await?;
        let live = |id: CategoryId| found.iter().find(|c| c.id == id);
        let category = live(id).ok_or(StoreError::NotFound("категория"))?;
        let target = match move_to {
            Some(to) => Some(
                live(to)
                    .ok_or_else(|| invalid(TARGET, "этой категории уже нет, обновите страницу"))?,
            ),
            None => None,
        };
        let moved = match target {
            Some(to) => tx.tariffs().move_tariffs(id, to.id).await?,
            None => Vec::new(),
        };
        if tx.tariffs().category_tariffs(id).await? > 0 {
            return Err(ServiceError::rejected(
                "category.in_use",
                "В категории есть тарифы. Выберите, в какую категорию их перенести, или удалите их",
            ));
        }
        tx.tariffs().delete_category(id).await?;
        tx.settings().delete(&format!("{MENU_PREFIX}{id}")).await?;
        let moved_to = target
            .filter(|_| !moved.is_empty())
            .map(|to| to.name.as_str());
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "category.delete",
                "category",
                Some(id.0),
                serde_json::json!({
                    "name": category.name,
                    "moved_tariffs": moved,
                    "moved_to": moved_to,
                }),
            ))
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn squads(&self) -> ServiceResult<Vec<SquadBrief>> {
        let remna = self.services.remna()?;
        let squads = remna.internal_squads().await?.internal_squads;
        let mut counts = Vec::with_capacity(squads.len());
        for squad in &squads {
            counts.push(
                remna
                    .squad_accessible_nodes(squad.uuid)
                    .await
                    .ok()
                    .map(|nodes| nodes.accessible_nodes.len()),
            );
        }
        let mut out: Vec<(i64, SquadBrief)> = squads
            .into_iter()
            .zip(counts)
            .map(|(squad, nodes)| {
                (
                    squad.view_position,
                    SquadBrief {
                        uuid: SquadId(squad.uuid),
                        name: squad.name,
                        nodes,
                    },
                )
            })
            .collect();
        out.sort_by_key(|(position, _)| *position);
        Ok(out.into_iter().map(|(_, squad)| squad).collect())
    }

    pub async fn apply_to_subscribers(
        &self,
        before: &Tariff,
        after: &Tariff,
    ) -> ServiceResult<ApplyReport> {
        let mut old_squads = before.squads.clone();
        old_squads.sort();
        let mut new_squads = after.squads.clone();
        new_squads.sort();
        let squads = old_squads != new_squads;
        let traffic = before.traffic != after.traffic
            || after.periods.iter().any(|p| {
                before
                    .period(p.id)
                    .is_some_and(|b| b.traffic_limit_bytes != p.traffic_limit_bytes)
            });
        let devices = before.devices.included != after.devices.included;
        let shared = self.services.settings().shared_remna.clone();
        let new_external = shared.squad_for(after.external_squad);
        let external = shared.external_squad.is_some()
            && shared.squad_for(before.external_squad) != new_external;
        let mut report = ApplyReport {
            users: 0,
            failed: 0,
            squads,
            traffic,
            devices,
            external,
            own_traffic: 0,
        };
        if !(squads || traffic || devices || external) {
            return Ok(report);
        }
        let users = {
            let mut conn = self.services.store().conn().await?;
            conn.subscriptions()
                .linked_for_tariff(after.id, None)
                .await?
        };
        report.users = users.len();
        if users.is_empty() {
            return Ok(report);
        }
        let remna = self.services.remna()?;
        let mut failed: HashSet<RemnaUserId> = HashSet::new();
        if squads {
            let target: Vec<uuid::Uuid> = after.squads.iter().map(|s| s.0).collect();
            let (held, cut) = {
                let mut tx = self.services.store().begin().await?;
                let held = crate::grace::hold_for_tariff(&mut tx, after.id, &target).await?;
                let cut = crate::subscriptions::quota::show_for_tariff(
                    &mut tx,
                    after.id,
                    &target,
                    &held,
                    self.services.now(),
                )
                .await?;
                tx.commit().await?;
                (held, cut)
            };
            let own: HashSet<RemnaUserId> = cut.values().flatten().copied().collect();
            let movable: Vec<RemnaUserId> = users
                .iter()
                .map(|user| user.user_id)
                .filter(|id| !held.contains(id) && !own.contains(id))
                .collect();
            for (squads, ids) in std::iter::once((target, movable)).chain(cut) {
                for chunk in ids.chunks(APPLY_BATCH) {
                    let ids: Vec<RemnaUserId> = chunk.to_vec();
                    let request = BulkSquadsRequest {
                        user_ids: ids.clone(),
                        active_internal_squads: squads.clone(),
                    };
                    if let Err(err) = remna.bulk_update_squads(&request).await {
                        tracing::warn!(tariff = %after.id, error = %err, "сквады подписчиков не обновились");
                        failed.extend(ids);
                    }
                }
            }
        }
        if traffic || devices || external {
            let edit = LimitsEdit {
                before,
                after,
                traffic,
                devices,
                external: external.then_some(new_external),
            };
            let mut groups: BTreeMap<Limits, Vec<TariffUser>> = BTreeMap::new();
            for user in users {
                let kept = user.own_traffic && edit.changes_traffic(&user);
                report.own_traffic += usize::from(kept);
                let limits = edit.limits(&user);
                if limits == Limits::default() && !external {
                    report.users -= usize::from(kept && !squads);
                    continue;
                }
                groups.entry(limits).or_default().push(user);
            }
            for group in groups.into_values() {
                for chunk in group.chunks(APPLY_BATCH) {
                    if let Err(err) = self.send_limits(&*remna, &edit, chunk, &mut failed).await {
                        tracing::warn!(tariff = %after.id, error = %err, "лимиты подписчиков не обновились");
                        failed.extend(chunk.iter().map(|user| user.user_id));
                    }
                }
            }
        }
        report.failed = failed.len();
        Ok(report)
    }

    async fn send_limits(
        &self,
        remna: &dyn RemnawaveApi,
        edit: &LimitsEdit<'_>,
        users: &[TariffUser],
        failed: &mut HashSet<RemnaUserId>,
    ) -> ServiceResult<()> {
        let ids: Vec<SubscriptionId> = users.iter().map(|user| user.id).collect();
        let mut tx = self.services.store().begin().await?;
        tx.lock_all(LockSpace::Subscription, ids.iter().map(|id| id.0))
            .await?;
        let current = tx
            .subscriptions()
            .linked_for_tariff(edit.after.id, Some(&ids))
            .await?;
        let mut groups: BTreeMap<Limits, Vec<TariffUser>> = BTreeMap::new();
        for user in current {
            groups.entry(edit.limits(&user)).or_default().push(user);
        }
        for (limits, users) in groups {
            if limits == Limits::default() && edit.external.is_none() {
                continue;
            }
            let ids: Vec<SubscriptionId> = users.iter().map(|user| user.id).collect();
            if limits.traffic.is_some() && edit.before.traffic.reset != edit.after.traffic.reset {
                tx.subscriptions()
                    .remeasure_extra_traffic(&ids, self.services.now())
                    .await?;
            }
            let request = BulkUpdateRequest {
                user_ids: users.iter().map(|user| user.user_id).collect(),
                fields: BulkUserFields {
                    status: None,
                    traffic_limit_bytes: limits
                        .traffic
                        .map(|bytes| i64::try_from(bytes).unwrap_or(i64::MAX)),
                    traffic_limit_strategy: limits
                        .traffic
                        .map(|_| edit.after.traffic.reset.strategy()),
                    expire_at: None,
                    hwid_device_limit: limits
                        .devices
                        .map(|total| (total > 0).then_some(i64::from(total))),
                    tag: None,
                    external_squad_uuid: edit.external.map(|squad| squad.map(|s| s.0)),
                },
            };
            match (remna.bulk_update_users(&request).await, limits.traffic) {
                (Ok(()), Some(limit)) => {
                    tx.subscriptions().tariff_traffic_sent(&ids, limit).await?;
                }
                (Ok(()), None) => {}
                (Err(err), _) => {
                    tracing::warn!(tariff = %edit.after.id, error = %err, "лимиты подписчиков не обновились");
                    failed.extend(request.user_ids);
                }
            }
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn get(&self, id: TariffId) -> ServiceResult<Tariff> {
        let mut conn = self.services.store().conn().await?;
        Ok(conn.tariffs().get(id).await?)
    }

    async fn check_references(
        &self,
        db: &mut impl Db,
        input: &TariffInput,
        previous: Option<SquadId>,
    ) -> ServiceResult<()> {
        if !db
            .tariffs()
            .categories(true)
            .await?
            .iter()
            .any(|c| c.id == input.category_id)
        {
            return Err(ServiceError::NotFound("категория"));
        }
        if let Some(grace) = self.services.settings().autorenew.grace_squad
            && input.squads.contains(&grace)
        {
            return Err(invalid(
                "Сквады",
                format!(
                    "сквад {grace} выбран для отсрочки в «Настройки → Оплата»: в нём работают только Telegram и оплата"
                ),
            ));
        }
        let Ok(remna) = self.services.remna() else {
            return Ok(());
        };
        if let Some(external) = input.external_squad.filter(|s| Some(*s) != previous) {
            match remna.external_squads().await {
                Ok(known) if !known.external_squads.iter().any(|k| k.uuid == external.0) => {
                    return Err(invalid(
                        "Внешний сквад",
                        format!("в Remnawave нет внешнего сквада {external}"),
                    ));
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(error = %err, "внешний сквад тарифа не сверен с Remnawave");
                }
            }
        }
        match remna.internal_squads().await {
            Ok(known) => {
                let missing: Vec<String> = input
                    .squads
                    .iter()
                    .filter(|s| !known.internal_squads.iter().any(|k| k.uuid == s.0))
                    .map(|s| s.to_string())
                    .collect();
                if missing.is_empty() {
                    Ok(())
                } else {
                    Err(invalid(
                        "Сквады",
                        format!("в Remnawave нет сквадов {}", missing.join(", ")),
                    ))
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "сквады тарифа не сверены с Remnawave");
                Ok(())
            }
        }
    }

    pub async fn create(&self, input: &TariffInput, admin: AdminId) -> ServiceResult<Tariff> {
        input.validate()?;
        let mut tx = self.services.store().begin().await?;
        self.check_references(&mut tx, input, None).await?;
        let created = tx.tariffs().create(&input.to_new()).await?;
        tx.tariffs()
            .set_device_discounts(created.id, &input.discounts())
            .await?;
        tx.tariffs()
            .set_renewal(created.id, &input.renewal_over(RenewalRules::default())?)
            .await?;
        save_texts(&mut tx, created.id, input.clean_texts()?.as_ref(), admin).await?;
        let tariff = tx.tariffs().get(created.id).await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "tariff.create",
                "tariff",
                Some(tariff.id.0),
                serde_json::json!({ "name": tariff.name }),
            ))
            .await?;
        tx.commit().await?;
        Ok(tariff)
    }

    pub async fn update(
        &self,
        id: TariffId,
        input: &TariffInput,
        admin: AdminId,
    ) -> ServiceResult<Tariff> {
        input.validate()?;
        let mut tx = self.services.store().begin().await?;
        let current = tx.tariffs().get(id).await?;
        let renewal = input.renewal_over(current.renewal)?;
        let mut next = input.to_new();
        next.devices = input
            .devices
            .policy(current.devices.extra.as_ref().is_none_or(|e| e.offer_new));
        let moved = if input.category_id == current.category_id {
            None
        } else {
            let moved =
                move_category(&mut tx, id, current.category_id, input.category_id, admin).await?;
            next.sort = moved.sort;
            Some(moved)
        };
        self.check_references(&mut tx, input, current.external_squad)
            .await?;
        tx.tariffs().update(id, &next).await?;
        tx.tariffs()
            .set_device_discounts(id, &input.discounts())
            .await?;
        tx.tariffs().set_renewal(id, &renewal).await?;
        let texts = save_texts(&mut tx, id, input.clean_texts()?.as_ref(), admin).await?;
        let tariff = tx.tariffs().get(id).await?;
        let mut details = update_details(
            &tariff.name,
            &current.periods,
            &tariff.periods,
            self.services.settings().currency,
            moved.as_ref().map(|m| (m.from.as_str(), m.to.as_str())),
        );
        if !texts.is_empty() {
            details["texts"] = serde_json::json!(texts);
        }
        tx.audit()
            .record(&Actor::Admin(admin).audit("tariff.update", "tariff", Some(id.0), details))
            .await?;
        tx.commit().await?;
        Ok(tariff)
    }

    pub async fn update_and_apply(
        &self,
        id: TariffId,
        input: &TariffInput,
        admin: AdminId,
        apply: bool,
    ) -> ServiceResult<(Tariff, Option<ApplyReport>)> {
        let before = self.get(id).await?;
        let tariff = self.update(id, input, admin).await?;
        if !apply {
            return Ok((tariff, None));
        }
        let report = self.apply_to_subscribers(&before, &tariff).await?;
        let mut tx = self.services.store().begin().await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "tariff.apply",
                "tariff",
                Some(id.0),
                serde_json::json!({ "report": report }),
            ))
            .await?;
        tx.commit().await?;
        Ok((tariff, Some(report)))
    }

    pub async fn set_on_sale(
        &self,
        id: TariffId,
        on_sale: bool,
        when_hidden: Option<bool>,
        admin: AdminId,
    ) -> ServiceResult<Tariff> {
        let mut tx = self.services.store().begin().await?;
        tx.tariffs().set_on_sale(id, on_sale).await?;
        let saved = tx.tariffs().get(id).await?.renewal;
        let renewal = RenewalRules {
            when_hidden: !on_sale && when_hidden.unwrap_or(saved.when_hidden),
            ..saved
        };
        if renewal != saved {
            tx.tariffs().set_renewal(id, &renewal).await?;
        }
        let mut details = serde_json::json!({ "on_sale": on_sale });
        if renewal.when_hidden {
            details["when_hidden"] = true.into();
        }
        tx.audit()
            .record(&Actor::Admin(admin).audit("tariff.on_sale", "tariff", Some(id.0), details))
            .await?;
        let tariff = tx.tariffs().get(id).await?;
        tx.commit().await?;
        Ok(tariff)
    }

    pub async fn reorder(
        &self,
        category_id: CategoryId,
        ids: &[TariffId],
        admin: AdminId,
    ) -> ServiceResult<()> {
        if ids.is_empty() {
            return Err(invalid(
                "Порядок тарифов",
                "список тарифов не может быть пустым",
            ));
        }
        let mut tx = self.services.store().begin().await?;
        let ordered = tx.tariffs().reorder(category_id, ids).await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "tariff.reorder",
                "category",
                Some(category_id.0),
                serde_json::json!({ "ids": ordered }),
            ))
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn reorder_categories(
        &self,
        ids: &[CategoryId],
        admin: AdminId,
    ) -> ServiceResult<()> {
        if ids.is_empty() {
            return Err(invalid(
                "Порядок категорий",
                "список категорий не может быть пустым",
            ));
        }
        let mut tx = self.services.store().begin().await?;
        let ordered = tx.tariffs().reorder_categories(ids).await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "category.reorder",
                "category",
                None,
                serde_json::json!({ "ids": ordered }),
            ))
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn create_category(
        &self,
        input: &CategoryInput,
        admin: AdminId,
    ) -> ServiceResult<Category> {
        let mut category = input.to_new()?;
        let mut tx = self.services.store().begin().await?;
        if input.sort.is_none() {
            category.sort = tx.tariffs().next_category_sort().await?;
        }
        let created = tx.tariffs().create_category(&category).await?;
        let created = tx
            .tariffs()
            .set_subscription_limit(created.id, input.subscription_limit)
            .await?;
        let menu = input.bot_menu.as_ref().map(|menu| menu.over(None));
        save_menu(&mut tx, created.id, menu.as_ref(), admin).await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "category.create",
                "category",
                Some(created.id.0),
                serde_json::json!({
                    "name": created.name,
                    "subscription_limit": created.subscription_limit,
                    "bot_menu": input.bot_menu.as_ref().map(|m| m.enabled),
                }),
            ))
            .await?;
        tx.commit().await?;
        Ok(created)
    }

    pub async fn update_category(
        &self,
        id: CategoryId,
        input: &CategoryInput,
        admin: AdminId,
    ) -> ServiceResult<Category> {
        let category = input.to_new()?;
        let mut tx = self.services.store().begin().await?;
        tx.tariffs()
            .update_category(id, &category.name, input.sort, category.visible)
            .await?;
        let updated = tx
            .tariffs()
            .set_subscription_limit(id, input.subscription_limit)
            .await?;
        let menu = match &input.bot_menu {
            Some(menu) => {
                let saved: Option<serde_json::Value> =
                    tx.settings().get(&format!("{MENU_PREFIX}{id}")).await?;
                let saved = saved.and_then(|value| serde_json::from_value(value).ok());
                Some(menu.over(saved.as_ref()))
            }
            None => None,
        };
        save_menu(&mut tx, updated.id, menu.as_ref(), admin).await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "category.update",
                "category",
                Some(id.0),
                serde_json::json!({
                    "name": updated.name,
                    "visible": updated.visible,
                    "subscription_limit": updated.subscription_limit,
                    "bot_menu": input.bot_menu.as_ref().map(|m| m.enabled),
                }),
            ))
            .await?;
        tx.commit().await?;
        Ok(updated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn подписки_на_тарифе_названы_с_правильными_окончаниями() {
        let usage = |active, ended| TariffUsage {
            active,
            ended,
            holders: Vec::new(),
        };
        for (active, ended, text) in [
            (1, 0, "1 действующая подписка"),
            (2, 0, "2 действующие подписки"),
            (5, 0, "5 действующих подписок"),
            (11, 0, "11 действующих подписок"),
            (21, 0, "21 действующая подписка"),
            (0, 1, "1 закончившаяся подписка"),
            (0, 3, "3 закончившиеся подписки"),
            (2, 1, "3 подписки, из них закончилась 1"),
            (1, 4, "5 подписок, из них закончились 4"),
        ] {
            assert_eq!(held(&usage(active, ended)), text);
        }
    }

    fn input() -> TariffInput {
        TariffInput {
            traffic_addon: None,
            category_id: CategoryId(1),
            name: " Стандарт ".into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: DevicesInput {
                included: 3,
                extra: Some(ExtraDevicesInput {
                    max: 2,
                    monthly: CurrencyPrices {
                        usd: Some(99),
                        rub: Some(4_900),
                    },
                    monthly_stars: Some(Stars(50)),
                    offer_new: None,
                }),
            },
            traffic: TrafficPolicy::UNLIMITED,
            squads: vec![SquadId(Uuid::from_u128(1))],
            external_squad: None,
            device_discounts: Vec::new(),
            renewal: None,
            texts: None,
            periods: vec![PeriodInput {
                id: None,
                traffic_limit_bytes: None,
                days: 30,
                prices: CurrencyPrices {
                    usd: Some(299),
                    rub: Some(19_900),
                },
                stars: Some(Stars(150)),
                sort: 0,
                active: true,
            }],
        }
    }

    #[test]
    fn в_журнал_пишется_цена_только_если_изменилась_она() {
        let period = |days, rub: Option<i64>, stars, active| TariffPeriod {
            traffic_limit_bytes: None,
            id: PeriodId(i64::from(days)),
            days,
            prices: CurrencyPrices { usd: None, rub },
            stars,
            sort: 0,
            active,
        };
        let details = |before: &[TariffPeriod], after: &[TariffPeriod]| {
            update_details("Плюс", before, after, Currency::Rub, None)
        };
        let before = [
            period(90, Some(79_900), None, true),
            period(30, Some(29_900), None, true),
        ];
        assert_eq!(
            details(&before, &before),
            serde_json::json!({ "name": "Плюс" })
        );
        let added = [
            period(30, Some(29_900), Some(Stars(200)), true),
            period(365, Some(299_000), None, true),
        ];
        assert_eq!(
            details(&before, &added),
            serde_json::json!({ "name": "Плюс" })
        );
        let changed = [
            period(30, Some(34_900), None, true),
            period(90, Some(89_900), None, false),
        ];
        let got = details(&before, &changed);
        let side = |key: &str| got[key]["prices"].as_str().unwrap().replace('\u{a0}', " ");
        assert_eq!(side("from"), "299 ₽ за 30 дней");
        assert_eq!(side("to"), "349 ₽ за 30 дней");
        let stars = |n| [period(30, None, Some(Stars(n)), true)];
        let got = details(&stars(100), &stars(121));
        let side = |key: &str| got[key]["prices"].as_str().unwrap().replace('\u{a0}', " ");
        assert_eq!(side("from"), "100 звёзд за 30 дней");
        assert_eq!(side("to"), "121 звезда за 30 дней");
    }

    #[test]
    fn перенос_в_другую_категорию_виден_в_журнале_рядом_с_ценой() {
        let period = |rub| TariffPeriod {
            traffic_limit_bytes: None,
            id: PeriodId(1),
            days: 30,
            prices: CurrencyPrices {
                usd: None,
                rub: Some(rub),
            },
            stars: None,
            sort: 0,
            active: true,
        };
        let moved = Some(("Старая", "Новая"));
        let same = update_details("Плюс", &[period(100)], &[period(100)], Currency::Rub, moved);
        assert_eq!(
            same,
            serde_json::json!({
                "name": "Плюс",
                "from": { "category": "Старая" },
                "to": { "category": "Новая" },
            })
        );
        let both = update_details("Плюс", &[period(100)], &[period(200)], Currency::Rub, moved);
        assert_eq!(both["from"]["category"], "Старая");
        assert_eq!(both["to"]["category"], "Новая");
        assert!(both["from"]["prices"].is_string() && both["to"]["prices"].is_string());
    }

    #[test]
    fn тариф_из_формы_проверяется_до_записи() {
        assert!(input().validate().is_ok());
        assert_eq!(input().to_new().name, "Стандарт");
        let mut kopecks = input();
        kopecks.periods[0].prices.rub = Some(19_950);
        assert!(kopecks.validate().is_err());
        let mut twice = input();
        twice.periods.push(twice.periods[0].clone());
        assert!(twice.validate().is_err());
        let mut no_squads = input();
        no_squads.squads.clear();
        assert!(no_squads.validate().is_err());
        let mut no_devices = input();
        no_devices.devices.included = 0;
        assert!(no_devices.validate().is_err());
        let mut free_stars = input();
        free_stars.periods[0].stars = Some(Stars(0));
        assert!(free_stars.validate().is_err());
    }

    #[test]
    fn два_срока_по_тридцать_дней_допустимы_только_с_разным_трафиком() {
        let gib = sn_domain::traffic::GIB;
        let reason = |input: &TariffInput| match input.validate() {
            Err(err) => err.to_string(),
            Ok(()) => panic!("проверка пропустила тариф"),
        };
        let mut terms = input();
        terms.traffic = TrafficPolicy {
            limit_bytes: Some(100 * gib),
            reset: sn_domain::traffic::TrafficReset::Month,
        };
        let mut small = terms.periods[0].clone();
        small.traffic_limit_bytes = Some(50 * gib);
        terms.periods.push(small);
        assert!(terms.validate().is_ok());
        assert_eq!(
            terms.to_new().periods[1].traffic_limit_bytes,
            Some(50 * gib)
        );
        let mut same = terms.clone();
        same.periods[1].traffic_limit_bytes = Some(100 * gib);
        assert!(
            reason(&same).contains("одинаковым трафиком"),
            "{}",
            reason(&same)
        );
        let mut zero = terms.clone();
        zero.periods[1].traffic_limit_bytes = Some(0);
        assert!(
            reason(&zero).contains("оставьте поле пустым"),
            "{}",
            reason(&zero)
        );
        let mut retired = same.clone();
        retired.periods[1].active = false;
        assert!(retired.validate().is_ok());
    }

    #[test]
    fn в_журнал_пишется_смена_трафика_у_срока() {
        let gib = sn_domain::traffic::GIB;
        let period = |id, own: Option<u64>| TariffPeriod {
            traffic_limit_bytes: own,
            id: PeriodId(id),
            days: 30,
            prices: CurrencyPrices {
                usd: None,
                rub: Some(19_900),
            },
            stars: None,
            sort: 0,
            active: true,
        };
        let before = [period(1, Some(50 * gib)), period(2, None)];
        let after = [period(1, Some(70 * gib)), period(2, None)];
        let got = update_details("Плюс", &before, &after, Currency::Rub, None);
        let side = |key: &str| got[key]["prices"].as_str().unwrap().replace('\u{a0}', " ");
        assert_eq!(side("from"), "199 ₽ за 30 дней · 50 ГБ");
        assert_eq!(side("to"), "199 ₽ за 30 дней · 70 ГБ");
        assert_eq!(
            update_details("Плюс", &before, &before, Currency::Rub, None),
            serde_json::json!({ "name": "Плюс" })
        );
    }

    #[test]
    fn без_поля_в_запросе_предложение_доп_устройств_новой_подписке_остаётся_прежним() {
        let offered = |input: &TariffInput, saved: bool| {
            input
                .devices
                .policy(saved)
                .extra
                .map(|extra| extra.offer_new)
        };
        let mut input = input();
        assert_eq!(offered(&input, false), Some(false));
        assert_eq!(offered(&input, true), Some(true));
        assert_eq!(
            input.to_new().devices.extra.map(|e| e.offer_new),
            Some(true)
        );
        if let Some(extra) = input.devices.extra.as_mut() {
            extra.offer_new = Some(true);
        }
        assert_eq!(offered(&input, false), Some(true));
        input.devices.extra = None;
        assert_eq!(offered(&input, false), None);
    }

    #[test]
    fn описание_тарифа_из_формы_проверяется_и_сохраняется_с_разметкой() {
        let with = |text: &str| TariffInput {
            description: Some(text.into()),
            ..input()
        };
        let formatted = with("  <B>Тариф:</B> 30 дней\r\n\r\n<s>от 419 ₽</s> & <i>скидка</i>\n");
        assert!(formatted.validate().is_ok());
        assert_eq!(
            formatted.to_new().description.as_deref(),
            Some("<b>Тариф:</b> 30 дней\n\n<s>от 419 ₽</s> &amp; <i>скидка</i>")
        );
        assert_eq!(with("  \n ").to_new().description, None);
        let unclosed = with("<b>Тариф: 30 дней")
            .validate()
            .unwrap_err()
            .to_string();
        assert!(
            unclosed.contains("Описание: тег <b> не закрыт"),
            "{unclosed}"
        );
        let long = with(&"я".repeat(2_001)).validate().unwrap_err().to_string();
        assert!(
            long.contains("Описание: описание длиннее 2000 знаков"),
            "{long}"
        );
        assert!(
            with(&format!("<b>{}</b>", "я".repeat(2_000)))
                .validate()
                .is_ok()
        );
    }

    #[test]
    fn скидка_за_устройства_из_формы_проверяется_и_сортируется() {
        let step = |from, percent| DeviceDiscount { from, percent };
        let mut ladder = input();
        ladder.device_discounts = vec![step(2, 20), step(1, 10)];
        assert!(ladder.validate().is_ok());
        assert_eq!(ladder.discounts(), vec![step(1, 10), step(2, 20)]);
        let mut too_many = input();
        too_many.device_discounts = vec![step(3, 10)];
        let err = too_many.validate().unwrap_err().to_string();
        assert!(err.contains("Скидка за доп. устройства"), "{err}");
        let mut falling = input();
        falling.device_discounts = vec![step(1, 20), step(2, 10)];
        assert!(falling.validate().is_err());
        let mut not_sold = input();
        not_sold.devices.extra = None;
        not_sold.device_discounts = vec![step(1, 10)];
        assert!(not_sold.validate().is_ok());
        assert!(not_sold.discounts().is_empty());
    }

    #[test]
    fn лимит_подписок_категории_из_формы() {
        let category = |limit| CategoryInput {
            name: "С обходом".into(),
            sort: None,
            visible: true,
            subscription_limit: limit,
            bot_menu: None,
        };
        assert!(category(None).to_new().is_ok());
        assert!(category(Some(1)).to_new().is_ok());
        assert!(category(Some(0)).to_new().is_err());
        assert!(category(Some(101)).to_new().is_err());
    }
}
