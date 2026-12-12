#[cfg(test)]
mod tests;

use crate::error::ModuleError;
use crate::module::{Module, ModuleConfig};
use async_trait::async_trait;
use base64::Engine;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use sn_domain::module::ModuleId;
use sn_domain::settings::SettingField;

pub const NOT_CONFIGURED: &str = "Не заданы ключи Clerk: формы входа в кабинете нет";
pub const TEST_KEYS: &str = "Ключи тестового окружения Clerk (pk_test_): у формы будет пометка Development mode и строгие лимиты Clerk. Для клиентов нужны боевые ключи pk_live_ и sk_live_";
const KEY_MAX: usize = 300;
const HOST_MAX: usize = 253;
const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClerkSettings {
    pub publishable_key: String,
    pub secret_key: String,
    pub frontend_api: String,
    pub live: bool,
}

fn host_fits(host: &str) -> bool {
    host.len() <= HOST_MAX
        && host.contains('.')
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

pub fn frontend_api(publishable_key: &str) -> Option<(String, bool)> {
    let key = publishable_key.trim();
    let (live, encoded) = match (key.strip_prefix("pk_live_"), key.strip_prefix("pk_test_")) {
        (Some(rest), _) => (true, rest),
        (_, Some(rest)) => (false, rest),
        _ => return None,
    };
    if key.len() > KEY_MAX || encoded.is_empty() {
        return None;
    }
    let decoded = LENIENT.decode(encoded).ok()?;
    let text = String::from_utf8(decoded).ok()?;
    let host = text.strip_suffix('$')?.to_ascii_lowercase();
    host_fits(&host).then_some((host, live))
}

fn secret_fits(secret: &str, live: bool) -> Result<(), String> {
    let (prefix, other) = if live {
        ("sk_live_", "sk_test_")
    } else {
        ("sk_test_", "sk_live_")
    };
    if secret.starts_with(other) {
        return Err(format!(
            "Secret key из другого окружения: к ключу {} нужен ключ {prefix}…",
            if live { "pk_live_" } else { "pk_test_" }
        ));
    }
    let body = secret.strip_prefix(prefix).ok_or_else(|| {
        "Secret key начинается с sk_live_ или sk_test_: скопируйте его в Clerk Dashboard → API keys".to_string()
    })?;
    if body.is_empty() || secret.len() > KEY_MAX || !body.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err("Secret key скопирован не целиком или с лишними знаками".into());
    }
    Ok(())
}

impl ClerkSettings {
    pub fn parse(config: &ModuleConfig) -> Result<Option<Self>, String> {
        let (publishable, secret) =
            match (config.text("publishable_key"), config.text("secret_key")) {
                (None, None) => return Ok(None),
                (Some(publishable), Some(secret)) => (publishable, secret),
                _ => return Err("Clerk: укажите и Publishable key, и Secret key".into()),
            };
        let (frontend_api, live) = frontend_api(publishable).ok_or_else(|| {
            "Publishable key выглядит как pk_live_… или pk_test_…: скопируйте его в Clerk Dashboard → API keys целиком".to_string()
        })?;
        secret_fits(secret, live)?;
        Ok(Some(ClerkSettings {
            publishable_key: publishable.to_string(),
            secret_key: secret.to_string(),
            frontend_api,
            live,
        }))
    }

    pub fn origin(&self) -> String {
        format!("https://{}", self.frontend_api)
    }

    pub fn jwks(&self) -> String {
        format!("{}/.well-known/jwks.json", self.origin())
    }
}

pub struct ClerkModule;

#[async_trait]
impl Module for ClerkModule {
    fn id(&self) -> ModuleId {
        ModuleId::Clerk
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::text(
                "publishable_key",
                "Publishable key",
                "Clerk Dashboard → Configure → API keys. Начинается с pk_live_ (боевой) или pk_test_ (тестовый)",
            )
            .optional(),
            SettingField::secret(
                "secret_key",
                "Secret key",
                "Там же, ключ из того же окружения: sk_live_ к pk_live_, sk_test_ к pk_test_",
            )
            .optional(),
        ]
    }

    fn validate_config(&self, config: &ModuleConfig) -> Result<(), ModuleError> {
        ClerkSettings::parse(config)
            .map(|_| ())
            .map_err(ModuleError::Invalid)
    }

    fn config_warning(&self, config: &ModuleConfig) -> Option<&'static str> {
        match ClerkSettings::parse(config) {
            Ok(Some(settings)) if settings.live => None,
            Ok(Some(_)) => Some(TEST_KEYS),
            _ => Some(NOT_CONFIGURED),
        }
    }
}
