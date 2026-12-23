mod standard;

pub use standard::{StandardOption, standard_facts};

use crate::Actor;
use crate::bot_content::{DOCUMENTS_KEY, Document, with_ids};
use crate::bot_layout::{Install, link_button};
use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sn_domain::bot_content::ImageSlot;
use sn_domain::bot_screens::{
    self as screens, Context, Doc, FORMAT, Facts, HISTORY_MAX, Problem, Rendered, SUPPORT_COMMAND,
    Schema, TAKEN_COMMANDS, VARIABLES, Values, Variable,
};
use sn_domain::client::Locale;
use sn_domain::ids::AdminId;
use sn_domain::module::ModuleId;
use sn_domain::settings::TrialSettings;
use sn_store::{Db, LockSpace};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub const LIVE_PREFIX: &str = "bot.screens.";
pub const OFF_KEY: &str = "bot.screens.off";
pub const DRAFT_PREFIX: &str = "bot.screen_drafts.";
pub const HISTORY_PREFIX: &str = "bot.screen_history.";
pub const CONFLICT: &str = "bot_screens.conflict";
pub const INVALID: &str = "bot_screens.invalid";

pub fn live_key(bot_id: i64) -> String {
    format!("{LIVE_PREFIX}{bot_id}")
}

pub fn draft_key(bot_id: i64) -> String {
    format!("{DRAFT_PREFIX}{bot_id}")
}

pub fn history_key(bot_id: i64) -> String {
    format!("{HISTORY_PREFIX}{bot_id}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveRecord {
    pub format: u32,
    pub rev: u64,
    pub rev_max: u64,
    pub enabled: bool,
    pub schema: Schema,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftRecord {
    pub format: u32,
    pub version: u64,
    pub ids: u32,
    pub schema: Schema,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PastRecord {
    pub rev: u64,
    pub schema: Schema,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub bot_id: i64,
    pub rev: u64,
    pub schema: Schema,
    pub help: BTreeSet<String>,
}

impl Published {
    pub fn resolve(&self, target: &screens::ScreenRef) -> Option<&screens::ScreenDef> {
        self.schema.screen(target.screen_for(self.bot_id)?)
    }

    pub fn support(&self) -> Option<&str> {
        self.schema.entries.support.as_deref()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScreensLive {
    pub off: bool,
    pub bots: BTreeMap<i64, Arc<Published>>,
}

impl ScreensLive {
    pub fn for_bot(&self, bot_id: Option<i64>) -> Option<Arc<Published>> {
        if self.off {
            return None;
        }
        self.bots.get(&bot_id?).cloned()
    }
}

fn readable(value: Value) -> Option<LiveRecord> {
    let format = value.get("format").and_then(Value::as_u64)?;
    if format > u64::from(FORMAT) {
        return None;
    }
    serde_json::from_value(value).ok()
}

pub async fn load(db: &mut impl Db) -> ServiceResult<ScreensLive> {
    let mut live = ScreensLive::default();
    for (key, value) in db.settings().with_prefix(LIVE_PREFIX).await? {
        if key == OFF_KEY {
            live.off = value.as_bool().unwrap_or(false);
            continue;
        }
        let Some(bot_id) = key
            .strip_prefix(LIVE_PREFIX)
            .and_then(|id| id.parse::<i64>().ok())
        else {
            continue;
        };
        match readable(value) {
            Some(record) if record.enabled => {
                let help = record.schema.help();
                live.bots.insert(
                    bot_id,
                    Arc::new(Published {
                        bot_id,
                        rev: record.rev,
                        schema: record.schema,
                        help,
                    }),
                );
            }
            Some(_) => {}
            None => {
                tracing::warn!(
                    bot_id,
                    "экраны конструктора не прочитаны: другой формат, бот работает как раньше"
                );
            }
        }
    }
    Ok(live)
}

pub fn support_url(services: &Services) -> Option<String> {
    services
        .settings()
        .support_link()
        .filter(|u| link_button(u))
        .map(str::to_string)
}

pub fn documents_of(services: &Services, locale: Locale) -> BTreeMap<String, Doc> {
    let content = services.bot_content();
    let public_url = services.settings().public_url.clone();
    content
        .documents
        .iter()
        .map(|d| {
            (
                d.id.clone(),
                Doc {
                    title: d.title_in(locale).to_string(),
                    url: d.absolute(public_url.as_deref()),
                },
            )
        })
        .collect()
}

pub fn enabled_modules(services: &Services) -> BTreeSet<ModuleId> {
    let modules = services.modules();
    ModuleId::ALL
        .into_iter()
        .filter(|m| modules.is_enabled(*m))
        .collect()
}

pub fn base_facts(services: &Services, locale: Locale) -> Facts {
    let documents = documents_of(services, locale);
    Facts {
        standard: None,
        subscribed: None,
        active: None,
        trial: None,
        modules: enabled_modules(services),
        support_link: support_url(services),
        tickets: services.settings().support_tickets(),
        documents_listed: !documents.is_empty(),
        documents,
    }
}

fn context(services: &Services, install: &Install) -> Context {
    let content = services.bot_content();
    Context {
        documents: documents_of(services, Locale::Ru),
        images: content.versions.keys().copied().collect(),
        english: services.settings().languages.several(),
        support_link: support_url(services).is_some(),
        tickets: services.settings().support_tickets(),
        modules: enabled_modules(services),
        taken_commands: TAKEN_COMMANDS.iter().map(|c| c.to_string()).collect(),
        standard_off: standard::off(install),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Variant {
    New,
    One,
    Several,
    Expired,
    NoUsername,
    ModulesOff,
}

impl Variant {
    pub const ALL: [Variant; 6] = [
        Variant::New,
        Variant::One,
        Variant::Several,
        Variant::Expired,
        Variant::NoUsername,
        Variant::ModulesOff,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Variant::New => "Новый клиент",
            Variant::One => "Одна подписка",
            Variant::Several => "Несколько подписок",
            Variant::Expired => "Только истёкшие",
            Variant::NoUsername => "Без ника",
            Variant::ModulesOff => "Модули выключены",
        }
    }

    fn trial(self, trial: &TrialSettings, multi: bool) -> bool {
        match self {
            Variant::New | Variant::NoUsername => trial.is_offered(),
            Variant::Expired => trial.after_subscription(),
            Variant::One | Variant::Several | Variant::ModulesOff => {
                trial.beside_subscription(multi)
            }
        }
    }

    fn facts(self, base: &Facts, trial_offered: bool) -> (Facts, Values) {
        let (subscribed, active, visible, count) = match self {
            Variant::New | Variant::NoUsername => (false, false, 0, 0),
            Variant::One | Variant::ModulesOff => (true, true, 1, 1),
            Variant::Several => (true, true, 3, 2),
            Variant::Expired => (true, false, 1, 0),
        };
        let mut facts = base.clone();
        facts.subscribed = Some(subscribed);
        facts.active = Some(active);
        facts.trial = Some(trial_offered);
        if self == Variant::ModulesOff {
            facts.modules.clear();
        }
        let values = Values {
            telegram_id: 123_456_789,
            username: (self != Variant::NoUsername).then(|| "username".to_string()),
            active: Some(count),
            visible: Some(visible),
            unavailable: String::new(),
        };
        (facts, values)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct BotOption {
    pub bot_id: i64,
    pub title: String,
    pub primary: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveView {
    pub rev: u64,
    pub enabled: bool,
    pub at: DateTime<Utc>,
    pub schema: Schema,
}

#[derive(Debug, Clone, Serialize)]
pub struct DraftView {
    pub version: u64,
    pub at: Option<DateTime<Utc>>,
    pub schema: Schema,
    pub changed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PastView {
    pub rev: u64,
    pub at: DateTime<Utc>,
    pub screens: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct DocumentOption {
    pub id: String,
    pub title: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImageOption {
    pub slot: ImageSlot,
    pub title: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleOption {
    pub id: ModuleId,
    pub title: &'static str,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct VariantOption {
    pub id: Variant,
    pub title: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct Environment {
    pub documents: Vec<DocumentOption>,
    pub images: Vec<ImageOption>,
    pub modules: Vec<ModuleOption>,
    pub english: bool,
    pub support_link: Option<String>,
    pub tickets: bool,
    pub variables: Vec<Variable>,
    pub variants: Vec<VariantOption>,
    pub command: &'static str,
    pub standard: Vec<StandardOption>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScreensView {
    pub published_screens: Vec<(screens::ScreenRef, String)>,
    pub bot_id: i64,
    pub bots: Vec<BotOption>,
    pub off: bool,
    pub live: Option<LiveView>,
    pub draft: DraftView,
    pub history: Vec<PastView>,
    pub next_number: u32,
    pub problems: Vec<Problem>,
    pub environment: Environment,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DraftUpdate {
    pub version: u64,
    pub schema: Schema,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PublishRequest {
    pub version: u64,
    pub rev: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RollbackRequest {
    pub rev: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PreviewRequest {
    pub schema: Schema,
    pub variant: Variant,
    #[serde(default)]
    pub locale: Locale,
}

#[derive(Debug, Clone, Serialize)]
pub struct PreviewScreen {
    pub id: String,
    pub name: String,
    pub back: Vec<String>,
    pub rendered: Rendered,
    pub photo: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PreviewView {
    pub variant: Variant,
    pub problems: Vec<Problem>,
    pub screens: Vec<PreviewScreen>,
}

struct Stored {
    live: Option<LiveRecord>,
    draft: Option<DraftRecord>,
    history: Vec<PastRecord>,
}

impl Stored {
    fn known_top(&self) -> u32 {
        self.draft
            .as_ref()
            .map(|d| d.ids.max(d.schema.top_number()))
            .into_iter()
            .chain(self.live.as_ref().map(|l| l.schema.top_number()))
            .chain(self.history.iter().map(|p| p.schema.top_number()))
            .max()
            .unwrap_or(0)
    }

    fn known_screens(&self) -> BTreeSet<String> {
        self.draft
            .iter()
            .map(|d| &d.schema)
            .chain(self.live.iter().map(|l| &l.schema))
            .chain(self.history.iter().map(|p| &p.schema))
            .flat_map(|s| s.screens.iter().map(|screen| screen.id.clone()))
            .collect()
    }

    fn draft_schema(&self) -> Schema {
        match (&self.draft, &self.live) {
            (Some(draft), _) => draft.schema.clone(),
            (None, Some(live)) => live.schema.clone(),
            (None, None) => Schema::default(),
        }
    }
}

async fn stored(db: &mut impl Db, bot_id: i64) -> ServiceResult<Stored> {
    let live = db
        .settings()
        .get(&live_key(bot_id))
        .await?
        .and_then(readable);
    let draft = db
        .settings()
        .get(&draft_key(bot_id))
        .await?
        .and_then(|v| serde_json::from_value::<DraftRecord>(v).ok())
        .filter(|d| d.format <= FORMAT);
    let history = db
        .settings()
        .get(&history_key(bot_id))
        .await?
        .and_then(|v| serde_json::from_value::<Vec<PastRecord>>(v).ok())
        .unwrap_or_default();
    Ok(Stored {
        live,
        draft,
        history,
    })
}

fn conflict(message: impl Into<String>) -> ServiceError {
    ServiceError::rejected(CONFLICT, message)
}

fn invalid(message: impl Into<String>) -> ServiceError {
    ServiceError::rejected(INVALID, message)
}

fn names(schema: &Schema) -> Vec<String> {
    schema.screens.iter().map(|s| s.name.clone()).collect()
}

fn where_is(schema: &Schema, problem: &Problem) -> String {
    match problem.screen.as_deref().and_then(|id| schema.screen(id)) {
        Some(screen) if !screen.name.trim().is_empty() => {
            format!("Экран «{}»: {}", screen.name.trim(), problem.message)
        }
        _ => problem.message.clone(),
    }
}

fn parents(schema: &Schema) -> BTreeMap<String, Vec<String>> {
    let mut trails: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let Some(root) = schema.entries.support.clone() else {
        return trails;
    };
    if schema.screen(&root).is_none() {
        return trails;
    }
    trails.insert(root.clone(), Vec::new());
    let mut queue = std::collections::VecDeque::from([root]);
    while let Some(id) = queue.pop_front() {
        let Some(screen) = schema.screen(&id) else {
            continue;
        };
        let trail = trails.get(&id).cloned().unwrap_or_default();
        for button in screen.rows.iter().flatten() {
            if let screens::Action::Screen { screen: next } = &button.action
                && !trails.contains_key(next)
                && schema.screen(next).is_some()
            {
                let mut longer = trail.clone();
                longer.push(id.clone());
                trails.insert(next.clone(), longer);
                queue.push_back(next.clone());
            }
        }
    }
    trails
}

pub struct BotScreensOps<'a> {
    services: &'a Services,
}

impl<'a> BotScreensOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        BotScreensOps { services }
    }

    pub fn choices(&self) -> Vec<(screens::ScreenRef, String)> {
        let mut choices = Vec::new();
        let extras = self.services.extra_bots();
        let primary = self.services.primary_bot_id();
        for id in primary.into_iter().chain(
            extras
                .iter()
                .map(|bot| bot.bot_id)
                .filter(|id| Some(*id) != primary),
        ) {
            if let Some(live) = self.services.screens_for_bot(Some(id)) {
                for screen in &live.schema.screens {
                    if let Some(target) = screens::ScreenRef::new(id, &screen.id) {
                        choices.push((target, screen.name.clone()));
                    }
                }
            }
        }
        choices
    }

    async fn bots(&self) -> ServiceResult<Vec<BotOption>> {
        let mut bots = Vec::new();
        let list = self.services.multi_bots().list().await?;
        if let Some(bot_id) = self.services.primary_bot_id() {
            let title = list
                .primary
                .as_ref()
                .and_then(|p| p.username.clone())
                .map(|u| format!("@{u}"))
                .unwrap_or_else(|| "Основной бот".to_string());
            bots.push(BotOption {
                bot_id,
                title,
                primary: true,
            });
        }
        for bot in list.bots {
            if bots.iter().any(|b| b.bot_id == bot.bot_id) {
                continue;
            }
            let title = match bot.username {
                Some(username) => format!("{} · @{username}", bot.name),
                None => bot.name,
            };
            bots.push(BotOption {
                bot_id: bot.bot_id,
                title,
                primary: false,
            });
        }
        Ok(bots)
    }

    async fn known(&self, bot_id: Option<i64>) -> ServiceResult<(i64, Vec<BotOption>)> {
        let bots = self.bots().await?;
        let chosen = match bot_id {
            Some(id) => bots.iter().find(|b| b.bot_id == id),
            None => bots.first(),
        };
        match chosen {
            Some(bot) => Ok((bot.bot_id, bots.clone())),
            None => Err(ServiceError::NotFound("бот")),
        }
    }

    fn environment(&self, install: &Install) -> Environment {
        let services = self.services;
        let content = services.bot_content();
        let modules = services.modules();
        Environment {
            documents: content
                .documents
                .iter()
                .map(|d| DocumentOption {
                    id: d.id.clone(),
                    title: d.title.clone(),
                    url: d.absolute(services.settings().public_url.as_deref()),
                })
                .collect(),
            images: content
                .versions
                .keys()
                .map(|slot| ImageOption {
                    slot: *slot,
                    title: slot.title(),
                })
                .collect(),
            modules: ModuleId::ALL
                .into_iter()
                .map(|id| ModuleOption {
                    id,
                    title: id.info().title,
                    enabled: modules.is_enabled(id),
                })
                .collect(),
            english: services.settings().languages.several(),
            support_link: support_url(services),
            tickets: services.settings().support_tickets(),
            variables: VARIABLES.to_vec(),
            variants: Variant::ALL
                .into_iter()
                .map(|id| VariantOption {
                    id,
                    title: id.title(),
                })
                .collect(),
            command: SUPPORT_COMMAND,
            standard: standard::options(services, install),
        }
    }

    pub async fn view(&self, bot_id: Option<i64>) -> ServiceResult<ScreensView> {
        let (bot_id, bots) = self.known(bot_id).await?;
        let mut conn = self.services.store().conn().await?;
        let stored = stored(&mut conn, bot_id).await?;
        let off = conn
            .settings()
            .get(OFF_KEY)
            .await?
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        drop(conn);
        let schema = stored.draft_schema();
        let install = Install::load(self.services).await;
        let (_, problems) = screens::prepare(&schema, &context(self.services, &install));
        let changed = match &stored.live {
            Some(live) => live.schema != schema,
            None => !schema.screens.is_empty(),
        };
        Ok(ScreensView {
            published_screens: self.choices(),
            bot_id,
            bots,
            off,
            live: stored.live.as_ref().map(|l| LiveView {
                rev: l.rev,
                enabled: l.enabled,
                at: l.at,
                schema: l.schema.clone(),
            }),
            draft: DraftView {
                version: stored.draft.as_ref().map_or(0, |d| d.version),
                at: stored.draft.as_ref().map(|d| d.at),
                schema,
                changed,
            },
            history: stored
                .history
                .iter()
                .rev()
                .map(|p| PastView {
                    rev: p.rev,
                    at: p.at,
                    screens: p.schema.screens.len(),
                })
                .collect(),
            next_number: stored.known_top() + 1,
            problems,
            environment: self.environment(&install),
        })
    }

    async fn locked(&self, bot_id: i64) -> ServiceResult<(sn_store::Tx, Stored)> {
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::BotScreens, bot_id).await?;
        let stored = stored(&mut tx, bot_id).await?;
        Ok((tx, stored))
    }

    async fn finish(&self, tx: sn_store::Tx, bot_id: i64) -> ServiceResult<ScreensView> {
        tx.commit().await?;
        self.services.reload().await?;
        self.services.notify_settings_changed().await?;
        self.view(Some(bot_id)).await
    }

    pub async fn save_draft(
        &self,
        bot_id: i64,
        update: &DraftUpdate,
        admin: AdminId,
    ) -> ServiceResult<ScreensView> {
        let (bot_id, _) = self.known(Some(bot_id)).await?;
        let size = serde_json::to_vec(&update.schema)
            .map_err(|e| ServiceError::Internal(e.to_string()))?
            .len();
        if size > screens::DRAFT_BYTES_MAX {
            return Err(invalid(
                "Черновик слишком большой: сократите тексты или число экранов",
            ));
        }
        screens::check_draft(&update.schema).map_err(|p| invalid(p.message))?;
        let (mut tx, stored) = self.locked(bot_id).await?;
        let version = stored.draft.as_ref().map_or(0, |d| d.version);
        if version != update.version {
            return Err(conflict(
                "Черновик уже изменили в другой вкладке или другой администратор. Обновите страницу",
            ));
        }
        let top = stored.known_top();
        let known = stored.known_screens();
        if let Some(screen) =
            update.schema.screens.iter().find(|s| {
                !known.contains(&s.id) && screens::screen_number(&s.id).unwrap_or(0) <= top
            })
        {
            return Err(invalid(format!(
                "Номер экрана {} уже был занят удалённым экраном. Обновите страницу и создайте экран заново",
                screen.id
            )));
        }
        let now = self.services.now();
        let record = DraftRecord {
            format: FORMAT,
            version: version + 1,
            ids: top.max(update.schema.top_number()),
            schema: update.schema.clone(),
            at: now,
        };
        tx.settings()
            .set_as(&draft_key(bot_id), &record, Some(admin))
            .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "settings.bot_screens_draft",
                "settings",
                None,
                json!({
                    "bot_id": bot_id,
                    "screens": names(&update.schema),
                }),
            ))
            .await?;
        self.finish(tx, bot_id).await
    }

    async fn pin_documents(&self, tx: &mut sn_store::Tx) -> ServiceResult<()> {
        tx.lock(LockSpace::Documents, 0).await?;
        let Some(raw) = tx.settings().get(DOCUMENTS_KEY).await? else {
            return Ok(());
        };
        let Ok(list) = serde_json::from_value::<Vec<Document>>(raw) else {
            return Ok(());
        };
        if list.iter().all(|d| !d.id.is_empty()) {
            return Ok(());
        }
        let pinned = with_ids(list);
        tx.settings().set_as(DOCUMENTS_KEY, &pinned, None).await?;
        Ok(())
    }

    pub async fn publish(
        &self,
        bot_id: i64,
        request: &PublishRequest,
        admin: AdminId,
    ) -> ServiceResult<ScreensView> {
        let (bot_id, _) = self.known(Some(bot_id)).await?;
        let install = Install::load(self.services).await;
        let (mut tx, stored) = self.locked(bot_id).await?;
        let version = stored.draft.as_ref().map_or(0, |d| d.version);
        let rev = stored.live.as_ref().map_or(0, |l| l.rev);
        if version != request.version || rev != request.rev {
            return Err(conflict(
                "Пока вы редактировали, черновик или опубликованная версия изменились. Обновите страницу",
            ));
        }
        let Some(draft) = stored.draft.clone() else {
            return Err(invalid("Сначала сохраните черновик"));
        };
        let (cleaned, problems) =
            screens::prepare(&draft.schema, &context(self.services, &install));
        let errors: Vec<&Problem> = problems.iter().filter(|p| p.blocking).collect();
        if let Some(first) = errors.first() {
            let more = if errors.len() > 1 {
                format!(" И ещё ошибок: {}.", errors.len() - 1)
            } else {
                String::new()
            };
            return Err(invalid(format!(
                "Не опубликовано, осталась прежняя версия. {}.{more}",
                where_is(&draft.schema, first).trim_end_matches('.')
            )));
        }
        if cleaned.uses_documents() {
            self.pin_documents(&mut tx).await?;
        }
        let now = self.services.now();
        let mut history = stored.history.clone();
        if let Some(live) = &stored.live {
            history.push(PastRecord {
                rev: live.rev,
                schema: live.schema.clone(),
                at: live.at,
            });
        }
        while history.len() > HISTORY_MAX {
            history.remove(0);
        }
        let rev_max = stored.live.as_ref().map_or(0, |l| l.rev_max) + 1;
        let live = LiveRecord {
            format: FORMAT,
            rev: rev_max,
            rev_max,
            enabled: true,
            schema: cleaned.clone(),
            at: now,
        };
        let draft = DraftRecord {
            format: FORMAT,
            version: draft.version + 1,
            ids: draft.ids.max(cleaned.top_number()),
            schema: cleaned.clone(),
            at: now,
        };
        tx.settings()
            .set_as(&history_key(bot_id), &history, Some(admin))
            .await?;
        tx.settings()
            .set_as(&live_key(bot_id), &live, Some(admin))
            .await?;
        tx.settings()
            .set_as(&draft_key(bot_id), &draft, Some(admin))
            .await?;
        let support = cleaned
            .entries
            .support
            .as_deref()
            .and_then(|id| cleaned.screen(id))
            .map(|s| s.name.clone());
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "settings.bot_screens_published",
                "settings",
                None,
                json!({
                    "bot_id": bot_id,
                    "revision": rev_max,
                    "screens": names(&cleaned),
                    "support_screen": support,
                }),
            ))
            .await?;
        self.finish(tx, bot_id).await
    }

    pub async fn rollback(
        &self,
        bot_id: i64,
        request: &RollbackRequest,
        admin: AdminId,
    ) -> ServiceResult<ScreensView> {
        let (bot_id, _) = self.known(Some(bot_id)).await?;
        let (mut tx, stored) = self.locked(bot_id).await?;
        let Some(live) = stored.live.clone() else {
            return Err(invalid("Экраны ещё не публиковались"));
        };
        if live.rev != request.rev {
            return Err(conflict(
                "Опубликованная версия уже изменилась. Обновите страницу",
            ));
        }
        let mut history = stored.history.clone();
        let Some(past) = history.pop() else {
            return Err(invalid("Прошлых версий нет"));
        };
        let restored = LiveRecord {
            format: FORMAT,
            rev: past.rev,
            rev_max: live.rev_max.max(live.rev),
            enabled: live.enabled,
            schema: past.schema.clone(),
            at: self.services.now(),
        };
        tx.settings()
            .set_as(&history_key(bot_id), &history, Some(admin))
            .await?;
        tx.settings()
            .set_as(&live_key(bot_id), &restored, Some(admin))
            .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "settings.bot_screens_rolled_back",
                "settings",
                None,
                json!({
                    "bot_id": bot_id,
                    "revision": past.rev,
                    "replaced": live.rev,
                }),
            ))
            .await?;
        self.finish(tx, bot_id).await
    }

    pub async fn set_enabled(
        &self,
        bot_id: i64,
        enabled: bool,
        admin: AdminId,
    ) -> ServiceResult<ScreensView> {
        let (bot_id, _) = self.known(Some(bot_id)).await?;
        let (mut tx, stored) = self.locked(bot_id).await?;
        let Some(mut live) = stored.live.clone() else {
            return Err(invalid("Сначала опубликуйте экраны"));
        };
        if live.enabled == enabled {
            drop(tx);
            return self.view(Some(bot_id)).await;
        }
        live.enabled = enabled;
        tx.settings()
            .set_as(&live_key(bot_id), &live, Some(admin))
            .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "settings.bot_screens_switched",
                "settings",
                None,
                json!({ "bot_id": bot_id, "enabled": enabled }),
            ))
            .await?;
        self.finish(tx, bot_id).await
    }

    pub async fn set_off(
        &self,
        bot_id: Option<i64>,
        off: bool,
        admin: AdminId,
    ) -> ServiceResult<ScreensView> {
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::BotScreens, 0).await?;
        let was = tx
            .settings()
            .get(OFF_KEY)
            .await?
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if was != off {
            tx.settings().set(OFF_KEY, &json!(off), Some(admin)).await?;
            tx.audit()
                .record(&Actor::Admin(admin).audit(
                    "settings.bot_screens_emergency",
                    "settings",
                    None,
                    json!({ "off": off }),
                ))
                .await?;
        }
        tx.commit().await?;
        self.services.reload().await?;
        self.services.notify_settings_changed().await?;
        self.view(bot_id).await
    }

    pub async fn preview(
        &self,
        bot_id: i64,
        request: &PreviewRequest,
    ) -> ServiceResult<PreviewView> {
        self.known(Some(bot_id)).await?;
        screens::check_draft(&request.schema).map_err(|p| invalid(p.message))?;
        let install = Install::load(self.services).await;
        let (schema, problems) =
            screens::prepare(&request.schema, &context(self.services, &install));
        let locale = self.services.locale_of(request.locale);
        let base = base_facts(self.services, locale);
        let trial = {
            let settings = self.services.settings();
            request
                .variant
                .trial(&settings.trial, settings.multi_subscriptions)
        };
        let (mut facts, mut values) = request.variant.facts(&base, trial);
        facts.standard = Some(standard::preview(
            self.services,
            locale,
            &install,
            request.variant,
            &facts,
        ));
        values.unavailable = self
            .services
            .bot_content_in(locale)
            .content
            .text("screens.unavailable", &[]);
        let content = self.services.bot_content();
        let photos = &content.versions;
        let trails = parents(&schema);
        let screens = schema
            .screens
            .iter()
            .map(|screen| {
                let back = trails.get(&screen.id).cloned().unwrap_or_default();
                let rendered = screens::render(&schema, 0, screen, &back, locale, &facts, &values);
                let photo = rendered
                    .image
                    .is_some_and(|slot| photos.contains_key(&slot))
                    && sn_domain::bot_content::visible_len(&rendered.text)
                        <= sn_domain::bot_content::CAPTION_MAX;
                PreviewScreen {
                    id: screen.id.clone(),
                    name: screen.name.clone(),
                    back,
                    rendered,
                    photo,
                }
            })
            .collect();
        Ok(PreviewView {
            variant: request.variant,
            problems,
            screens,
        })
    }
}

#[cfg(test)]
mod tests;
