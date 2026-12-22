use crate::Actor;
use crate::bot_runtime::BotState;
use crate::bot_webhook::bot_id as token_bot_id;
use crate::error::{ServiceError, ServiceResult};
use crate::services::{ExtraBot, Services};
use crate::settings::{read_secret, write_secret};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::client::{Client, RegistrationSource};
use sn_domain::ids::{AdminId, ClientId, PaymentId};
use sn_domain::settings::keys;
use sn_store::{ClientBot, Db, MAIN_BOT, MultiBotRecord};

const SECRET_PREFIX: &str = "telegram.multi_bot.";
pub const NAME_MAX: usize = 60;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MultiBotView {
    pub bot_id: i64,
    pub name: String,
    pub username: Option<String>,
    pub enabled: bool,
    pub status: serde_json::Value,
    pub clients: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PrimaryBot {
    pub username: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MultiBotsView {
    pub bots: Vec<MultiBotView>,
    pub primary: Option<PrimaryBot>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct BotChoice {
    pub bot_id: Option<i64>,
    pub token: String,
    pub extra: bool,
}

impl std::fmt::Debug for BotChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BotChoice")
            .field("bot_id", &self.bot_id)
            .field("extra", &self.extra)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CardBot {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    pub main: bool,
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CardBots {
    pub first: Option<CardBot>,
    pub recorded: bool,
    pub opened: Vec<CardBot>,
}

pub async fn card_bots(
    services: &Services,
    db: &mut impl Db,
    client: &Client,
) -> ServiceResult<Option<CardBots>> {
    let names = db.multi_bots().names().await?;
    if names.is_empty() {
        return Ok(None);
    }
    let primary = services.primary_bot_id();
    let seen = db.multi_bots().of_client(client.id).await?;
    let from_bot = matches!(
        client.registration_source,
        RegistrationSource::Bot | RegistrationSource::Miniapp
    );
    if !from_bot && seen.is_empty() {
        return Ok(None);
    }
    let first = if from_bot {
        db.multi_bots().first_of(client.id).await?
    } else {
        None
    };
    let username = db
        .settings()
        .get(keys::BOT_USERNAME)
        .await?
        .and_then(|value| value.as_str().map(str::to_string));
    let named = |bot_id: i64| {
        if bot_id == MAIN_BOT || Some(bot_id) == primary {
            return CardBot {
                name: "Основной бот".into(),
                username: username.clone(),
                main: true,
                removed: false,
            };
        }
        match names.iter().find(|bot| bot.bot_id == bot_id) {
            Some(bot) => CardBot {
                name: bot.name.clone(),
                username: bot.username.clone(),
                main: false,
                removed: bot.removed_at.is_some(),
            },
            None => CardBot {
                name: format!("Бот {bot_id}"),
                username: None,
                main: false,
                removed: true,
            },
        }
    };
    Ok(Some(CardBots {
        recorded: first.is_some_and(|bot| bot.recorded),
        first: first.map(|bot| named(bot.bot_id)),
        opened: seen.iter().map(|bot| named(bot.bot_id)).collect(),
    }))
}

pub fn secret_key(bot_id: i64) -> String {
    format!("{SECRET_PREFIX}{bot_id}")
}

pub fn valid_token(raw: &str) -> Option<(i64, String)> {
    let token = raw.trim();
    let (id, secret) = token.split_once(':')?;
    let well_formed = !id.is_empty()
        && id.len() <= 18
        && id.bytes().all(|b| b.is_ascii_digit())
        && secret.len() >= 20
        && secret
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !well_formed {
        return None;
    }
    let bot_id = id.parse::<i64>().ok().filter(|id| *id > 0)?;
    Some((bot_id, token.to_string()))
}

fn clean_name(raw: &str) -> ServiceResult<String> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > NAME_MAX {
        return Err(ServiceError::rejected(
            "multi_bots.name",
            "Название бота — от 1 до 60 символов",
        ));
    }
    Ok(name)
}

fn view(record: MultiBotRecord, live: Option<BotState>) -> MultiBotView {
    let status = if !record.enabled {
        serde_json::json!({ "state": "off" })
    } else {
        match live {
            Some(state) => serde_json::to_value(state).unwrap_or(record.status),
            None => record.status,
        }
    };
    MultiBotView {
        bot_id: record.bot_id,
        name: record.name,
        username: record.username,
        enabled: record.enabled,
        status,
        clients: record.clients,
        created_at: record.created_at,
    }
}

fn reachable(rows: &[ClientBot], primary: Option<i64>, enabled: &[i64]) -> bool {
    let primary_open = primary.is_some_and(|primary| {
        !rows
            .iter()
            .any(|row| row.bot_id == primary && row.unreachable)
    });
    primary_open
        || rows
            .iter()
            .any(|row| !row.unreachable && enabled.contains(&row.bot_id))
}

pub struct MultiBotsOps<'a> {
    services: &'a Services,
}

impl<'a> MultiBotsOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        MultiBotsOps { services }
    }

    fn primary_choice(&self) -> Option<BotChoice> {
        self.services.primary_bot_token().map(|token| BotChoice {
            bot_id: token_bot_id(&token),
            token,
            extra: false,
        })
    }

    fn enabled_ids(&self) -> Vec<i64> {
        self.services
            .extra_bots()
            .iter()
            .map(|bot| bot.bot_id)
            .collect()
    }

    pub async fn list(&self) -> ServiceResult<MultiBotsView> {
        let (records, username) = {
            let mut conn = self.services.store().conn().await?;
            let records = conn.multi_bots().list().await?;
            let username = conn
                .settings()
                .get(keys::BOT_USERNAME)
                .await?
                .and_then(|value| value.as_str().map(str::to_string));
            (records, username)
        };
        let bots = records
            .into_iter()
            .map(|record| {
                let live = self
                    .services
                    .extra_runtime(record.bot_id)
                    .map(|rt| rt.state());
                view(record, live)
            })
            .collect();
        let primary = self
            .services
            .primary_bot_token()
            .map(|_| PrimaryBot { username });
        Ok(MultiBotsView { bots, primary })
    }

    async fn get(&self, bot_id: i64) -> ServiceResult<MultiBotView> {
        let record = {
            let mut conn = self.services.store().conn().await?;
            conn.multi_bots().get(bot_id).await?
        }
        .ok_or(ServiceError::NotFound("дополнительный бот"))?;
        let live = self.services.extra_runtime(bot_id).map(|rt| rt.state());
        Ok(view(record, live))
    }

    pub async fn add(
        &self,
        name: &str,
        raw_token: &str,
        admin: AdminId,
    ) -> ServiceResult<MultiBotView> {
        let name = clean_name(name)?;
        let (bot_id, token) = valid_token(raw_token).ok_or_else(|| {
            ServiceError::rejected(
                "multi_bots.token",
                "Токен выглядит как 123456789:AAH… — скопируйте его из @BotFather целиком",
            )
        })?;
        if self.services.primary_bot_id() == Some(bot_id) {
            return Err(ServiceError::rejected(
                "multi_bots.primary",
                "Этот бот уже подключён как основной",
            ));
        }
        if self.services.secrets().is_none() {
            return Err(ServiceError::NoSecretKey);
        }
        let mut tx = self.services.store().begin().await?;
        self.services
            .stats_bot()
            .refuse_token(&mut tx, bot_id)
            .await?;
        if !tx.multi_bots().insert(bot_id, &name, admin).await? {
            return Err(ServiceError::rejected(
                "multi_bots.exists",
                "Этот бот уже добавлен",
            ));
        }
        write_secret(
            &mut tx,
            self.services.secrets(),
            &secret_key(bot_id),
            Some(&token),
            Some(admin),
        )
        .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "multi_bot.created",
                "multi_bot",
                Some(bot_id),
                serde_json::json!({ "name": name }),
            ))
            .await?;
        tx.commit().await?;
        self.changed().await?;
        self.get(bot_id).await
    }

    pub async fn set_enabled(
        &self,
        bot_id: i64,
        enabled: bool,
        admin: AdminId,
    ) -> ServiceResult<MultiBotView> {
        let mut tx = self.services.store().begin().await?;
        let (name, was) = tx
            .multi_bots()
            .lock(bot_id)
            .await?
            .ok_or(ServiceError::NotFound("дополнительный бот"))?;
        if was != enabled {
            tx.multi_bots().set_enabled(bot_id, enabled, admin).await?;
            tx.audit()
                .record(&Actor::Admin(admin).audit(
                    if enabled {
                        "multi_bot.enabled"
                    } else {
                        "multi_bot.disabled"
                    },
                    "multi_bot",
                    Some(bot_id),
                    serde_json::json!({ "name": name }),
                ))
                .await?;
        }
        tx.commit().await?;
        self.changed().await?;
        self.get(bot_id).await
    }

    pub async fn remove(&self, bot_id: i64, admin: AdminId) -> ServiceResult<()> {
        let mut tx = self.services.store().begin().await?;
        let (name, _) = tx
            .multi_bots()
            .lock(bot_id)
            .await?
            .ok_or(ServiceError::NotFound("дополнительный бот"))?;
        let owed = tx.multi_bots().obligations(bot_id).await?;
        if owed.invoices > 0 {
            return Err(ServiceError::rejected(
                "multi_bots.invoices_open",
                "Удалить бота пока нельзя: клиенты ещё могут оплатить звёздами счета, которые он выставил. Выключите бота и удалите его, когда счета истекут",
            ));
        }
        if owed.star_events > 0 {
            return Err(ServiceError::rejected(
                "multi_bots.stars_pending",
                "Удалить бота пока нельзя: через него прошли оплаты звёздами, которые ещё не проведены или ждут разбора. Разберите их в «Деньги → Оплаты звёздами на разборе», затем удалите бота",
            ));
        }
        tx.multi_bots().delete(bot_id).await?;
        write_secret(
            &mut tx,
            self.services.secrets(),
            &secret_key(bot_id),
            None,
            Some(admin),
        )
        .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "multi_bot.deleted",
                "multi_bot",
                Some(bot_id),
                serde_json::json!({ "name": name }),
            ))
            .await?;
        tx.commit().await?;
        self.changed().await
    }

    pub async fn take_over(&self, bot_id: i64, admin: AdminId) -> ServiceResult<MultiBotView> {
        let runtime = self.services.extra_runtime(bot_id).ok_or_else(|| {
            ServiceError::rejected(
                "multi_bots.not_running",
                "Этот бот сейчас не запущен на этом сервере",
            )
        })?;
        let BotState::Failed {
            problem: crate::BotProblem::Webhook,
            detail,
            ..
        } = runtime.state()
        else {
            return Err(ServiceError::rejected(
                "multi_bots.takeover_not_needed",
                "Бот не подключён к другому сайту, забирать нечего",
            ));
        };
        let mut conn = self.services.store().conn().await?;
        conn.audit()
            .record(&Actor::Admin(admin).audit(
                "multi_bot.taken_over",
                "multi_bot",
                Some(bot_id),
                serde_json::json!({ "from": detail }),
            ))
            .await?;
        drop(conn);
        runtime.request_takeover();
        self.get(bot_id).await
    }

    async fn changed(&self) -> ServiceResult<()> {
        self.refresh().await?;
        self.services.extra_bots_changed().notify_waiters();
        self.drop_foreign_marks().await;
        Ok(())
    }

    pub async fn drop_foreign_marks(&self) {
        let primary = self.services.primary_bot_id();
        let extra = self.enabled_ids();
        if primary.is_none() && extra.is_empty() {
            return;
        }
        let dropped = async {
            let mut conn = self.services.store().conn().await?;
            conn.clients().drop_foreign_bot_marks(primary, &extra).await
        };
        match dropped.await {
            Ok(0) => {}
            Ok(clients) => tracing::info!(
                clients,
                bot = primary,
                "сняты отметки «клиент закрыл бота»: они не от подключённых ботов"
            ),
            Err(err) => {
                tracing::warn!(error = %err, "отметки «клиент закрыл бота» от прежнего бота не сняты");
            }
        }
    }

    pub async fn refresh(&self) -> ServiceResult<()> {
        let mut conn = self.services.store().conn().await?;
        let ids = conn.multi_bots().enabled_ids().await?;
        let mut bots = Vec::with_capacity(ids.len());
        for bot_id in ids {
            let token = match read_secret(&mut conn, self.services.secrets(), &secret_key(bot_id))
                .await
            {
                Ok(token) => token.filter(|token| token_bot_id(token) == Some(bot_id)),
                Err(err) => {
                    tracing::warn!(bot_id, error = %err, "токен дополнительного бота не прочитан");
                    None
                }
            };
            match token {
                Some(token) => bots.push(ExtraBot { bot_id, token }),
                None => {
                    conn.multi_bots()
                        .set_status(
                            bot_id,
                            &serde_json::json!({ "state": "no_token" }),
                            None,
                            None,
                        )
                        .await?;
                }
            }
        }
        self.services.set_extra_bots(bots);
        Ok(())
    }

    pub async fn set_status(&self, bot_id: i64, state: &BotState) -> ServiceResult<()> {
        let (username, detail) = match state {
            BotState::Running { username, .. } => (username.as_deref(), None),
            BotState::Failed { detail, .. } => (None, detail.as_deref()),
            _ => (None, None),
        };
        let status =
            serde_json::to_value(state).map_err(|err| ServiceError::Internal(err.to_string()))?;
        let mut conn = self.services.store().conn().await?;
        conn.multi_bots()
            .set_status(bot_id, &status, username, detail)
            .await?;
        Ok(())
    }

    pub async fn token_any(&self, bot_id: i64) -> ServiceResult<Option<String>> {
        if let Some(token) = self.services.extra_token(bot_id) {
            return Ok(Some(token));
        }
        let mut conn = self.services.store().conn().await?;
        Ok(
            read_secret(&mut conn, self.services.secrets(), &secret_key(bot_id))
                .await?
                .filter(|token| token_bot_id(token) == Some(bot_id)),
        )
    }

    pub async fn token_of(&self, bot_id: Option<i64>) -> ServiceResult<Option<String>> {
        match bot_id {
            Some(bot_id) if self.services.primary_bot_id() != Some(bot_id) => {
                self.token_any(bot_id).await
            }
            _ => Ok(self.services.primary_bot_token()),
        }
    }

    pub async fn invoice_bot(&self, payment: PaymentId) -> ServiceResult<Option<i64>> {
        let bot = {
            let mut conn = self.services.store().conn().await?;
            conn.multi_bots().payment_bot(payment).await?
        };
        Ok(bot.filter(|id| Some(*id) != self.services.primary_bot_id()))
    }

    pub async fn stars_token(&self, payment: PaymentId) -> ServiceResult<Option<String>> {
        let Some(bot_id) = self.invoice_bot(payment).await? else {
            return Ok(None);
        };
        self.token_any(bot_id).await?.map(Some).ok_or_else(|| {
            ServiceError::rejected(
                "stars.bot_gone",
                "Бот, который принял эту оплату звёздами, удалён из панели: вернуть звёзды отсюда нельзя",
            )
        })
    }

    pub async fn seen(&self, client: ClientId) -> ServiceResult<()> {
        if !self.services.is_extra_bot() && !self.services.multi_bot_active() {
            return Ok(());
        }
        let Some(bot_id) = self.services.current_bot_id() else {
            return Ok(());
        };
        let mut conn = self.services.store().conn().await?;
        conn.multi_bots().seen(client, bot_id).await?;
        Ok(())
    }

    pub async fn choose(&self, client: ClientId) -> ServiceResult<Option<BotChoice>> {
        if !self.services.multi_bot_active() {
            return Ok(self.primary_choice());
        }
        let rows = {
            let mut conn = self.services.store().conn().await?;
            conn.multi_bots().of_client(client).await?
        };
        let primary = self.primary_choice();
        let primary_id = primary.as_ref().and_then(|p| p.bot_id);
        for row in rows.iter().filter(|row| !row.unreachable) {
            if Some(row.bot_id) == primary_id {
                return Ok(primary);
            }
            if let Some(token) = self.services.extra_token(row.bot_id) {
                return Ok(Some(BotChoice {
                    bot_id: Some(row.bot_id),
                    token,
                    extra: true,
                }));
            }
        }
        let primary_closed = rows
            .iter()
            .any(|row| Some(row.bot_id) == primary_id && row.unreachable);
        Ok(primary.filter(|_| !primary_closed))
    }

    pub async fn targets(&self, client: ClientId) -> ServiceResult<Vec<BotChoice>> {
        let primary = self.primary_choice();
        if !self.services.multi_bot_active() {
            return Ok(primary.into_iter().collect());
        }
        let rows = {
            let mut conn = self.services.store().conn().await?;
            conn.multi_bots().of_client(client).await?
        };
        let primary_id = primary.as_ref().and_then(|p| p.bot_id);
        let mut out = Vec::new();
        if let Some(primary) = primary
            && !rows
                .iter()
                .any(|row| Some(row.bot_id) == primary_id && row.unreachable)
        {
            out.push(primary);
        }
        for row in rows.iter().filter(|row| !row.unreachable) {
            if Some(row.bot_id) == primary_id {
                continue;
            }
            if let Some(token) = self.services.extra_token(row.bot_id) {
                out.push(BotChoice {
                    bot_id: Some(row.bot_id),
                    token,
                    extra: true,
                });
            }
        }
        Ok(out)
    }

    pub async fn mark(
        &self,
        client: ClientId,
        bot_id: i64,
        unreachable: bool,
    ) -> ServiceResult<()> {
        if !self.services.multi_bot_active() && self.services.primary_bot_id() == Some(bot_id) {
            return Ok(());
        }
        let mut conn = self.services.store().conn().await?;
        conn.multi_bots().mark(client, bot_id, unreachable).await?;
        Ok(())
    }

    pub async fn unreachable(&self, client: ClientId, bot_id: Option<i64>) -> ServiceResult<bool> {
        let primary = self.services.primary_bot_id();
        let extra = self.enabled_ids();
        if extra.is_empty() {
            if bot_id.is_some() && bot_id != primary {
                return Ok(primary.is_some());
            }
            let mut conn = self.services.store().conn().await?;
            conn.clients().mark_bot_unreachable(client, primary).await?;
            return Ok(false);
        }
        let mut tx = self.services.store().begin().await?;
        if let Some(bot_id) = bot_id {
            tx.multi_bots().mark(client, bot_id, true).await?;
        }
        let rows = tx.multi_bots().of_client(client).await?;
        let open = reachable(&rows, primary, &extra);
        if !open {
            tx.clients().mark_bot_unreachable(client, primary).await?;
        }
        tx.commit().await?;
        Ok(open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn токен_разбирается_и_даёт_номер_бота() {
        let token = "123456789:abcdefghijklmnopqrstuvwxyzABCDEFGH";
        assert_eq!(
            valid_token(&format!("  {token} ")),
            Some((123_456_789, token.to_string()))
        );
        for bad in [
            "",
            "abc:defghijklmnopqrstuvwxyz",
            "123:short",
            "-1:abcdefghijklmnopqrstuvwxyz",
            "0:abcdefghijklmnopqrstuvwxyz",
            "123:bad token value with spaces",
            "1234567890123456789:abcdefghijklmnopqrstuvwxyz",
        ] {
            assert_eq!(valid_token(bad), None, "{bad}");
        }
    }

    #[test]
    fn название_бота_чистится_и_ограничено() {
        assert_eq!(clean_name("  Резерв   бот ").unwrap(), "Резерв бот");
        assert!(clean_name("   ").is_err());
        assert!(clean_name(&"я".repeat(61)).is_err());
        assert_eq!(clean_name(&"я".repeat(60)).unwrap().chars().count(), 60);
    }

    #[test]
    fn клиент_достижим_пока_открыт_хоть_один_бот() {
        let row = |bot_id, unreachable| ClientBot {
            bot_id,
            unreachable,
        };
        assert!(reachable(&[], Some(1), &[]));
        assert!(!reachable(&[], None, &[]));
        assert!(!reachable(&[row(1, true)], Some(1), &[2]));
        assert!(reachable(&[row(1, true), row(2, false)], Some(1), &[2]));
        assert!(!reachable(&[row(1, true), row(2, false)], Some(1), &[]));
        assert!(reachable(&[row(2, true)], Some(1), &[2]));
    }
}
