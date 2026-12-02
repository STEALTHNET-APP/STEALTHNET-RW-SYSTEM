//! Чеки «Мой налог» для самозанятых.
//!
//! Модуль хранит настройки и на каждую оплату реальными рублями ставит
//! запись в очередь `nalogo_receipts`. Сам чек выбивает фоновая задача
//! в `sn_services::nalogo`: ей нужны прокси, бот и почта.

use crate::catalog::config_flag;
use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::module::{Module, ModuleConfig};
use async_trait::async_trait;
use sn_domain::events::DomainEvent;
use sn_domain::ids::{ClientId, PaymentId};
use sn_domain::module::ModuleId;
use sn_domain::money::{Amount, PayCurrency};
use sn_domain::payment::{ProviderId, providers};
use sn_domain::settings::SettingField;
use sn_store::Db;

pub const DEFAULT_ITEM: &str = "Интернет-сервис - Пополнение баланса на {amount} ({id})";
pub const ITEM_MAX: usize = 200;
pub const PLACEHOLDERS: [&str; 2] = ["{amount}", "{id}"];

/// Чек выбивается только за живые рубли: не за баланс, звёзды и ручные
/// отметки «оплачено» из админки.
pub fn counts(provider: &str, amount: Amount) -> bool {
    amount.currency == PayCurrency::Rub
        && amount.minor > 0
        && !matches!(
            provider,
            providers::BALANCE | providers::STARS | providers::MANUAL
        )
}

/// ИНН самозанятого — 12 цифр.
pub fn valid_inn(raw: &str) -> bool {
    let inn = raw.trim();
    inn.len() == 12 && inn.bytes().all(|b| b.is_ascii_digit())
}

pub fn check_item(raw: &str) -> Result<(), String> {
    let item = raw.trim();
    if item.chars().count() > ITEM_MAX {
        return Err(format!(
            "«Текст позиции в чеке» — не длиннее {ITEM_MAX} знаков"
        ));
    }
    let mut rest = item.to_string();
    for p in PLACEHOLDERS {
        rest = rest.replace(p, "");
    }
    if rest.contains('{') || rest.contains('}') {
        return Err("«Текст позиции в чеке»: можно подставлять только {amount} и {id}".to_string());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NalogoConfig {
    pub inn: String,
    pub password: String,
    pub proxy: Option<String>,
    pub item: String,
    pub send_client: bool,
}

impl NalogoConfig {
    /// `None`, пока не заполнены ИНН и пароль.
    pub fn of(config: &ModuleConfig) -> Option<Self> {
        let inn = config.text("inn").filter(|i| valid_inn(i))?.to_string();
        let password = config.text("password")?.to_string();
        Some(NalogoConfig {
            inn,
            password,
            proxy: config.text("proxy").map(str::to_string),
            item: config
                .text("item")
                .filter(|i| check_item(i).is_ok())
                .unwrap_or(DEFAULT_ITEM)
                .to_string(),
            send_client: config_flag(config, "send_client").unwrap_or(true),
        })
    }
}

pub struct NalogoModule;

#[async_trait]
impl Module for NalogoModule {
    fn id(&self) -> ModuleId {
        ModuleId::Nalogo
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::text("inn", "ИНН", "12 цифр, как в приложении «Мой налог»."),
            SettingField::secret(
                "password",
                "Пароль от «Мой налог»",
                "Пароль от личного кабинета налогоплательщика. Хранится зашифрованным.",
            ),
            SettingField::secret(
                "proxy",
                "Прокси для nalog.ru",
                "Сайт налоговой не пускает зарубежные адреса. Укажите прокси в России, например socks5h://логин:пароль@адрес:порт. Хранится зашифрованным.",
            )
            .optional(),
            SettingField::text(
                "item",
                "Текст позиции в чеке",
                "{amount} — сумма, {id} — Telegram ID клиента или его номер. До 200 знаков.",
            )
            .optional()
            .with_default(DEFAULT_ITEM),
            SettingField::flag(
                "send_client",
                "Отправлять чек клиенту",
                "Картинкой в бот, а если бота нет — письмом на почту.",
            )
            .with_default("true"),
        ]
    }

    fn validate_config(&self, config: &ModuleConfig) -> Result<(), ModuleError> {
        if let Some(inn) = config.text("inn")
            && !valid_inn(inn)
        {
            return Err(ModuleError::Invalid("«ИНН» — 12 цифр".to_string()));
        }
        if let Some(item) = config.text("item") {
            check_item(item).map_err(ModuleError::Invalid)?;
        }
        if let Some(proxy) = config.text("proxy") {
            sn_egress::Proxy::parse(proxy).map_err(|err| {
                ModuleError::Invalid(format!("«Прокси для nalog.ru» записан неверно: {err}"))
            })?;
        }
        Ok(())
    }

    async fn on_event(&self, ctx: &ModuleContext, event: &DomainEvent) -> Result<(), ModuleError> {
        if let DomainEvent::PaymentPaid {
            payment_id,
            client_id,
            amount,
            provider,
            ..
        } = event
        {
            enqueue(ctx, *payment_id, *client_id, *amount, provider).await?;
        }
        Ok(())
    }
}

/// Ставит оплату в очередь на чек. Повтор события ничего не меняет.
pub async fn enqueue(
    ctx: &ModuleContext,
    payment_id: PaymentId,
    client_id: ClientId,
    amount: Amount,
    provider: &ProviderId,
) -> Result<bool, ModuleError> {
    if !counts(provider.as_str(), amount) {
        return Ok(false);
    }
    let mut conn = ctx.store.conn().await?;
    let inserted = sqlx::query(
        "INSERT INTO nalogo_receipts (payment_id, client_id, amount_minor, operation_time) \
         SELECT p.id, $2, $3, COALESCE(p.paid_at, now()) FROM payments p WHERE p.id = $1 \
         ON CONFLICT (payment_id) DO NOTHING",
    )
    .bind(payment_id.0)
    .bind(client_id.0)
    .bind(amount.minor)
    .execute(conn.conn())
    .await
    .map_err(|err| ModuleError::Store(err.into()))?
    .rows_affected();
    Ok(inserted > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rub(minor: i64) -> Amount {
        Amount {
            minor,
            currency: PayCurrency::Rub,
        }
    }

    #[test]
    fn чек_только_за_живые_рубли() {
        assert!(counts(providers::YOOKASSA, rub(34_900)));
        assert!(!counts(providers::BALANCE, rub(34_900)));
        assert!(!counts(providers::MANUAL, rub(34_900)));
        assert!(!counts(providers::YOOKASSA, rub(0)));
        assert!(!counts(
            providers::STARS,
            Amount {
                minor: 100,
                currency: PayCurrency::Xtr
            }
        ));
    }

    #[test]
    fn инн_и_текст_позиции_проверяются() {
        assert!(valid_inn("123456789012"));
        assert!(!valid_inn("1234567890"));
        assert!(!valid_inn("12345678901a"));
        assert!(check_item(DEFAULT_ITEM).is_ok());
        assert!(check_item("Оплата {sum}").is_err());
        assert!(check_item(&"я".repeat(201)).is_err());
    }

    #[test]
    fn без_инн_и_пароля_настроек_нет() {
        let mut config = ModuleConfig::default();
        assert!(NalogoConfig::of(&config).is_none());
        config.0.insert("inn".into(), "123456789012".into());
        assert!(NalogoConfig::of(&config).is_none());
        config.0.insert("password".into(), "x".into());
        let parsed = NalogoConfig::of(&config).unwrap();
        assert_eq!(parsed.item, DEFAULT_ITEM);
        assert!(parsed.send_client);
        assert!(parsed.proxy.is_none());
    }
}
