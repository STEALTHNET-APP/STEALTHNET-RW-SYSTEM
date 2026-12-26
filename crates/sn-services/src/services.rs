use crate::admin::AdminOps;
use crate::auth::Auth;
use crate::autorenew::AutoRenew;
use crate::bot_runtime::BotRuntime;
use crate::checkout::Checkout;
use crate::clients::ClientOps;
use crate::clock::Clock;
use crate::error::{ServiceError, ServiceResult};
use crate::events::EventDispatcher;
use crate::fulfillment::Fulfillment;
use crate::inbox::PaymentInbox;
use crate::infra::InfraOps;
use crate::limits::RateLimits;
use crate::remna_sync::RemnaSync;
use crate::server_clock::{ServerClock, ServerClockOps};
use crate::settings::{self, SettingsOps};
use crate::stars_review::StarsReview;
use crate::subscriptions::SubscriptionOps;
use crate::support::SupportOps;
use crate::tariffs::TariffAdmin;
use chrono::{DateTime, Utc};
use sn_domain::client::Locale;
use sn_domain::settings::CoreSettings;
use sn_modules::{BotSender, ModuleContext, ModuleRegistry};
use sn_payments::ProviderRegistry;
use sn_remnawave::{GuardedRemnawave, RemnaConfig, RemnawaveApi, RemnawaveClient};
use sn_store::{Db, SecretBox, Store};
use std::sync::{Arc, RwLock};
use uuid::Uuid;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemnaConnection {
    pub url: String,
    pub token: String,
    pub cookie: Option<String>,
    pub api_key: Option<String>,
    pub webhook_secret: Option<String>,
}

impl RemnaConnection {
    pub fn client_config(&self) -> RemnaConfig {
        let mut config = RemnaConfig::new(&self.url, &self.token);
        config.cookie = self.cookie.clone();
        config.api_key = self.api_key.clone();
        config
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvFallbacks {
    pub public_url: Option<String>,
    pub remna: Option<RemnaConnection>,
    pub bot_token: Option<String>,
    pub telegram_api: Option<String>,
    pub ext_modules_loopback: bool,
    pub proxy: Option<sn_egress::EnvProxy>,
    pub webhooks_loopback: bool,
}

pub struct ServiceDeps {
    pub store: Store,
    pub payments: Arc<ProviderRegistry>,
    pub modules: Arc<ModuleRegistry>,
    pub secrets: Option<SecretBox>,
    pub clock: Arc<dyn Clock>,
    pub env: EnvFallbacks,
}

struct Runtime {
    settings: Arc<CoreSettings>,
    landing_style: Option<Arc<crate::own_css::StyleFile>>,
    miniapp_style: Option<Arc<crate::own_css::StyleFile>>,
    cabinet_style: Option<Arc<crate::own_css::StyleFile>>,
    remna: Option<Arc<dyn RemnawaveApi>>,
    remna_webhook_secret: Option<String>,
    bot_token: Option<String>,
    bot_webhook: Option<crate::bot_webhook::WebhookKeys>,
    updates: Option<Arc<crate::updates::UpdateConfig>>,
    backup_env: Option<Arc<crate::backups::BackupEnv>>,
    bot_content: Arc<crate::bot_content::BotContent>,
    bot_content_en: Arc<crate::bot_content::BotContent>,
    screens: Arc<crate::bot_screens::ScreensLive>,
    bot_sender: Option<Arc<dyn BotSender>>,
    oauth_endpoints: Arc<crate::oauth::OauthEndpoints>,
    captcha_endpoints: Arc<sn_modules::catalog::antibot::captcha::Endpoints>,
    finance_endpoints: Arc<sn_modules::catalog::server_finance::Endpoints>,
    ip_book_source: Arc<crate::ip_book::Source>,
    agent_dir: Option<std::path::PathBuf>,
    media_dir: Option<std::path::PathBuf>,
}

pub struct ExtraBot {
    pub bot_id: i64,
    pub token: String,
}

impl std::fmt::Debug for ExtraBot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExtraBot")
            .field("bot_id", &self.bot_id)
            .finish_non_exhaustive()
    }
}

struct BotScope {
    bot_id: i64,
    token: String,
    runtime: Arc<BotRuntime>,
}

struct Inner {
    store: Store,
    payments: Arc<ProviderRegistry>,
    modules: Arc<ModuleRegistry>,
    secrets: Option<SecretBox>,
    clock: Arc<dyn Clock>,
    env: EnvFallbacks,
    instance: Uuid,
    runtime: RwLock<Runtime>,
    bot: BotRuntime,
    bot_updates: tokio::sync::Notify,
    extra_bots: RwLock<Arc<Vec<ExtraBot>>>,
    extra_bots_changed: tokio::sync::Notify,
    stats_bot_changed: tokio::sync::Notify,
    extra_runtimes: std::sync::Mutex<std::collections::HashMap<i64, Arc<BotRuntime>>>,
    flood: crate::bot_flood::FloodGate,
    sieve: crate::bot_flood::Sieve,
    pause: crate::pause::PauseGate,
    backups: crate::backups::Runtime,
    squad_countries: crate::squad_countries::SquadCountries,
    egress: sn_egress::Egress,
    captcha_http: sn_egress::Http,
    finance_http: sn_egress::Http,
    ip_book_http: sn_egress::Http,
    ip_book: crate::ip_book::Shelf,
    server_clock: Arc<ServerClock>,
    support_live: crate::support::live::SupportLive,
    own_site: crate::own_site::SiteCache,
    trial_gate: crate::app_api::TrialGate,
    free_gate: crate::app_api::FreeGate,
    page_gate: crate::app_api::PageGate,
    delete_gate: crate::app_api::DeleteGate,
    relay_log: crate::ext_modules::relay::RelayLog,
    status_shelf: crate::ext_modules::status::StatusShelf,
}

#[derive(Clone)]
pub struct Services {
    inner: Arc<Inner>,
    scope: Option<Arc<BotScope>>,
}

impl Services {
    pub fn new(deps: ServiceDeps) -> Self {
        let runtime = Runtime {
            settings: Arc::new(CoreSettings {
                public_url: deps.env.public_url.clone(),
                ..CoreSettings::default()
            }),
            landing_style: None,
            miniapp_style: None,
            cabinet_style: None,
            remna: None,
            remna_webhook_secret: deps
                .env
                .remna
                .as_ref()
                .and_then(|r| r.webhook_secret.clone()),
            bot_token: deps.env.bot_token.clone(),
            bot_webhook: None,
            updates: None,
            backup_env: None,
            bot_content: Arc::default(),
            bot_content_en: Arc::new(
                crate::bot_content::BotContent::default().in_locale(Locale::En),
            ),
            screens: Arc::default(),
            bot_sender: None,
            oauth_endpoints: Arc::default(),
            captcha_endpoints: Arc::default(),
            finance_endpoints: Arc::default(),
            ip_book_source: Arc::default(),
            agent_dir: None,
            media_dir: None,
        };
        let egress = sn_egress::Egress::new();
        let captcha_http = sn_modules::catalog::antibot::captcha::client().bound(&egress);
        let finance_http = sn_modules::catalog::server_finance::client().bound(&egress);
        let ip_book_http = crate::ip_book::client().bound(&egress);
        let server_clock = Arc::new(ServerClock::new(deps.clock.clone()));
        Services {
            scope: None,
            inner: Arc::new(Inner {
                store: deps.store,
                payments: deps.payments,
                modules: deps.modules,
                secrets: deps.secrets,
                clock: deps.clock,
                env: deps.env,
                instance: Uuid::new_v4(),
                runtime: RwLock::new(runtime),
                bot: BotRuntime::default(),
                bot_updates: tokio::sync::Notify::new(),
                extra_bots: RwLock::new(Arc::new(Vec::new())),
                extra_bots_changed: tokio::sync::Notify::new(),
                stats_bot_changed: tokio::sync::Notify::new(),
                extra_runtimes: std::sync::Mutex::new(std::collections::HashMap::new()),
                flood: crate::bot_flood::FloodGate::default(),
                sieve: crate::bot_flood::Sieve::default(),
                pause: crate::pause::PauseGate::default(),
                backups: crate::backups::Runtime::default(),
                squad_countries: crate::squad_countries::SquadCountries::default(),
                egress,
                captcha_http,
                finance_http,
                ip_book_http,
                ip_book: crate::ip_book::Shelf::default(),
                server_clock,
                support_live: crate::support::live::SupportLive::default(),
                own_site: crate::own_site::SiteCache::default(),
                trial_gate: crate::app_api::TrialGate::default(),
                free_gate: crate::app_api::FreeGate::default(),
                page_gate: crate::app_api::PageGate::default(),
                delete_gate: crate::app_api::DeleteGate::default(),
                relay_log: crate::ext_modules::relay::RelayLog::default(),
                status_shelf: crate::ext_modules::status::StatusShelf::default(),
            }),
        }
    }

    fn read<T>(&self, f: impl FnOnce(&Runtime) -> T) -> T {
        match self.inner.runtime.read() {
            Ok(guard) => f(&guard),
            Err(poisoned) => f(&poisoned.into_inner()),
        }
    }

    fn write(&self, f: impl FnOnce(&mut Runtime)) {
        match self.inner.runtime.write() {
            Ok(mut guard) => f(&mut guard),
            Err(poisoned) => f(&mut poisoned.into_inner()),
        }
    }

    pub fn store(&self) -> &Store {
        &self.inner.store
    }

    pub fn payments(&self) -> &Arc<ProviderRegistry> {
        &self.inner.payments
    }

    pub fn modules(&self) -> &Arc<ModuleRegistry> {
        &self.inner.modules
    }

    pub fn secrets(&self) -> Option<&SecretBox> {
        self.inner.secrets.as_ref()
    }

    pub fn env(&self) -> &EnvFallbacks {
        &self.inner.env
    }

    pub fn egress(&self) -> &sn_egress::Egress {
        &self.inner.egress
    }

    pub fn egress_ops(&self) -> crate::egress::EgressOps<'_> {
        crate::egress::EgressOps::new(self)
    }

    pub fn now(&self) -> DateTime<Utc> {
        self.inner.clock.now()
    }

    pub fn server_clock(&self) -> &Arc<ServerClock> {
        &self.inner.server_clock
    }

    pub fn server_clock_ops(&self) -> ServerClockOps<'_> {
        ServerClockOps::new(self)
    }

    pub fn instance_id(&self) -> Uuid {
        self.inner.instance
    }

    pub async fn notify_settings_changed(&self) -> ServiceResult<()> {
        let mut conn = self.store().conn().await?;
        sqlx::query("SELECT pg_notify($1, $2)")
            .bind(settings::SETTINGS_CHANNEL)
            .bind(self.inner.instance.to_string())
            .execute(conn.conn())
            .await?;
        Ok(())
    }

    pub fn settings(&self) -> Arc<CoreSettings> {
        self.read(|r| r.settings.clone())
    }

    pub fn replace_settings(&self, settings: CoreSettings) {
        self.inner.modules.set_currency(settings.currency);
        let landing_style = crate::own_css::StyleFile::of(&settings.landing.css);
        let miniapp_style = crate::own_css::StyleFile::of(&settings.miniapp.css);
        let cabinet_style = crate::own_css::StyleFile::of(&settings.cabinet_css);
        self.write(|r| {
            r.settings = Arc::new(settings);
            r.landing_style = landing_style;
            r.miniapp_style = miniapp_style;
            r.cabinet_style = cabinet_style;
        });
    }

    pub fn landing_style(&self) -> Option<Arc<crate::own_css::StyleFile>> {
        self.read(|r| r.landing_style.clone())
    }

    pub fn miniapp_style(&self) -> Option<Arc<crate::own_css::StyleFile>> {
        self.read(|r| r.miniapp_style.clone())
    }

    pub fn cabinet_style(&self) -> Option<Arc<crate::own_css::StyleFile>> {
        self.read(|r| r.cabinet_style.clone())
    }

    pub fn remna(&self) -> ServiceResult<Arc<dyn RemnawaveApi>> {
        self.read(|r| r.remna.clone()).ok_or_else(|| {
            ServiceError::RemnaNotConfigured("укажите адрес панели и API-токен в настройках".into())
        })
    }

    pub fn set_remna(&self, api: Option<Arc<dyn RemnawaveApi>>) {
        self.write(|r| r.remna = api);
    }

    pub fn remna_webhook_secret(&self) -> Option<String> {
        self.read(|r| r.remna_webhook_secret.clone())
    }

    pub fn set_remna_webhook_secret(&self, secret: Option<String>) {
        self.write(|r| r.remna_webhook_secret = secret);
    }

    pub fn bot_token(&self) -> Option<String> {
        match &self.scope {
            Some(scope) => Some(scope.token.clone()),
            None => self.primary_bot_token(),
        }
    }

    pub fn primary_bot_token(&self) -> Option<String> {
        self.read(|r| r.bot_token.clone())
    }

    pub fn primary_bot_id(&self) -> Option<i64> {
        self.read(|r| r.bot_token.as_deref().and_then(crate::bot_webhook::bot_id))
    }

    pub fn extra_bot_id(&self) -> Option<i64> {
        self.scope.as_ref().map(|scope| scope.bot_id)
    }

    pub fn is_extra_bot(&self) -> bool {
        self.scope.is_some()
    }

    pub fn current_bot_id(&self) -> Option<i64> {
        self.extra_bot_id().or_else(|| self.primary_bot_id())
    }

    pub fn for_extra_bot(&self, bot_id: i64, token: String, runtime: Arc<BotRuntime>) -> Services {
        Services {
            inner: self.inner.clone(),
            scope: Some(Arc::new(BotScope {
                bot_id,
                token,
                runtime,
            })),
        }
    }

    pub fn primary(&self) -> Services {
        Services {
            inner: self.inner.clone(),
            scope: None,
        }
    }

    pub fn extra_bots(&self) -> Arc<Vec<ExtraBot>> {
        match self.inner.extra_bots.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    pub fn set_extra_bots(&self, bots: Vec<ExtraBot>) {
        let bots = Arc::new(bots);
        match self.inner.extra_bots.write() {
            Ok(mut guard) => *guard = bots,
            Err(poisoned) => *poisoned.into_inner() = bots,
        }
    }

    pub fn multi_bot_active(&self) -> bool {
        !self.extra_bots().is_empty()
    }

    pub fn extra_token(&self, bot_id: i64) -> Option<String> {
        self.extra_bots()
            .iter()
            .find(|bot| bot.bot_id == bot_id)
            .map(|bot| bot.token.clone())
    }

    pub fn stats_bot_changed(&self) -> &tokio::sync::Notify {
        &self.inner.stats_bot_changed
    }

    pub fn extra_bots_changed(&self) -> &tokio::sync::Notify {
        &self.inner.extra_bots_changed
    }

    fn runtimes(
        &self,
    ) -> std::sync::MutexGuard<'_, std::collections::HashMap<i64, Arc<BotRuntime>>> {
        match self.inner.extra_runtimes.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub fn extra_runtime(&self, bot_id: i64) -> Option<Arc<BotRuntime>> {
        self.runtimes().get(&bot_id).cloned()
    }

    pub fn register_extra_runtime(&self, bot_id: i64) -> Arc<BotRuntime> {
        let runtime = Arc::new(BotRuntime::default());
        self.runtimes().insert(bot_id, runtime.clone());
        runtime
    }

    pub fn scoped_to(&self, bot: &ExtraBot) -> Services {
        let runtime = self.extra_runtime(bot.bot_id).unwrap_or_default();
        self.for_extra_bot(bot.bot_id, bot.token.clone(), runtime)
    }

    pub fn forget_extra_runtime(&self, bot_id: i64) {
        self.runtimes().remove(&bot_id);
    }

    pub fn multi_bots(&self) -> crate::multi_bots::MultiBotsOps<'_> {
        crate::multi_bots::MultiBotsOps::new(self)
    }

    pub async fn for_client_session(
        &self,
        client: &sn_domain::access::ClientPrincipal,
    ) -> ServiceResult<Services> {
        if client.channel != sn_domain::access::ClientChannel::Miniapp || !self.multi_bot_active() {
            return Ok(self.primary());
        }
        let Some(session_id) = client.session_id else {
            return Ok(self.primary());
        };
        let bot_id = {
            let mut conn = self.store().conn().await?;
            conn.multi_bots()
                .session_bot(session_id, client.client_id, self.now())
                .await?
                .flatten()
        };
        let extra = self.extra_bots();
        Ok(
            match bot_id.and_then(|id| extra.iter().find(|bot| bot.bot_id == id)) {
                Some(bot) => self.scoped_to(bot),
                None => self.primary(),
            },
        )
    }

    pub fn bot_webhook_keys(&self) -> Option<crate::bot_webhook::WebhookKeys> {
        self.read(|r| r.bot_webhook.clone())
    }

    pub fn bot_updates_signal(&self) -> &tokio::sync::Notify {
        &self.inner.bot_updates
    }

    pub fn bot_flood(&self) -> &crate::bot_flood::FloodGate {
        &self.inner.flood
    }

    pub fn bot_sieve(&self) -> &crate::bot_flood::Sieve {
        &self.inner.sieve
    }

    pub fn bot_webhook(&self) -> crate::bot_webhook::BotWebhook<'_> {
        crate::bot_webhook::BotWebhook::new(self)
    }

    pub fn set_bot_sender(&self, sender: Option<Arc<dyn BotSender>>) {
        self.write(|r| r.bot_sender = sender);
    }

    pub fn bot_sender(&self) -> Option<Arc<dyn BotSender>> {
        self.read(|r| r.bot_sender.clone())
    }

    pub fn bot_runtime(&self) -> &BotRuntime {
        match &self.scope {
            Some(scope) => &scope.runtime,
            None => &self.inner.bot,
        }
    }

    pub fn oauth_endpoints(&self) -> Arc<crate::oauth::OauthEndpoints> {
        self.read(|r| r.oauth_endpoints.clone())
    }

    pub fn set_oauth_endpoints(&self, endpoints: crate::oauth::OauthEndpoints) {
        self.write(|r| r.oauth_endpoints = Arc::new(endpoints));
    }

    pub fn captcha_endpoints(&self) -> Arc<sn_modules::catalog::antibot::captcha::Endpoints> {
        self.read(|r| r.captcha_endpoints.clone())
    }

    pub fn captcha_http(&self) -> sn_egress::Http {
        self.inner.captcha_http.clone()
    }

    pub fn set_captcha_endpoints(
        &self,
        endpoints: sn_modules::catalog::antibot::captcha::Endpoints,
    ) {
        self.write(|r| r.captcha_endpoints = Arc::new(endpoints));
    }

    pub fn finance_endpoints(&self) -> Arc<sn_modules::catalog::server_finance::Endpoints> {
        self.read(|r| r.finance_endpoints.clone())
    }

    pub fn finance_http(&self) -> sn_egress::Http {
        self.inner.finance_http.clone()
    }

    pub fn set_finance_endpoints(&self, endpoints: sn_modules::catalog::server_finance::Endpoints) {
        self.write(|r| r.finance_endpoints = Arc::new(endpoints));
    }

    pub fn ip_book(&self) -> crate::ip_book::IpBookOps<'_> {
        crate::ip_book::IpBookOps::new(self)
    }

    pub(crate) fn ip_book_shelf(&self) -> &crate::ip_book::Shelf {
        &self.inner.ip_book
    }

    pub(crate) fn ip_book_http(&self) -> &sn_egress::Http {
        &self.inner.ip_book_http
    }

    pub fn ip_book_source(&self) -> Arc<crate::ip_book::Source> {
        self.read(|r| r.ip_book_source.clone())
    }

    pub fn set_ip_book_source(&self, source: crate::ip_book::Source) {
        self.write(|r| r.ip_book_source = Arc::new(source));
    }

    pub fn site_open(&self) -> bool {
        self.modules()
            .is_enabled(sn_domain::module::ModuleId::Landing)
            || self.own_site().showing()
    }

    pub async fn client_countries(
        &self,
        squads: &[Uuid],
    ) -> std::collections::HashMap<Uuid, Vec<String>> {
        if !self.settings().client_access.locations {
            return std::collections::HashMap::new();
        }
        match self.remna() {
            Ok(remna) => {
                self.inner
                    .squad_countries
                    .of(&*remna, squads, std::time::Instant::now())
                    .await
            }
            Err(_) => std::collections::HashMap::new(),
        }
    }

    pub fn forget_squad_countries(&self) {
        self.inner.squad_countries.forget();
    }

    pub fn squad_countries_epoch(&self) -> u64 {
        self.inner.squad_countries.epoch()
    }

    pub fn watch_country_nodes(&self, nodes: &[sn_remnawave::Node]) -> bool {
        self.inner.squad_countries.watch_nodes(nodes)
    }

    pub fn module_context(&self) -> ModuleContext {
        ModuleContext {
            store: self.inner.store.clone(),
            core: Arc::new(self.clone()),
            currency: self.settings().currency,
        }
    }

    pub async fn reload(&self) -> ServiceResult<()> {
        let mut conn = self.store().conn().await?;
        let mut core = settings::load_core(&mut conn).await?;
        if core.public_url.is_none() {
            core.public_url = self.inner.env.public_url.clone();
        }
        let remna = settings::remna_connection(&mut conn, self.secrets(), &self.inner.env).await?;
        let bot_token = settings::secret_or(
            &mut conn,
            self.secrets(),
            sn_domain::settings::secret_keys::BOT_TOKEN,
            self.inner.env.bot_token.clone(),
        )
        .await?;
        let snapshot = settings::registry_snapshot(
            &mut conn,
            self.secrets(),
            &self.inner.payments,
            &core,
            bot_token.as_deref(),
        )
        .await?;
        let checks = settings::provider_checks(&mut conn, &self.inner.payments).await?;
        let bot_content = crate::bot_content::load(&mut conn).await?;
        let screens = crate::bot_screens::load(&mut conn).await?;
        let bot_webhook = settings::read_secret(
            &mut conn,
            self.secrets(),
            sn_domain::settings::secret_keys::BOT_WEBHOOK,
        )
        .await?
        .and_then(|secret| crate::bot_webhook::WebhookKeys::from_secret(&secret));
        let plan =
            crate::egress::load_plan(&mut conn, self.secrets(), self.inner.env.proxy.as_ref())
                .await?;
        drop(conn);
        let telegram = self
            .inner
            .egress
            .proxy_for(sn_egress::Route::Telegram, None);
        self.inner.egress.set_plan(plan);
        let proxy_changed = telegram
            != self
                .inner
                .egress
                .proxy_for(sn_egress::Route::Telegram, None);
        self.inner.payments.apply(snapshot);
        self.inner.payments.set_checks(checks);
        self.inner.modules.set_currency(core.currency);
        self.inner.modules.load(self.store()).await?;
        let mut conn = self.store().conn().await?;
        let module_rows =
            settings::module_secret_rows(&mut conn, self.secrets(), &self.inner.modules).await?;
        drop(conn);
        self.inner.modules.apply_rows(&module_rows);
        let client: Option<Arc<dyn RemnawaveApi>> =
            if remna.url.is_empty() || remna.token.is_empty() {
                None
            } else {
                match RemnawaveClient::new(remna.client_config()) {
                    Ok(client) => Some(Arc::new(GuardedRemnawave::new(client))),
                    Err(err) => {
                        tracing::warn!(error = %err, "подключение к Remnawave не настроено");
                        None
                    }
                }
            };
        let previous = self.settings();
        let delivery_changed = previous.bot_updates != core.bot_updates
            || previous.public_url != core.public_url
            || self.bot_webhook_keys() != bot_webhook;
        let token_changed = self.primary_bot_token() != bot_token;
        let landing_style = crate::own_css::StyleFile::of(&core.landing.css);
        let miniapp_style = crate::own_css::StyleFile::of(&core.miniapp.css);
        let cabinet_style = crate::own_css::StyleFile::of(&core.cabinet_css);
        self.write(|r| {
            r.settings = Arc::new(core);
            r.landing_style = landing_style;
            r.miniapp_style = miniapp_style;
            r.cabinet_style = cabinet_style;
            r.remna = client;
            r.remna_webhook_secret = remna.webhook_secret;
            r.bot_token = bot_token;
            r.bot_webhook = bot_webhook;
            r.bot_content_en = Arc::new(bot_content.in_locale(Locale::En));
            r.bot_content = Arc::new(bot_content);
            r.screens = Arc::new(screens);
        });
        if token_changed || delivery_changed || proxy_changed {
            self.inner.bot.wake();
        }
        self.multi_bots().drop_foreign_marks().await;
        Ok(())
    }

    pub fn auth(&self) -> Auth<'_> {
        Auth::new(self)
    }

    pub fn alerts(&self) -> crate::alerts::AlertsOps<'_> {
        crate::alerts::AlertsOps::new(self)
    }

    pub fn admins(&self) -> crate::admins::AdminsOps<'_> {
        crate::admins::AdminsOps::new(self)
    }

    pub fn api_keys(&self) -> crate::api_keys::ApiKeysOps<'_> {
        crate::api_keys::ApiKeysOps::new(self)
    }

    pub fn app_api(&self) -> crate::app_api::AppApi<'_> {
        crate::app_api::AppApi::new(self)
    }

    pub fn admin_bot(&self) -> crate::admin_bot::AdminBotOps<'_> {
        crate::admin_bot::AdminBotOps::new(self)
    }

    pub fn admin_link(&self) -> crate::admin_link::AdminLinkOps<'_> {
        crate::admin_link::AdminLinkOps::new(self)
    }

    pub fn audit_journal(&self) -> crate::audit_journal::AuditJournalOps<'_> {
        crate::audit_journal::AuditJournalOps::new(self)
    }

    pub fn relay_log(&self) -> &crate::ext_modules::relay::RelayLog {
        &self.inner.relay_log
    }

    pub(crate) fn status_shelf(&self) -> &crate::ext_modules::status::StatusShelf {
        &self.inner.status_shelf
    }

    pub fn ext_modules(&self) -> crate::ext_modules::ExtModulesOps<'_> {
        crate::ext_modules::ExtModulesOps::new(self)
    }

    pub fn oauth(&self) -> crate::oauth::OauthOps<'_> {
        crate::oauth::OauthOps::new(self)
    }

    pub fn telegram_links(&self) -> crate::telegram_link::TelegramLinks<'_> {
        crate::telegram_link::TelegramLinks::new(self)
    }

    pub fn mail(&self) -> crate::mail::MailOps<'_> {
        crate::mail::MailOps::new(self)
    }

    pub fn letters(&self) -> crate::mail_letters::LettersOps<'_> {
        crate::mail_letters::LettersOps::new(self)
    }

    pub fn mail_layout(&self) -> crate::mail_layout::LayoutOps<'_> {
        crate::mail_layout::LayoutOps::new(self)
    }

    pub fn clients(&self) -> ClientOps<'_> {
        ClientOps::new(self)
    }

    pub fn guest_buy(&self) -> crate::guest_buy::GuestBuy<'_> {
        crate::guest_buy::GuestBuy::new(self)
    }

    pub fn checkout(&self) -> Checkout<'_> {
        Checkout::new(self)
    }

    pub fn inbox(&self) -> PaymentInbox<'_> {
        PaymentInbox::new(self)
    }

    pub fn grants(&self) -> crate::grants::Grants<'_> {
        crate::grants::Grants::new(self)
    }

    pub fn fulfillment(&self) -> Fulfillment<'_> {
        Fulfillment::new(self)
    }

    pub fn subscriptions(&self) -> SubscriptionOps<'_> {
        SubscriptionOps::new(self)
    }

    pub fn referral_network(&self) -> crate::referral_network::ReferralNetwork<'_> {
        crate::referral_network::ReferralNetwork::new(self)
    }

    pub fn referral_links(&self) -> crate::referral_links::ReferralLinkOps<'_> {
        crate::referral_links::ReferralLinkOps::new(self)
    }

    pub fn remna_sync(&self) -> RemnaSync<'_> {
        RemnaSync::new(self)
    }

    pub fn remna_contacts(&self) -> crate::remna_contacts::RemnaContacts<'_> {
        crate::remna_contacts::RemnaContacts::new(self)
    }

    pub fn remna_links(&self) -> crate::remna_link::RemnaLinks<'_> {
        crate::remna_link::RemnaLinks::new(self)
    }

    pub fn remna_shared(&self) -> crate::remna_shared::RemnaShared<'_> {
        crate::remna_shared::RemnaShared::new(self)
    }

    pub fn node_watch(&self) -> crate::node_watch::NodeWatch<'_> {
        crate::node_watch::NodeWatch::new(self)
    }

    pub fn autorenew(&self) -> AutoRenew<'_> {
        AutoRenew::new(self)
    }

    pub fn renewals(&self) -> crate::renewals::Renewals<'_> {
        crate::renewals::Renewals::new(self)
    }

    pub fn events(&self) -> EventDispatcher<'_> {
        EventDispatcher::new(self)
    }

    pub fn support(&self) -> SupportOps<'_> {
        SupportOps::new(self)
    }

    pub fn support_live(&self) -> &crate::support::live::SupportLive {
        &self.inner.support_live
    }

    pub fn limits(&self) -> RateLimits<'_> {
        RateLimits::new(self)
    }

    pub fn admin(&self) -> AdminOps<'_> {
        AdminOps::new(self)
    }

    pub fn decisions(&self) -> crate::decisions::DecisionsOps<'_> {
        crate::decisions::DecisionsOps::new(self)
    }

    pub fn tariffs(&self) -> TariffAdmin<'_> {
        TariffAdmin::new(self)
    }

    pub fn promotions(&self) -> crate::promotions::Promotions<'_> {
        crate::promotions::Promotions::new(self)
    }

    pub fn client_discounts(&self) -> crate::client_discounts::ClientDiscounts<'_> {
        crate::client_discounts::ClientDiscounts::new(self)
    }

    pub fn client_tariff_blocks(&self) -> crate::client_tariff_blocks::ClientTariffBlocks<'_> {
        crate::client_tariff_blocks::ClientTariffBlocks::new(self)
    }

    pub fn update_config(&self) -> Option<Arc<crate::updates::UpdateConfig>> {
        self.read(|r| r.updates.clone())
    }

    pub fn set_update_config(&self, config: Option<crate::updates::UpdateConfig>) {
        self.write(|r| r.updates = config.map(Arc::new));
    }

    pub fn updates(&self) -> crate::updates::Updates<'_> {
        crate::updates::Updates::new(self)
    }

    pub fn pause_gate(&self) -> &crate::pause::PauseGate {
        &self.inner.pause
    }

    pub fn backups_runtime(&self) -> &crate::backups::Runtime {
        &self.inner.backups
    }

    pub fn backup_env(&self) -> Option<Arc<crate::backups::BackupEnv>> {
        self.read(|r| r.backup_env.clone())
    }

    pub fn set_backup_env(&self, env: Option<crate::backups::BackupEnv>) {
        self.write(|r| r.backup_env = env.map(Arc::new));
    }

    pub fn agent_dir(&self) -> Option<std::path::PathBuf> {
        self.read(|r| r.agent_dir.clone())
    }

    pub fn set_agent_dir(&self, dir: Option<std::path::PathBuf>) {
        self.write(|r| r.agent_dir = dir);
    }

    pub fn media_dir(&self) -> Option<std::path::PathBuf> {
        self.read(|r| r.media_dir.clone())
    }

    pub fn set_media_dir(&self, dir: Option<std::path::PathBuf>) {
        self.write(|r| r.media_dir = dir);
    }

    pub fn backups(&self) -> crate::backups::BackupOps<'_> {
        crate::backups::BackupOps::new(self)
    }

    pub fn infra(&self) -> InfraOps<'_> {
        InfraOps::new(self)
    }

    pub fn settings_ops(&self) -> SettingsOps<'_> {
        SettingsOps::new(self)
    }

    pub fn branding(&self) -> crate::branding::BrandingOps<'_> {
        crate::branding::BrandingOps::new(self)
    }

    pub fn landing(&self) -> crate::landing::LandingOps<'_> {
        crate::landing::LandingOps::new(self)
    }

    pub fn themes(&self) -> crate::themes::ThemeOps<'_> {
        crate::themes::ThemeOps::new(self)
    }

    pub fn own_site(&self) -> crate::own_site::OwnSiteOps<'_> {
        crate::own_site::OwnSiteOps::new(self)
    }

    pub(crate) fn trial_gate(&self) -> &crate::app_api::TrialGate {
        &self.inner.trial_gate
    }

    pub(crate) fn free_gate(&self) -> &crate::app_api::FreeGate {
        &self.inner.free_gate
    }

    pub(crate) fn page_gate(&self) -> &crate::app_api::PageGate {
        &self.inner.page_gate
    }

    pub(crate) fn delete_gate(&self) -> &crate::app_api::DeleteGate {
        &self.inner.delete_gate
    }

    pub(crate) fn own_site_cache(&self) -> &crate::own_site::SiteCache {
        &self.inner.own_site
    }

    pub fn counters(&self) -> crate::counters::CountersOps<'_> {
        crate::counters::CountersOps::new(self)
    }

    pub fn faq(&self) -> crate::faq::FaqOps<'_> {
        crate::faq::FaqOps::new(self)
    }

    pub fn highlights(&self) -> crate::highlights::HighlightsOps<'_> {
        crate::highlights::HighlightsOps::new(self)
    }

    pub fn miniapp(&self) -> crate::miniapp::MiniAppOps<'_> {
        crate::miniapp::MiniAppOps::new(self)
    }

    pub fn cabinet(&self) -> crate::cabinet::CabinetOps<'_> {
        crate::cabinet::CabinetOps::new(self)
    }

    pub fn maintenance(&self) -> crate::maintenance::MaintenanceOps<'_> {
        crate::maintenance::MaintenanceOps::new(self)
    }

    pub fn channel(&self) -> crate::channel::ChannelOps<'_> {
        crate::channel::ChannelOps::new(self)
    }

    pub fn channel_bonus(&self) -> crate::channel_bonus::ChannelBonusOps<'_> {
        crate::channel_bonus::ChannelBonusOps::new(self)
    }

    pub fn connect_apps(&self) -> crate::connect_apps::ConnectAppsOps<'_> {
        crate::connect_apps::ConnectAppsOps::new(self)
    }

    pub fn bot_connect(&self) -> crate::bot_connect::BotConnectOps<'_> {
        crate::bot_connect::BotConnectOps::new(self)
    }

    pub fn app_links(&self) -> crate::app_links::AppLinks<'_> {
        crate::app_links::AppLinks::new(self)
    }

    pub fn device_links(&self) -> crate::device_links::DeviceLinks<'_> {
        crate::device_links::DeviceLinks::new(self)
    }

    pub fn bot_content(&self) -> Arc<crate::bot_content::BotContent> {
        self.read(|r| r.bot_content.clone())
    }

    pub fn screens_live(&self) -> Option<Arc<crate::bot_screens::Published>> {
        self.screens_for_bot(self.current_bot_id())
    }

    pub fn screens_for_bot(
        &self,
        bot_id: Option<i64>,
    ) -> Option<Arc<crate::bot_screens::Published>> {
        self.read(|r| r.screens.for_bot(bot_id))
    }

    pub fn bot_screens(&self) -> crate::bot_screens::BotScreensOps<'_> {
        crate::bot_screens::BotScreensOps::new(self)
    }

    pub fn bot_content_in(&self, locale: Locale) -> Arc<crate::bot_content::BotContent> {
        let locale = self.settings().languages.effective(locale);
        self.read(|r| match locale {
            Locale::Ru => r.bot_content.clone(),
            Locale::En => r.bot_content_en.clone(),
        })
    }

    pub fn locale_of(&self, locale: Locale) -> Locale {
        self.settings().languages.effective(locale)
    }

    pub fn documents(&self) -> crate::documents::DocumentOps<'_> {
        crate::documents::DocumentOps::new(self)
    }

    pub fn consents(&self) -> crate::consent::Consents<'_> {
        crate::consent::Consents::new(self)
    }

    pub fn bot_content_ops(&self) -> crate::bot_content::BotContentOps<'_> {
        crate::bot_content::BotContentOps::new(self)
    }

    pub fn bot_buttons(&self) -> crate::bot_buttons::BotButtons<'_> {
        crate::bot_buttons::BotButtons::new(self)
    }

    pub fn bot_layout(&self) -> crate::bot_layout::BotLayoutOps<'_> {
        crate::bot_layout::BotLayoutOps::new(self)
    }

    pub fn stars_review(&self) -> StarsReview<'_> {
        StarsReview::new(self)
    }
}
