use crate::error::{ServiceError, ServiceResult};
use crate::multi_bots::valid_token;
use crate::services::Services;
use crate::settings::{read_secret, write_secret};
use crate::{Actor, bot_webhook};
use sn_domain::ids::AdminId;
use sn_domain::module::ModuleId;
use sn_domain::settings::secret_keys;
use sn_modules::catalog::stats_bot::{STATUS_KEY, TOKEN_FIELD};
use sn_store::Db;

pub const TAKEN: &str = "stats_bot.taken";

fn secret_key() -> String {
    secret_keys::module(ModuleId::StatsBot.as_str(), TOKEN_FIELD)
}

pub struct StatsBotOps<'a> {
    services: &'a Services,
}

impl<'a> StatsBotOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        StatsBotOps { services }
    }

    pub async fn token(&self) -> ServiceResult<Option<String>> {
        let mut conn = self.services.store().conn().await?;
        read_secret(&mut conn, self.services.secrets(), &secret_key()).await
    }

    pub async fn refuse_token(&self, db: &mut impl Db, bot_id: i64) -> ServiceResult<()> {
        let own = read_secret(db, self.services.secrets(), &secret_key()).await?;
        if own.as_deref().and_then(bot_webhook::bot_id) == Some(bot_id) {
            return Err(ServiceError::rejected(
                TAKEN,
                "Этот бот занят модулем «Бот статистики»: сначала отключите его там",
            ));
        }
        Ok(())
    }

    pub async fn connect(&self, raw: Option<&str>, admin: AdminId) -> ServiceResult<()> {
        let mut tx = self.services.store().begin().await?;
        let token = match raw {
            None => None,
            Some(raw) => {
                let (bot_id, token) = valid_token(raw).ok_or_else(|| {
                    ServiceError::rejected(
                        "stats_bot.token",
                        "Токен выглядит как 123456789:AAH… — скопируйте его из @BotFather целиком",
                    )
                })?;
                if self.services.primary_bot_id() == Some(bot_id) {
                    return Err(ServiceError::rejected(
                        "stats_bot.primary",
                        "Это основной бот панели. Создайте для статистики отдельного бота",
                    ));
                }
                if tx.multi_bots().get(bot_id).await?.is_some() {
                    return Err(ServiceError::rejected(
                        "stats_bot.extra",
                        "Это дополнительный бот панели. Создайте для статистики отдельного бота",
                    ));
                }
                Some(token)
            }
        };
        write_secret(
            &mut tx,
            self.services.secrets(),
            &secret_key(),
            token.as_deref(),
            Some(admin),
        )
        .await?;
        tx.bot_state().remove(STATUS_KEY).await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                if token.is_some() {
                    "stats_bot.token_set"
                } else {
                    "stats_bot.token_removed"
                },
                "stats_bot",
                None,
                serde_json::json!({}),
            ))
            .await?;
        tx.commit().await?;
        self.services.stats_bot_changed().notify_waiters();
        Ok(())
    }
}

impl Services {
    pub fn stats_bot(&self) -> StatsBotOps<'_> {
        StatsBotOps::new(self)
    }
}
