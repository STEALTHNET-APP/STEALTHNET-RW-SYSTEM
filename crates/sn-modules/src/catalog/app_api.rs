use super::{config_flag, config_number};
use crate::error::ModuleError;
use crate::module::{Module, ModuleConfig};
use async_trait::async_trait;
use sn_domain::ids::SquadId;
use sn_domain::module::ModuleId;
use sn_domain::settings::SettingField;
use sn_domain::traffic::GIB;

pub const TRIAL_DAYS_DEFAULT: u32 = 3;
pub const TRIAL_DAYS_MAX: u32 = 30;
pub const TRIALS_PER_IP_DEFAULT: u32 = 5;
pub const TRIALS_PER_IP_MAX: u32 = 1000;
pub const FREE_TRAFFIC_DEFAULT: u32 = 20;
pub const FREE_DAYS_DEFAULT: u32 = 30;
pub const FREE_DAYS_MAX: u32 = 365;
pub const TRAFFIC_MAX: u32 = 100_000;
pub const RETURN_LINK_MAX: usize = 200;

const FORBIDDEN_SCHEMES: [&str; 11] = [
    "about",
    "blob",
    "chrome",
    "content",
    "data",
    "file",
    "ftp",
    "http",
    "javascript",
    "vbscript",
    "ws",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FreeTerms {
    pub squad: SquadId,
    pub traffic_gb: u32,
    pub days: u32,
}

impl FreeTerms {
    pub fn traffic_bytes(&self) -> u64 {
        u64::from(self.traffic_gb) * GIB
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub guest: bool,
    pub key_login: bool,
    pub key_page: bool,
    pub key_topup: bool,
    pub key_items: bool,
    pub trial_days: u32,
    pub trial_traffic_gb: Option<u32>,
    pub trials_per_ip: u32,
    pub free: Option<FreeTerms>,
    pub return_link: Option<String>,
    pub page_link: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            guest: true,
            key_login: false,
            key_page: false,
            key_topup: false,
            key_items: false,
            trial_days: TRIAL_DAYS_DEFAULT,
            trial_traffic_gb: None,
            trials_per_ip: TRIALS_PER_IP_DEFAULT,
            free: None,
            return_link: None,
            page_link: None,
        }
    }
}

fn filled(
    config: &ModuleConfig,
    key: &str,
    label: &str,
    min: u32,
    max: u32,
) -> Result<Option<u32>, String> {
    let value = match config.get(key) {
        None | Some(serde_json::Value::Null) => return Ok(None),
        Some(serde_json::Value::String(s)) if s.trim().is_empty() => return Ok(None),
        Some(_) => {
            config_number(config, key).ok_or_else(|| format!("{label}: нужно целое число"))?
        }
    };
    u32::try_from(value)
        .ok()
        .filter(|value| (min..=max).contains(value))
        .map(Some)
        .ok_or_else(|| format!("{label}: от {min} до {max}"))
}

fn number(
    config: &ModuleConfig,
    key: &str,
    label: &str,
    min: u32,
    max: u32,
    default: u32,
) -> Result<u32, String> {
    Ok(filled(config, key, label, min, max)?.unwrap_or(default))
}

fn free_terms(config: &ModuleConfig) -> Result<Option<FreeTerms>, String> {
    let squad = config
        .text("free_squad")
        .map(|raw| raw.trim().parse().map(SquadId))
        .transpose()
        .map_err(|_| "Сквад бесплатного доступа: выберите его из списка".to_string())?;
    let traffic_gb = number(
        config,
        "free_traffic_gb",
        "Трафик бесплатного доступа",
        1,
        TRAFFIC_MAX,
        FREE_TRAFFIC_DEFAULT,
    )?;
    let days = number(
        config,
        "free_days",
        "Обновление бесплатного трафика",
        1,
        FREE_DAYS_MAX,
        FREE_DAYS_DEFAULT,
    )?;
    if !config_flag(config, "free").unwrap_or(false) {
        return Ok(None);
    }
    let squad = squad.ok_or("Выберите сквад бесплатного доступа: без него включить нельзя")?;
    Ok(Some(FreeTerms {
        squad,
        traffic_gb,
        days,
    }))
}

pub fn return_link(raw: &str) -> Result<String, String> {
    let link = raw.trim();
    let refuse = || Err("Ссылка возврата: нужен вид myapp://payment".to_string());
    if link.len() > RETURN_LINK_MAX {
        return Err(format!(
            "Ссылка возврата: не длиннее {RETURN_LINK_MAX} символов"
        ));
    }
    let Some((scheme, rest)) = link.split_once(':') else {
        return refuse();
    };
    let plain = |c: char| c.is_ascii_graphic() && !"\"'<>`\\{}|^#".contains(c);
    let scheme_fits = scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    if !scheme_fits || !rest.starts_with("//") || rest.len() < 3 || !rest.chars().all(plain) {
        return refuse();
    }
    if FORBIDDEN_SCHEMES.contains(&scheme.to_ascii_lowercase().as_str()) {
        return Err(format!(
            "Ссылка возврата: адрес {scheme}: приложение не откроет, нужен вид myapp://payment или https://"
        ));
    }
    Ok(link.to_string())
}

pub fn page_link(raw: &str) -> Result<String, String> {
    let link = raw.trim();
    if link.len() > RETURN_LINK_MAX {
        return Err(format!(
            "Страница после оплаты: адрес не длиннее {RETURN_LINK_MAX} символов"
        ));
    }
    let plain = |c: char| c.is_ascii_graphic() && !"\"'<>`\\{}|^#@".contains(c);
    let fits = link.strip_prefix("https://").is_some_and(|rest| {
        rest.starts_with(|c: char| c.is_ascii_alphanumeric()) && rest.chars().all(plain)
    });
    if !fits {
        return Err(
            "Страница после оплаты: нужен адрес вида https://sub.example.com/paid.html".into(),
        );
    }
    Ok(link.to_string())
}

impl Settings {
    pub fn parse(config: &ModuleConfig) -> Result<Settings, String> {
        let base = Settings::default();
        Ok(Settings {
            guest: config_flag(config, "guest").unwrap_or(base.guest),
            key_login: config_flag(config, "key_login").unwrap_or(base.key_login),
            key_page: config_flag(config, "key_page").unwrap_or(base.key_page),
            key_topup: config_flag(config, "key_topup").unwrap_or(base.key_topup),
            key_items: config_flag(config, "key_items").unwrap_or(base.key_items),
            trial_days: number(
                config,
                "trial_days",
                "Пробный период",
                0,
                TRIAL_DAYS_MAX,
                base.trial_days,
            )?,
            trial_traffic_gb: filled(
                config,
                "trial_traffic_gb",
                "Трафик пробного периода",
                0,
                TRAFFIC_MAX,
            )?,
            trials_per_ip: number(
                config,
                "trials_per_ip",
                "Пробных периодов с одного адреса",
                1,
                TRIALS_PER_IP_MAX,
                base.trials_per_ip,
            )?,
            free: free_terms(config)?,
            return_link: config.text("return_link").map(return_link).transpose()?,
            page_link: config.text("page_link").map(page_link).transpose()?,
        })
    }

    pub fn of(config: &ModuleConfig) -> Settings {
        Settings::parse(config).unwrap_or_default()
    }
}

pub struct AppApiModule;

#[async_trait]
impl Module for AppApiModule {
    fn id(&self) -> ModuleId {
        ModuleId::AppApi
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::flag(
                "guest",
                "Вход без регистрации",
                "Приложение входит по номеру устройства. Выключено — только по почте и паролю",
            )
            .with_default("true"),
            SettingField::flag(
                "key_login",
                "Вход по ключу подписки",
                "Клиент вставляет в приложение ссылку подписки из бота или кабинета. По ключу видны только сама подписка и оплата, почта и устройства закрыты",
            ),
            SettingField::flag(
                "key_page",
                "Оплата на своей странице подписки",
                "Своя страница подписки по её ссылке показывает тарифы и выставляет счёт на продление. Бесплатный доступ и устройства не трогает. Работает и без входа по ключу",
            ),
            SettingField::flag(
                "key_topup",
                "Пополнение баланса на своей странице подписки",
                "Своя страница подписки выставляет счёт на пополнение баланса владельца. Сам баланс страница не видит и не тратит. Работает и без оплаты продления",
            ),
            SettingField::flag(
                "key_items",
                "Трафик и устройства на своей странице подписки",
                "Своя страница подписки продаёт пакеты трафика и доп. устройства к этой подписке. Нужен включённый модуль «Доп. опции». Работает и без оплаты продления",
            ),
            SettingField::text(
                "page_link",
                "Страница после оплаты",
                "Вид https://sub.example.com/paid.html. Туда клиент вернётся после оплаты на странице подписки. Пусто — увидит страницу панели со статусом платежа",
            )
            .optional(),
            SettingField::number(
                "trial_days",
                "Пробный период, дней",
                "От 0 до 30, один раз на устройство, 0 — без пробного периода. Серверы и трафик берутся из пробного периода в «Тарифах», он должен быть включён",
            )
            .with_default("3"),
            SettingField::number(
                "trial_traffic_gb",
                "Трафик пробного периода, ГБ",
                "Только для приложения. Пусто — как в «Тарифах», 0 — без ограничения",
            ),
            SettingField::number(
                "trials_per_ip",
                "Пробных периодов с одного адреса в сутки",
                "От 1 до 1000. Сверх этого гость входит без пробного периода",
            )
            .with_default("5"),
            SettingField::flag(
                "free",
                "Бесплатный доступ после подписки",
                "Когда пробный период или подписка закончились, приложение само переходит на бесплатный доступ: свои серверы и свой лимит трафика. Достаётся только тем, кто вошёл в приложение",
            ),
            SettingField::text(
                "free_squad",
                "Сквад бесплатного доступа",
                "Создайте в Remnawave отдельный сквад с одним-двумя серверами. Остальные серверы на бесплатном доступе не видны",
            )
            .optional(),
            SettingField::number(
                "free_traffic_gb",
                "Бесплатный трафик, ГБ",
                "Когда он закончится, VPN остановится до даты обновления. Остаток на следующий период не переносится",
            )
            .with_default("20"),
            SettingField::number(
                "free_days",
                "Период бесплатного трафика, суток",
                "От 1 до 365. Когда период проходит, трафик снова полный. Дата у каждого клиента своя: отсчёт идёт от начала его бесплатного доступа",
            )
            .with_default("30"),
            SettingField::text(
                "return_link",
                "Ссылка возврата в приложение",
                "Вид myapp://payment. Её открывает кнопка на странице после оплаты. Пусто — страница без кнопки",
            )
            .optional(),
        ]
    }

    fn validate_config(&self, config: &ModuleConfig) -> Result<(), ModuleError> {
        Settings::parse(config)
            .map(|_| ())
            .map_err(ModuleError::Invalid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(value: serde_json::Value) -> Result<Settings, String> {
        Settings::parse(&ModuleConfig::from_value(&value))
    }

    #[test]
    fn пустые_настройки_дают_трое_суток_пробного_периода() {
        let settings = parse(json!({})).unwrap();
        assert_eq!(settings, Settings::default());
        assert!(settings.guest);
        assert_eq!(settings.trial_days, 3);
        assert_eq!(settings.trials_per_ip, 5);
        assert_eq!(
            parse(json!({ "trial_days": "", "return_link": " ", "trials_per_ip": null })).unwrap(),
            Settings::default()
        );
    }

    #[test]
    fn настройки_читаются_и_проверяются() {
        let settings = parse(json!({
            "guest": false, "trial_days": "0", "trials_per_ip": 12,
            "return_link": " myapp://payment?from=web "
        }))
        .unwrap();
        assert_eq!(
            settings,
            Settings {
                guest: false,
                trial_days: 0,
                trials_per_ip: 12,
                return_link: Some("myapp://payment?from=web".into()),
                ..Settings::default()
            }
        );
        for wrong in [
            json!({ "trial_days": 31 }),
            json!({ "trial_days": -1 }),
            json!({ "trial_days": "три" }),
            json!({ "trial_traffic_gb": -1 }),
            json!({ "trial_traffic_gb": "много" }),
            json!({ "trials_per_ip": 0 }),
            json!({ "trials_per_ip": 1001 }),
        ] {
            assert!(parse(wrong.clone()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn оплата_на_странице_подписки_включается_отдельно_от_входа_по_ключу() {
        for old in [
            json!({}),
            json!({ "key_login": true }),
            json!({ "guest": true, "key_login": "true", "trial_days": "5" }),
        ] {
            assert!(!parse(old.clone()).unwrap().key_page, "{old}");
        }
        let page = parse(json!({ "key_page": true })).unwrap();
        assert!(page.key_page);
        assert!(!page.key_login);
        assert_eq!(
            Settings {
                key_page: false,
                ..page
            },
            Settings::default()
        );
    }

    #[test]
    fn пополнение_и_опции_на_странице_включаются_по_отдельности() {
        let old = parse(json!({ "key_page": true, "key_login": true })).unwrap();
        assert_eq!((old.key_topup, old.key_items), (false, false));
        let topup = parse(json!({ "key_topup": true })).unwrap();
        assert_eq!(
            topup,
            Settings {
                key_topup: true,
                ..Settings::default()
            }
        );
        let items = parse(json!({ "key_items": "true" })).unwrap();
        assert_eq!(
            items,
            Settings {
                key_items: true,
                ..Settings::default()
            }
        );
    }

    #[test]
    fn трафик_пробного_периода_отличает_пусто_от_нуля() {
        assert_eq!(parse(json!({})).unwrap().trial_traffic_gb, None);
        assert_eq!(
            parse(json!({ "trial_traffic_gb": " " }))
                .unwrap()
                .trial_traffic_gb,
            None
        );
        assert_eq!(
            parse(json!({ "trial_traffic_gb": "0" }))
                .unwrap()
                .trial_traffic_gb,
            Some(0)
        );
    }

    #[test]
    fn бесплатный_доступ_включается_только_со_сквадом() {
        let squad = "8f14e45f-ceea-467f-a0e6-1f5b6f0c9a01";
        assert_eq!(parse(json!({})).unwrap().free, None);
        assert_eq!(parse(json!({ "free_squad": squad })).unwrap().free, None);
        let on = parse(json!({ "free": true, "free_squad": squad }))
            .unwrap()
            .free
            .unwrap();
        assert_eq!(on.squad.to_string(), squad);
        assert_eq!((on.traffic_gb, on.days), (20, 30));
        assert_eq!(on.traffic_bytes(), 20 * GIB);
        let own = parse(json!({
            "free": true, "free_squad": squad, "free_traffic_gb": "5", "free_days": 7
        }))
        .unwrap()
        .free
        .unwrap();
        assert_eq!((own.traffic_gb, own.days), (5, 7));
        for wrong in [
            json!({ "free": true }),
            json!({ "free": true, "free_squad": " " }),
            json!({ "free": true, "free_squad": "бесплатный" }),
            json!({ "free_squad": "бесплатный" }),
            json!({ "free": true, "free_squad": squad, "free_traffic_gb": 0 }),
            json!({ "free": true, "free_squad": squad, "free_days": 0 }),
            json!({ "free": true, "free_squad": squad, "free_days": 366 }),
        ] {
            assert!(parse(wrong.clone()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn ссылка_возврата_не_принимает_опасные_адреса() {
        for good in [
            "myapp://payment",
            "com.example.vpn://pay/return",
            "https://app.example.com/pay",
            "MyApp://x?a=1&b=2",
        ] {
            assert_eq!(return_link(good).unwrap(), good);
        }
        for bad in [
            "payment",
            "myapp:payment",
            "myapp://",
            "javascript://alert(1)",
            "JavaScript://x",
            "data://text/html,x",
            "vbscript://x",
            "file:///etc/passwd",
            "http://app.example.com",
            "myapp://pay\"onclick=1",
            "myapp://pay<script>",
            "myapp://pay ment",
            "1app://payment",
            "ы://payment",
        ] {
            assert!(return_link(bad).is_err(), "{bad}");
        }
        assert!(return_link(&format!("myapp://{}", "a".repeat(RETURN_LINK_MAX))).is_err());
    }

    #[test]
    fn страница_после_оплаты_принимает_только_обычный_адрес_https() {
        for good in [
            "https://sub.example.com/paid.html",
            "https://sub.example.com",
            "https://sub.example.com:8443/assets/paid?from=sub",
        ] {
            assert_eq!(page_link(good).unwrap(), good);
            let settings = parse(json!({ "page_link": format!(" {good} ") })).unwrap();
            assert_eq!(settings.page_link.as_deref(), Some(good));
        }
        for bad in [
            "http://sub.example.com",
            "sub.example.com/paid.html",
            "myapp://payment",
            "javascript://alert(1)",
            "https://",
            "https:///paid.html",
            "https://user@sub.example.com/",
            "https://sub.example.com/#/manage",
            "https://sub.example.com/a b",
            "https://sub.example.com/\"><script>",
            "https://sub.example.com/страница",
        ] {
            assert!(page_link(bad).is_err(), "{bad}");
            assert!(parse(json!({ "page_link": bad })).is_err(), "{bad}");
        }
        assert!(
            page_link(&format!(
                "https://sub.example.com/{}",
                "a".repeat(RETURN_LINK_MAX)
            ))
            .is_err()
        );
        assert_eq!(parse(json!({ "page_link": " " })).unwrap().page_link, None);
    }

    #[test]
    fn форма_модуля_проверяет_настройки() {
        let module = AppApiModule;
        assert_eq!(module.id(), ModuleId::AppApi);
        assert!(!module.info().enabled_by_default);
        assert!(module.validate_config(&ModuleConfig::default()).is_ok());
        let wrong = ModuleConfig::from_value(&json!({ "return_link": "javascript://x" }));
        assert!(matches!(
            module.validate_config(&wrong),
            Err(ModuleError::Invalid(_))
        ));
    }
}
