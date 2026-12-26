use crate::error::{StoreError, StoreResult};
use crate::repo::*;
use chrono::{DateTime, Utc};
use sqlx::pool::PoolConnection;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use std::str::FromStr;
use std::time::Duration;

pub(crate) const MULTIBOT_HISTORY: [(i64, &str, &str); 4] = [
    (
        730,
        "multi bots",
        "613603e50722fa83195ae016a4c28a8a3fba1b3fc8ae704da1774af1359b878fa4397727e40e01e25c26287bf4ed2974",
    ),
    (
        740,
        "miniapp bot session",
        "e949c1ab51a5c5f717ddc798e28c5cc651d23b0a9d0d6cc947407a0df461b65990ce710640819a19a2064ed3d7003361",
    ),
    (
        750,
        "multi bot dialogs",
        "3d1ff17cd35f2974dd92812cbf08e83d0be153c54ebc77fab83c45dc53ff10cb9dc91dbf8fa2e53e257c5a9ddea5bbaa",
    ),
    (
        760,
        "multi bot broadcast delivery",
        "a4e1506e93642638d83d5e9afc7de80c410907d2de11483ec1071d07147f956b3060dcab24c6337158ce2a5f9d831c6d",
    ),
];

#[derive(Debug, Clone)]
pub struct StoreOptions {
    pub max_connections: u32,
    pub min_connections: u32,
    pub acquire_timeout: Duration,
    pub search_path: Option<String>,
    pub application_name: String,
}

impl Default for StoreOptions {
    fn default() -> Self {
        StoreOptions {
            max_connections: 16,
            min_connections: 0,
            acquire_timeout: Duration::from_secs(8),
            search_path: None,
            application_name: "stealthnet".into(),
        }
    }
}

#[cfg(not(any(test, feature = "test-util")))]
const LOCK: &str = "SELECT pg_advisory_xact_lock($1)";
#[cfg(not(any(test, feature = "test-util")))]
const LOCK_ALL: &str =
    "SELECT pg_advisory_xact_lock(key) FROM unnest($1::bigint[]) AS wanted (key)";
#[cfg(not(any(test, feature = "test-util")))]
const TRY_LOCK: &str = "SELECT pg_try_advisory_xact_lock($1)";
#[cfg(any(test, feature = "test-util"))]
const LOCK: &str = "SELECT pg_advisory_xact_lock($1 # hashtextextended(current_schema(), 0))";
#[cfg(any(test, feature = "test-util"))]
const LOCK_ALL: &str = "SELECT pg_advisory_xact_lock(key # hashtextextended(current_schema(), 0)) \
     FROM unnest($1::bigint[]) AS wanted (key)";
#[cfg(any(test, feature = "test-util"))]
const TRY_LOCK: &str =
    "SELECT pg_try_advisory_xact_lock($1 # hashtextextended(current_schema(), 0))";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockSpace {
    Client = 1,
    Subscription = 2,
    Order = 3,
    AutoRenew = 4,
    Telegram = 5,
    Worker = 6,
    Category = 7,
    Documents = 8,
    SiteSignup = 9,
    Referrals = 10,
    RemnaShared = 11,
    AuditJournal = 12,
    SupportReplies = 13,
    BotScreens = 14,
    AppDevice = 15,
    Renewal = 16,
    AppFree = 17,
    GuestPurchase = 19,
    Alerts = 20,
    Transfers = 23,
    Tills = 26,
}

impl LockSpace {
    pub const fn key(self, id: i64) -> i64 {
        ((self as i64) << 48) | (id & 0xFFFF_FFFF_FFFF)
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    pool: PgPool,
}

fn connect_options(url: &str, options: &StoreOptions) -> StoreResult<PgConnectOptions> {
    let parsed = PgConnectOptions::from_str(url)
        .map_err(|e| StoreError::Invalid(format!("строка подключения к базе: {e}")))?;
    let mut params: Vec<(&str, &str)> = vec![("timezone", "UTC")];
    if let Some(path) = options.search_path.as_deref() {
        params.push(("search_path", path));
    }
    Ok(parsed
        .application_name(&options.application_name)
        .options(params))
}

fn pool_options(options: &StoreOptions) -> PgPoolOptions {
    PgPoolOptions::new()
        .max_connections(options.max_connections)
        .min_connections(options.min_connections)
        .acquire_timeout(options.acquire_timeout)
}

impl Store {
    pub async fn connect(url: &str, options: StoreOptions) -> StoreResult<Self> {
        let pool = pool_options(&options)
            .connect_with(connect_options(url, &options)?)
            .await?;
        Ok(Store { pool })
    }

    pub fn connect_lazy(url: &str, options: StoreOptions) -> StoreResult<Self> {
        let pool = pool_options(&options).connect_lazy_with(connect_options(url, &options)?);
        Ok(Store { pool })
    }

    pub fn from_pool(pool: PgPool) -> Self {
        Store { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn migrate(&self) -> StoreResult<()> {
        self.adopt_multibot_history().await?;
        crate::MIGRATOR.run(&self.pool).await?;
        Ok(())
    }

    async fn adopt_multibot_history(&self) -> StoreResult<u64> {
        let known: Option<String> =
            sqlx::query_scalar("SELECT to_regclass('_sqlx_migrations')::text")
                .fetch_one(&self.pool)
                .await?;
        if known.is_none() {
            return Ok(0);
        }
        let mut versions = Vec::with_capacity(MULTIBOT_HISTORY.len());
        let mut descriptions = Vec::with_capacity(MULTIBOT_HISTORY.len());
        let mut checksums = Vec::with_capacity(MULTIBOT_HISTORY.len());
        for (version, description, checksum) in MULTIBOT_HISTORY {
            versions.push(version);
            descriptions.push(description.to_string());
            checksums.push(checksum.to_string());
        }
        let removed: Vec<i64> = sqlx::query_scalar(
            "DELETE FROM _sqlx_migrations m USING unnest($1::bigint[], $2::text[], $3::text[]) \
                 AS f (version, description, checksum) \
             WHERE m.version = f.version AND m.description = f.description \
               AND m.checksum = decode(f.checksum, 'hex') AND m.success \
             RETURNING m.version",
        )
        .bind(&versions)
        .bind(&descriptions)
        .bind(&checksums)
        .fetch_all(&self.pool)
        .await?;
        if !removed.is_empty() {
            tracing::info!(
                versions = ?removed,
                "история миграций сборки мультибота принята: её таблицы и данные останутся, официальные миграции продолжат с 0760"
            );
        }
        Ok(removed.len() as u64)
    }

    pub async fn pending_migrations(&self) -> StoreResult<usize> {
        let total = crate::MIGRATOR.iter().count();
        let applied: Result<i64, sqlx::Error> =
            sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE success")
                .fetch_one(&self.pool)
                .await;
        match applied {
            Ok(applied) => Ok(total.saturating_sub(applied as usize)),
            Err(sqlx::Error::Database(db)) if db.code().as_deref() == Some("42P01") => Ok(total),
            Err(err) => Err(err.into()),
        }
    }

    pub async fn installed_at(&self) -> StoreResult<Option<DateTime<Utc>>> {
        Ok(
            sqlx::query_scalar("SELECT min(installed_on) FROM _sqlx_migrations WHERE success")
                .fetch_one(&self.pool)
                .await?,
        )
    }

    pub async fn ping(&self) -> StoreResult<()> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    pub async fn conn(&self) -> StoreResult<Conn> {
        Ok(Conn(self.pool.acquire().await?))
    }

    pub async fn begin(&self) -> StoreResult<Tx> {
        Ok(Tx(self.pool.begin().await?))
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}

pub struct Conn(PoolConnection<Postgres>);

pub struct Tx(Transaction<'static, Postgres>);

impl Tx {
    pub async fn commit(self) -> StoreResult<()> {
        self.0.commit().await?;
        Ok(())
    }

    pub async fn rollback(self) -> StoreResult<()> {
        self.0.rollback().await?;
        Ok(())
    }

    pub async fn lock(&mut self, space: LockSpace, id: i64) -> StoreResult<()> {
        self.lock_key(space.key(id)).await
    }

    pub async fn lock_all(
        &mut self,
        space: LockSpace,
        ids: impl IntoIterator<Item = i64>,
    ) -> StoreResult<()> {
        let mut keys: Vec<i64> = ids.into_iter().map(|id| space.key(id)).collect();
        keys.sort_unstable();
        keys.dedup();
        sqlx::query(LOCK_ALL)
            .bind(&keys)
            .execute(&mut *self.0)
            .await?;
        Ok(())
    }

    pub async fn try_lock(&mut self, space: LockSpace, id: i64) -> StoreResult<bool> {
        self.try_lock_key(space.key(id)).await
    }

    pub async fn lock_key(&mut self, key: i64) -> StoreResult<()> {
        sqlx::query(LOCK).bind(key).execute(&mut *self.0).await?;
        Ok(())
    }

    pub async fn try_lock_key(&mut self, key: i64) -> StoreResult<bool> {
        let locked: bool = sqlx::query_scalar(TRY_LOCK)
            .bind(key)
            .fetch_one(&mut *self.0)
            .await?;
        Ok(locked)
    }
}

pub trait Db: Send {
    fn conn(&mut self) -> &mut PgConnection;

    fn settings(&mut self) -> SettingsRepo<'_> {
        SettingsRepo::new(self.conn())
    }

    fn secrets(&mut self) -> SecretsRepo<'_> {
        SecretsRepo::new(self.conn())
    }

    fn site_assets(&mut self) -> SiteAssetsRepo<'_> {
        SiteAssetsRepo::new(self.conn())
    }

    fn own_site(&mut self) -> OwnSiteRepo<'_> {
        OwnSiteRepo::new(self.conn())
    }

    fn themes(&mut self) -> ThemeRepo<'_> {
        ThemeRepo::new(self.conn())
    }

    fn admins(&mut self) -> AdminsRepo<'_> {
        AdminsRepo::new(self.conn())
    }

    fn api_keys(&mut self) -> ApiKeysRepo<'_> {
        ApiKeysRepo::new(self.conn())
    }

    fn sessions(&mut self) -> SessionsRepo<'_> {
        SessionsRepo::new(self.conn())
    }

    fn clients(&mut self) -> ClientsRepo<'_> {
        ClientsRepo::new(self.conn())
    }

    fn trials(&mut self) -> TrialsRepo<'_> {
        TrialsRepo::new(self.conn())
    }

    fn account_marks(&mut self) -> AccountMarksRepo<'_> {
        AccountMarksRepo::new(self.conn())
    }

    fn app_devices(&mut self) -> AppDevicesRepo<'_> {
        AppDevicesRepo::new(self.conn())
    }

    fn guest_purchases(&mut self) -> GuestPurchasesRepo<'_> {
        GuestPurchasesRepo::new(self.conn())
    }

    fn app_free(&mut self) -> AppFreeRepo<'_> {
        AppFreeRepo::new(self.conn())
    }

    fn app_page(&mut self) -> AppPageRepo<'_> {
        AppPageRepo::new(self.conn())
    }

    fn tariffs(&mut self) -> TariffsRepo<'_> {
        TariffsRepo::new(self.conn())
    }

    fn promotions(&mut self) -> PromotionsRepo<'_> {
        PromotionsRepo::new(self.conn())
    }

    fn balance_operations(&mut self) -> BalanceOperationsRepo<'_> {
        BalanceOperationsRepo::new(self.conn())
    }

    fn client_discounts(&mut self) -> ClientDiscountsRepo<'_> {
        ClientDiscountsRepo::new(self.conn())
    }

    fn referral_network(&mut self) -> ReferralNetworkRepo<'_> {
        ReferralNetworkRepo::new(self.conn())
    }

    fn client_tariff_blocks(&mut self) -> ClientTariffBlocksRepo<'_> {
        ClientTariffBlocksRepo::new(self.conn())
    }

    fn referrals(&mut self) -> ReferralsRepo<'_> {
        ReferralsRepo::new(self.conn())
    }

    fn subscriptions(&mut self) -> SubscriptionsRepo<'_> {
        SubscriptionsRepo::new(self.conn())
    }

    fn orders(&mut self) -> OrdersRepo<'_> {
        OrdersRepo::new(self.conn())
    }

    fn payments(&mut self) -> PaymentsRepo<'_> {
        PaymentsRepo::new(self.conn())
    }

    fn ledger(&mut self) -> LedgerRepo<'_> {
        LedgerRepo::new(self.conn())
    }

    fn jobs(&mut self) -> JobsRepo<'_> {
        JobsRepo::new(self.conn())
    }

    fn events(&mut self) -> EventsRepo<'_> {
        EventsRepo::new(self.conn())
    }

    fn webhooks(&mut self) -> WebhooksRepo<'_> {
        WebhooksRepo::new(self.conn())
    }

    fn remna_events(&mut self) -> RemnaEventsRepo<'_> {
        RemnaEventsRepo::new(self.conn())
    }

    fn modules(&mut self) -> ModulesRepo<'_> {
        ModulesRepo::new(self.conn())
    }

    fn audit(&mut self) -> AuditRepo<'_> {
        AuditRepo::new(self.conn())
    }

    fn audit_journal(&mut self) -> AuditJournalRepo<'_> {
        AuditJournalRepo::new(self.conn())
    }

    fn tickets(&mut self) -> TicketsRepo<'_> {
        TicketsRepo::new(self.conn())
    }

    fn ticket_files(&mut self) -> TicketFilesRepo<'_> {
        TicketFilesRepo::new(self.conn())
    }

    fn saved_methods(&mut self) -> SavedMethodsRepo<'_> {
        SavedMethodsRepo::new(self.conn())
    }

    fn refunds(&mut self) -> RefundsRepo<'_> {
        RefundsRepo::new(self.conn())
    }

    fn payment_notices(&mut self) -> PaymentNoticesRepo<'_> {
        PaymentNoticesRepo::new(self.conn())
    }

    fn autorenew(&mut self) -> AutoRenewRepo<'_> {
        AutoRenewRepo::new(self.conn())
    }

    fn bot_state(&mut self) -> BotStateRepo<'_> {
        BotStateRepo::new(self.conn())
    }

    fn channel(&mut self) -> ChannelRepo<'_> {
        ChannelRepo::new(self.conn())
    }

    fn client_photos(&mut self) -> ClientPhotosRepo<'_> {
        ClientPhotosRepo::new(self.conn())
    }

    fn bot_images(&mut self) -> BotImagesRepo<'_> {
        BotImagesRepo::new(self.conn())
    }

    fn subscription_traffic(&mut self) -> SubscriptionTrafficRepo<'_> {
        SubscriptionTrafficRepo::new(self.conn())
    }

    fn multi_bots(&mut self) -> MultiBotsRepo<'_> {
        MultiBotsRepo::new(self.conn())
    }

    fn document_pages(&mut self) -> DocumentPagesRepo<'_> {
        DocumentPagesRepo::new(self.conn())
    }

    fn client_views(&mut self) -> ClientViewsRepo<'_> {
        ClientViewsRepo::new(self.conn())
    }

    fn client_ips(&mut self) -> ClientIpsRepo<'_> {
        ClientIpsRepo::new(self.conn())
    }

    fn ip_book(&mut self) -> IpBookRepo<'_> {
        IpBookRepo::new(self.conn())
    }
}

impl Db for Conn {
    fn conn(&mut self) -> &mut PgConnection {
        &mut self.0
    }
}

impl Db for Tx {
    fn conn(&mut self) -> &mut PgConnection {
        &mut self.0
    }
}
