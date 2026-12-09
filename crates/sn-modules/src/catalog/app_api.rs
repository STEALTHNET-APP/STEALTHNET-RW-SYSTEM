use super::{config_flag, config_number};
use crate::error::ModuleError;
use crate::module::{Module, ModuleConfig};
use async_trait::async_trait;
use sn_domain::module::ModuleId;
use sn_domain::settings::SettingField;

pub const TRIAL_DAYS_DEFAULT: u32 = 3;
pub const TRIAL_DAYS_MAX: u32 = 30;
pub const TRIALS_PER_IP_DEFAULT: u32 = 5;
pub const TRIALS_PER_IP_MAX: u32 = 1000;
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub guest: bool,
    pub trial_days: u32,
    pub trials_per_ip: u32,
    pub return_link: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            guest: true,
            trial_days: TRIAL_DAYS_DEFAULT,
            trials_per_ip: TRIALS_PER_IP_DEFAULT,
            return_link: None,
        }
    }
}

fn number(
    config: &ModuleConfig,
    key: &str,
    label: &str,
    min: u32,
    max: u32,
    default: u32,
) -> Result<u32, String> {
    let value = match config.get(key) {
        None | Some(serde_json::Value::Null) => return Ok(default),
        Some(serde_json::Value::String(s)) if s.trim().is_empty() => return Ok(default),
        Some(_) => {
            config_number(config, key).ok_or_else(|| format!("{label}: нужно целое число"))?
        }
    };
    u32::try_from(value)
        .ok()
        .filter(|value| (min..=max).contains(value))
        .ok_or_else(|| format!("{label}: от {min} до {max}"))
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

impl Settings {
    pub fn parse(config: &ModuleConfig) -> Result<Settings, String> {
        let base = Settings::default();
        Ok(Settings {
            guest: config_flag(config, "guest").unwrap_or(base.guest),
            trial_days: number(
                config,
                "trial_days",
                "Пробный период",
                0,
                TRIAL_DAYS_MAX,
                base.trial_days,
            )?,
            trials_per_ip: number(
                config,
                "trials_per_ip",
                "Пробных периодов с одного адреса",
                1,
                TRIALS_PER_IP_MAX,
                base.trials_per_ip,
            )?,
            return_link: config.text("return_link").map(return_link).transpose()?,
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
            SettingField::number(
                "trial_days",
                "Пробный период, дней",
                "От 0 до 30, один раз на устройство, 0 — без пробного периода. Серверы и трафик берутся из пробного периода в «Тарифах», он должен быть включён",
            )
            .with_default("3"),
            SettingField::number(
                "trials_per_ip",
                "Пробных периодов с одного адреса в сутки",
                "От 1 до 1000. Сверх этого гость входит без пробного периода",
            )
            .with_default("5"),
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
            }
        );
        for wrong in [
            json!({ "trial_days": 31 }),
            json!({ "trial_days": -1 }),
            json!({ "trial_days": "три" }),
            json!({ "trials_per_ip": 0 }),
            json!({ "trials_per_ip": 1001 }),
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
