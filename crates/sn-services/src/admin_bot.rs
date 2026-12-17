use crate::Actor;
use crate::admin::PaymentFilter;
use crate::admin_link::LinkConfirm;
use crate::alerts::digest::bought_text;
use crate::auth::token_hash;
use crate::bot_webhook::{host_of, https_base};
use crate::clients::method_title;
use crate::email_change::masked_email;
use crate::error::{ServiceError, ServiceResult};
use crate::login::random_hex;
use crate::services::Services;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::{AdminPrincipal, Permission};
use sn_domain::client::TelegramProfile;
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::money::{Amount, Money};
use sn_domain::order::OrderStatus;
use sn_domain::paging::{Page, PageRequest};
use sn_domain::payment::PaymentStatus;
use sn_domain::settings::keys;
use sn_modules::catalog::start_param::ADMIN_LINK_PREFIX;
use sn_store::{ClientPerson, Db, Tx};

pub const START_PREFIX: &str = ADMIN_LINK_PREFIX;
pub const LINK_TTL_MINUTES: i64 = 10;
pub const OFF: &str = "admin_bot.off";
pub const EXPIRED: &str = "admin_bot.expired";
pub const TAKEN: &str = "admin_bot.taken";
pub const ALREADY_LINKED: &str = "admin_bot.already_linked";
pub const UNAVAILABLE: &str = "admin_bot.unavailable";
pub const LINKED_AUDIT: &str = "admin.bot_linked";
pub const UNLINKED_AUDIT: &str = "admin.bot_unlinked";
pub const SETTINGS_AUDIT: &str = "settings.bot_admin";

const NAME_MAX: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct LinkedTelegram {
    pub telegram_id: i64,
    pub name: String,
    pub username: Option<String>,
    pub linked_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdminBotState {
    pub enabled: bool,
    pub bot: Option<String>,
    pub linked: Option<LinkedTelegram>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdminBotStart {
    pub link: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AdminBotSettings {
    pub enabled: bool,
    pub linked: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct AdminBotUpdate {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminBotPrompt {
    Ask { account: String, site: String },
    Linked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoneyToday {
    pub revenue: Money,
    pub payments: i64,
    pub yesterday_same_time: Money,
    pub new_clients_paid: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdminBotSummary {
    pub money: Option<MoneyToday>,
    pub new_clients: i64,
    pub support_waiting: Option<i64>,
    pub active_paid: i64,
    pub trials: i64,
    pub expiring_soon: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdminBotPayment {
    pub client_id: ClientId,
    pub person: Option<ClientPerson>,
    pub amount: Amount,
    pub status: PaymentStatus,
    pub in_review: bool,
    pub at: DateTime<Utc>,
    pub bought_html: Option<String>,
    pub method: String,
}

#[derive(sqlx::FromRow)]
struct LinkRow {
    admin_id: i64,
    email: String,
}

fn off() -> ServiceError {
    ServiceError::rejected(
        OFF,
        "«Админка в боте» выключена. Включить её можно в «Настройки → Бот».",
    )
}

fn expired() -> ServiceError {
    ServiceError::rejected(
        EXPIRED,
        "Ссылка для привязки устарела или уже использована. Откройте в админке «Безопасность» и получите новую.",
    )
}

fn taken() -> ServiceError {
    ServiceError::rejected(
        TAKEN,
        "Этот Telegram уже привязан к другому администратору. Сначала отвяжите его там.",
    )
}

fn already_linked() -> ServiceError {
    ServiceError::rejected(
        ALREADY_LINKED,
        "К вашему доступу уже привязан Telegram. Сначала отвяжите его.",
    )
}

fn unavailable() -> ServiceError {
    ServiceError::rejected(
        UNAVAILABLE,
        "Бот не подключён. Проверьте его в «Настройки → Бот».",
    )
}

fn link_code(raw: &str) -> Option<String> {
    let code = raw.trim();
    let code = code.strip_prefix(START_PREFIX).unwrap_or(code);
    (code.len() == 32 && code.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| code.to_ascii_lowercase())
}

fn full_name(profile: &TelegramProfile) -> String {
    [profile.first_name.as_deref(), profile.last_name.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(NAME_MAX)
        .collect()
}

async fn open_link(
    db: &mut impl Db,
    code: &str,
    now: DateTime<Utc>,
    lock: &str,
) -> ServiceResult<Option<LinkRow>> {
    let Some(code) = link_code(code) else {
        return Ok(None);
    };
    Ok(sqlx::query_as(&format!(
        "SELECT l.admin_id, a.email FROM admin_bot_links l \
         JOIN admins a ON a.id = l.admin_id AND a.disabled_at IS NULL AND NOT a.must_change_password \
         JOIN admin_sessions s ON s.id = l.session_id AND s.admin_id = l.admin_id \
              AND s.revoked_at IS NULL AND s.expires_at > $2 \
         WHERE l.code_hash = $1 AND l.expires_at > $2 {lock}"
    ))
    .bind(token_hash(&code))
    .bind(now)
    .fetch_optional(db.conn())
    .await?)
}

async fn linked(db: &mut impl Db, admin: AdminId) -> ServiceResult<Option<LinkedTelegram>> {
    Ok(sqlx::query_as(
        "SELECT telegram_id, name, username, linked_at FROM admin_bot_accounts WHERE admin_id = $1",
    )
    .bind(admin.0)
    .fetch_optional(db.conn())
    .await?)
}

async fn holder(db: &mut impl Db, telegram_id: i64) -> ServiceResult<Option<i64>> {
    Ok(
        sqlx::query_scalar("SELECT admin_id FROM admin_bot_accounts WHERE telegram_id = $1")
            .bind(telegram_id)
            .fetch_optional(db.conn())
            .await?,
    )
}

pub(crate) async fn forget(tx: &mut Tx, admin: AdminId, by: AdminId) -> ServiceResult<bool> {
    sqlx::query("DELETE FROM admin_bot_links WHERE admin_id = $1")
        .bind(admin.0)
        .execute(tx.conn())
        .await?;
    let removed: Option<i64> = sqlx::query_scalar(
        "DELETE FROM admin_bot_accounts WHERE admin_id = $1 RETURNING telegram_id",
    )
    .bind(admin.0)
    .fetch_optional(tx.conn())
    .await?;
    let Some(telegram_id) = removed else {
        return Ok(false);
    };
    tx.audit()
        .record(&Actor::Admin(by).audit(
            UNLINKED_AUDIT,
            "admin",
            Some(admin.0),
            serde_json::json!({ "telegram_id": telegram_id }),
        ))
        .await?;
    Ok(true)
}

pub struct AdminBotOps<'a> {
    services: &'a Services,
}

impl<'a> AdminBotOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        AdminBotOps { services }
    }

    pub fn active(&self) -> bool {
        self.services.settings().bot_admin && !self.services.is_extra_bot()
    }

    pub async fn settings(&self) -> ServiceResult<AdminBotSettings> {
        let mut conn = self.services.store().conn().await?;
        let linked = sqlx::query_scalar(
            "SELECT count(*) FROM admin_bot_accounts b JOIN admins a ON a.id = b.admin_id AND a.disabled_at IS NULL",
        )
        .fetch_one(conn.conn())
        .await?;
        Ok(AdminBotSettings {
            enabled: self.services.settings().bot_admin,
            linked,
        })
    }

    pub async fn update(
        &self,
        update: &AdminBotUpdate,
        admin: AdminId,
    ) -> ServiceResult<AdminBotSettings> {
        if self.services.settings().bot_admin == update.enabled {
            return self.settings().await;
        }
        let mut tx = self.services.store().begin().await?;
        tx.settings()
            .set_as(keys::BOT_ADMIN, &update.enabled, Some(admin))
            .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                SETTINGS_AUDIT,
                "settings",
                None,
                serde_json::json!({ "enabled": update.enabled }),
            ))
            .await?;
        tx.commit().await?;
        self.services.reload().await?;
        self.services.notify_settings_changed().await?;
        self.settings().await
    }

    async fn bot(&self, db: &mut impl Db) -> ServiceResult<Option<String>> {
        if self.services.primary_bot_token().is_none() {
            return Ok(None);
        }
        Ok(db
            .settings()
            .get_as::<String>(keys::BOT_USERNAME)
            .await?
            .map(|name| name.trim().trim_start_matches('@').to_string())
            .filter(|name| !name.is_empty()))
    }

    pub async fn state(&self, admin: AdminId) -> ServiceResult<AdminBotState> {
        let mut conn = self.services.store().conn().await?;
        Ok(AdminBotState {
            enabled: self.services.settings().bot_admin,
            bot: self.bot(&mut conn).await?,
            linked: linked(&mut conn, admin).await?,
        })
    }

    pub async fn start(
        &self,
        actor: &AdminPrincipal,
        confirm: &LinkConfirm,
    ) -> ServiceResult<AdminBotStart> {
        if actor.api_key.is_some() {
            return Err(ServiceError::Forbidden);
        }
        if !self.services.settings().bot_admin {
            return Err(off());
        }
        let bot = {
            let mut conn = self.services.store().conn().await?;
            if linked(&mut conn, actor.admin_id).await?.is_some() {
                return Err(already_linked());
            }
            self.bot(&mut conn).await?.ok_or_else(unavailable)?
        };
        self.services
            .auth()
            .confirm_admin(actor.admin_id, &confirm.password, confirm.code.as_deref())
            .await?;
        let code = random_hex(16);
        let now = self.services.now();
        let expires_at = now + Duration::minutes(LINK_TTL_MINUTES);
        let mut conn = self.services.store().conn().await?;
        sqlx::query(
            "INSERT INTO admin_bot_links (admin_id, session_id, code_hash, created_at, expires_at) \
             VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (admin_id) DO UPDATE SET session_id = EXCLUDED.session_id, \
                 code_hash = EXCLUDED.code_hash, created_at = EXCLUDED.created_at, \
                 expires_at = EXCLUDED.expires_at",
        )
        .bind(actor.admin_id.0)
        .bind(actor.session_id)
        .bind(token_hash(&code))
        .bind(now)
        .bind(expires_at)
        .execute(conn.conn())
        .await?;
        Ok(AdminBotStart {
            link: format!("https://t.me/{bot}?start={START_PREFIX}{code}"),
            expires_at,
        })
    }

    pub async fn unlink(&self, admin: AdminId) -> ServiceResult<AdminBotState> {
        let mut tx = self.services.store().begin().await?;
        forget(&mut tx, admin, admin).await?;
        tx.commit().await?;
        self.state(admin).await
    }

    fn check_open(&self) -> ServiceResult<()> {
        if self.active() {
            Ok(())
        } else {
            Err(expired())
        }
    }

    pub async fn prompt(
        &self,
        code: &str,
        profile: &TelegramProfile,
    ) -> ServiceResult<AdminBotPrompt> {
        self.check_open()?;
        let mut conn = self.services.store().conn().await?;
        let row = open_link(&mut conn, code, self.services.now(), "")
            .await?
            .ok_or_else(expired)?;
        match holder(&mut conn, profile.id).await? {
            Some(admin) if admin == row.admin_id => return Ok(AdminBotPrompt::Linked),
            Some(_) => return Err(taken()),
            None => {}
        }
        let settings = self.services.settings();
        Ok(AdminBotPrompt::Ask {
            account: masked_email(&row.email),
            site: settings
                .public_url
                .as_deref()
                .and_then(host_of)
                .unwrap_or_else(|| settings.brand_name.clone()),
        })
    }

    pub async fn confirm(&self, code: &str, profile: &TelegramProfile) -> ServiceResult<()> {
        self.check_open()?;
        let mut tx = self.services.store().begin().await?;
        let now = self.services.now();
        let admin = open_link(&mut tx, code, now, "")
            .await?
            .map(|row| AdminId(row.admin_id))
            .ok_or_else(expired)?;
        sqlx::query("SELECT 1 FROM admins WHERE id = $1 FOR UPDATE")
            .bind(admin.0)
            .execute(tx.conn())
            .await?;
        open_link(&mut tx, code, now, "FOR UPDATE OF l")
            .await?
            .ok_or_else(expired)?;
        let before = holder(&mut tx, profile.id).await?;
        if before.is_some_and(|id| id != admin.0) {
            return Err(taken());
        }
        if before.is_none() && linked(&mut tx, admin).await?.is_some() {
            return Err(already_linked());
        }
        sqlx::query("DELETE FROM admin_bot_links WHERE admin_id = $1")
            .bind(admin.0)
            .execute(tx.conn())
            .await?;
        let added = sqlx::query(
            "INSERT INTO admin_bot_accounts (admin_id, telegram_id, name, username, linked_at) \
             VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
        )
        .bind(admin.0)
        .bind(profile.id)
        .bind(full_name(profile))
        .bind(&profile.username)
        .bind(now)
        .execute(tx.conn())
        .await?
        .rows_affected();
        if added == 0 {
            if holder(&mut tx, profile.id).await? == Some(admin.0) {
                tx.commit().await?;
                return Ok(());
            }
            return Err(taken());
        }
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                LINKED_AUDIT,
                "admin",
                Some(admin.0),
                serde_json::json!({
                    "telegram_id": profile.id,
                    "username": profile.username,
                }),
            ))
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn reject(&self, code: &str) -> ServiceResult<()> {
        self.check_open()?;
        let code = link_code(code).ok_or_else(expired)?;
        let mut conn = self.services.store().conn().await?;
        sqlx::query("DELETE FROM admin_bot_links WHERE code_hash = $1")
            .bind(token_hash(&code))
            .execute(conn.conn())
            .await?;
        Ok(())
    }

    pub async fn principal(&self, telegram_id: i64) -> ServiceResult<Option<AdminPrincipal>> {
        if !self.active() {
            return Ok(None);
        }
        let mut conn = self.services.store().conn().await?;
        let Some(id) = holder(&mut conn, telegram_id).await? else {
            return Ok(None);
        };
        let admin = conn.admins().get(AdminId(id)).await?;
        if admin.disabled_at.is_some() || admin.must_change_password {
            return Ok(None);
        }
        Ok(Some(AdminPrincipal {
            admin_id: admin.id,
            role: admin.role,
            permissions: admin.permissions,
            session_id: 0,
            api_key: None,
            utm_links: admin.utm_links,
            utm_sums: admin.utm_sums,
            utm_sources: admin.utm_sources,
            module_pages: admin.module_pages,
        }))
    }

    pub async fn shown_to(&self, client: ClientId) -> ServiceResult<bool> {
        if !self.active() {
            return Ok(false);
        }
        let mut conn = self.services.store().conn().await?;
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM client_identities i \
             JOIN admin_bot_accounts b ON b.telegram_id::text = i.value \
             JOIN admins a ON a.id = b.admin_id AND a.disabled_at IS NULL AND NOT a.must_change_password \
             WHERE i.client_id = $1 AND i.kind = 'telegram')",
        )
        .bind(client.0)
        .fetch_one(conn.conn())
        .await?)
    }

    pub fn page(&self, path: &str) -> Option<String> {
        https_base(self.services.settings().public_url.as_deref())
            .map(|base| format!("{base}{path}"))
    }

    pub async fn summary(&self, admin: &AdminPrincipal) -> ServiceResult<AdminBotSummary> {
        if !admin.can(Permission::ClientsRead) {
            return Err(ServiceError::Forbidden);
        }
        let settings = self.services.settings();
        let currency = settings.currency;
        let stats = {
            let mut conn = self.services.store().conn().await?;
            conn.subscriptions()
                .dashboard_in(self.services.now(), currency, settings.remna_offset())
                .await?
        };
        let support_waiting = if admin.can(Permission::Support) {
            Some(self.services.admin().support_waiting().await?)
        } else {
            None
        };
        Ok(AdminBotSummary {
            money: admin.can(Permission::Money).then(|| MoneyToday {
                revenue: Money::new(stats.revenue_today_minor, currency),
                payments: stats.payments_today,
                yesterday_same_time: Money::new(stats.revenue_yesterday_same_time_minor, currency),
                new_clients_paid: stats.new_clients_paid_today,
            }),
            new_clients: stats.new_clients_today,
            support_waiting,
            active_paid: stats.active_paid,
            trials: stats.trials,
            expiring_soon: stats.expiring_soon,
        })
    }
    pub async fn payments(
        &self,
        admin: &AdminPrincipal,
        client: Option<ClientId>,
        page: PageRequest,
    ) -> ServiceResult<Page<AdminBotPayment>> {
        if !admin.can(Permission::Money) {
            return Err(ServiceError::Forbidden);
        }
        let filter = PaymentFilter {
            client_id: client,
            ..PaymentFilter::default()
        };
        let list = self.services.admin().payments_view(&filter, page).await?;
        let currency = self.services.settings().currency;
        Ok(Page {
            next: list.next,
            items: list
                .items
                .into_iter()
                .map(|item| AdminBotPayment {
                    client_id: item.payment.client_id,
                    amount: item.payment.amount,
                    status: item.payment.status,
                    in_review: item
                        .order
                        .as_ref()
                        .is_some_and(|order| order.status == OrderStatus::Review),
                    at: item.payment.paid_at.unwrap_or(item.payment.created_at),
                    bought_html: item.order.as_ref().map(bought_text),
                    method: method_title(self.services.payments(), currency, &item.payment),
                    person: item.client,
                })
                .collect(),
        })
    }
}
