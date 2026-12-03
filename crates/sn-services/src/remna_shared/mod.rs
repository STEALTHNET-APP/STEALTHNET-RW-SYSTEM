use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::remna_sync::same_user;
use crate::remna_transfer::Pace;
use crate::remna_transfer::remna::{panel_down, retry};
use crate::services::Services;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sn_domain::ids::{AdminId, RemnaUserId, SquadId};
use sn_domain::settings::{keys, link_domain};
use sn_domain::subscription::RemnaLink;
use sn_remnawave::{
    BULK_LIMIT, BulkUpdateRequest, BulkUserFields, RemnaUser, RemnawaveApi, UsersStreamQuery,
};
use sn_store::{Db, LockSpace};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use uuid::Uuid;

#[cfg(test)]
mod tests;

pub const LINK_INVALID: &str = "remna_shared.link_domain";
pub const SQUAD_GONE: &str = "remna_shared.squad_gone";
pub const MOVE_RUNNING: &str = "remna_shared.move_running";
pub const MOVE_OFF: &str = "remna_shared.move_off";
pub const AUDIT_SETTINGS: &str = "settings.remnawave_shared";
pub const AUDIT_MOVE_STARTED: &str = "remna.squad_move.started";
pub const AUDIT_MOVE_FINISHED: &str = "remna.squad_move.finished";

const MOVE_KEY: &str = "remna_shared.move";
const EXAMPLES: usize = 5;

fn stale_after() -> Duration {
    Duration::minutes(3)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnSquads {
    all: BTreeSet<Uuid>,
}

impl OwnSquads {
    pub fn new(panel: SquadId, tariffs: impl IntoIterator<Item = Uuid>) -> Self {
        let mut all: BTreeSet<Uuid> = tariffs.into_iter().collect();
        all.insert(panel.0);
        OwnSquads { all }
    }

    pub async fn load(services: &Services) -> ServiceResult<Option<Self>> {
        let Some(panel) = services.settings().shared_remna.external_squad else {
            return Ok(None);
        };
        let mut conn = services.store().conn().await?;
        let tariffs = tariff_squads(&mut conn).await?;
        Ok(Some(OwnSquads::new(panel, tariffs.into_values())))
    }

    pub fn holds(&self, squad: Option<Uuid>) -> bool {
        squad.is_some_and(|s| self.all.contains(&s))
    }

    pub fn owns(&self, user: &RemnaUser) -> bool {
        self.holds(user.external_squad_uuid)
    }

    pub fn foreign(&self, user: &RemnaUser) -> bool {
        user.external_squad_uuid
            .is_some_and(|s| !self.all.contains(&s))
    }
}

async fn tariff_squads(db: &mut impl Db) -> ServiceResult<HashMap<i64, Uuid>> {
    let rows: Vec<(i64, Uuid)> = sqlx::query_as(
        "SELECT id, external_squad_uuid FROM tariffs WHERE external_squad_uuid IS NOT NULL",
    )
    .fetch_all(db.conn())
    .await?;
    Ok(rows.into_iter().collect())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SquadOption {
    pub uuid: SquadId,
    pub name: String,
    pub members: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TariffSquad {
    pub id: i64,
    pub name: String,
    pub squad: SquadId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SharedView {
    pub external_squad: Option<SquadId>,
    pub link_domain: Option<String>,
    pub squads: Option<Vec<SquadOption>>,
    pub squads_error: Option<String>,
    pub tariffs: Vec<TariffSquad>,
    pub linked: i64,
    pub moving: Option<MoveView>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct SharedInput {
    #[serde(default)]
    pub external_squad: Option<SquadId>,
    #[serde(default)]
    pub link_domain: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveStage {
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveReport {
    pub stage: MoveStage,
    pub squad: SquadId,
    pub started_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub finished_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub admin: Option<AdminId>,
    #[serde(default)]
    pub scanned: u64,
    #[serde(default)]
    pub ours: u64,
    #[serde(default)]
    pub moved: u64,
    #[serde(default)]
    pub already: u64,
    #[serde(default)]
    pub foreign: u64,
    #[serde(default)]
    pub changed: u64,
    #[serde(default)]
    pub missing: u64,
    #[serde(default)]
    pub failed: u64,
    #[serde(default)]
    pub examples: Vec<String>,
    #[serde(default)]
    pub error: Option<String>,
}

impl MoveReport {
    fn example(&mut self, text: String) {
        if self.examples.len() < EXAMPLES {
            self.examples.push(text);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MoveView {
    #[serde(flatten)]
    pub report: MoveReport,
    pub interrupted: bool,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct OwnRow {
    id: i64,
    remna_user_id: i64,
    remna_username: Option<String>,
    short_uuid: Option<String>,
    tariff_squad: Option<Uuid>,
}

fn squad_gone(squad: SquadId) -> ServiceError {
    ServiceError::rejected(
        SQUAD_GONE,
        format!("Внешнего сквада {squad} нет в Remnawave. Обновите список и выберите сквад заново"),
    )
}

async fn stored(db: &mut impl Db) -> ServiceResult<Option<MoveReport>> {
    Ok(db
        .bot_state()
        .get(MOVE_KEY)
        .await?
        .and_then(|value| serde_json::from_value(value).ok()))
}

async fn store(db: &mut impl Db, report: &MoveReport) -> ServiceResult<()> {
    let value = serde_json::to_value(report).map_err(|e| ServiceError::Internal(e.to_string()))?;
    db.bot_state().set(MOVE_KEY, &value).await?;
    Ok(())
}

pub struct RemnaShared<'a> {
    services: &'a Services,
    pace: Pace,
}

impl<'a> RemnaShared<'a> {
    pub fn new(services: &'a Services) -> Self {
        RemnaShared {
            services,
            pace: Pace::default(),
        }
    }

    pub fn with_pace(self, pace: Pace) -> Self {
        RemnaShared { pace, ..self }
    }

    pub async fn squads(&self) -> ServiceResult<Vec<SquadOption>> {
        let remna = self.services.remna()?;
        let mut list = remna.external_squads().await?.external_squads;
        list.sort_by(|a, b| {
            a.view_position
                .cmp(&b.view_position)
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(list
            .into_iter()
            .map(|squad| SquadOption {
                uuid: SquadId(squad.uuid),
                name: squad.name,
                members: squad.info.members_count,
            })
            .collect())
    }

    pub async fn view(&self) -> ServiceResult<SharedView> {
        let shared = self.services.settings().shared_remna.clone();
        let (squads, squads_error) = match self.squads().await {
            Ok(list) => (Some(list), None),
            Err(err) => (None, Some(err.to_string())),
        };
        let mut conn = self.services.store().conn().await?;
        let tariffs: Vec<(i64, String, Uuid)> = sqlx::query_as(
            "SELECT id, name, external_squad_uuid FROM tariffs \
             WHERE external_squad_uuid IS NOT NULL AND deleted_at IS NULL ORDER BY sort, id",
        )
        .fetch_all(conn.conn())
        .await?;
        let linked: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM subscriptions WHERE remna_user_id IS NOT NULL",
        )
        .fetch_one(conn.conn())
        .await?;
        let moving = stored(&mut conn).await?.map(|report| self.view_of(report));
        Ok(SharedView {
            external_squad: shared.external_squad,
            link_domain: shared.link_domain,
            squads,
            squads_error,
            tariffs: tariffs
                .into_iter()
                .map(|(id, name, squad)| TariffSquad {
                    id,
                    name,
                    squad: SquadId(squad),
                })
                .collect(),
            linked,
            moving,
        })
    }

    pub async fn update(&self, input: &SharedInput, admin: AdminId) -> ServiceResult<SharedView> {
        let link = link_domain(input.link_domain.as_deref().unwrap_or(""))
            .map_err(|reason| ServiceError::rejected(LINK_INVALID, reason))?;
        let current = self.services.settings().shared_remna.clone();
        let next = current.switched(input.external_squad, link);
        if next.same_choice(&current) {
            return self.view().await;
        }
        let mut squad_name: Option<String> = None;
        if let Some(squad) = next.external_squad {
            let remna = self.services.remna()?;
            let known = remna.external_squads().await?;
            let Some(found) = known.external_squads.iter().find(|s| s.uuid == squad.0) else {
                return Err(squad_gone(squad));
            };
            squad_name = Some(found.name.clone());
        }
        let mut tx = self.services.store().begin().await?;
        tx.settings()
            .set_as(keys::REMNA_SHARED, &next, Some(admin))
            .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                AUDIT_SETTINGS,
                "settings",
                None,
                json!({
                    "from": { "external_squad": current.external_squad, "link_domain": current.link_domain },
                    "to": { "external_squad": next.external_squad, "link_domain": next.link_domain },
                    "squad_name": squad_name,
                }),
            ))
            .await?;
        tx.commit().await?;
        self.services.reload().await?;
        self.services.notify_settings_changed().await?;
        self.view().await
    }

    fn view_of(&self, report: MoveReport) -> MoveView {
        let interrupted = report.stage == MoveStage::Running
            && self.services.now() - report.updated_at > stale_after();
        MoveView {
            report,
            interrupted,
        }
    }

    pub async fn move_status(&self) -> ServiceResult<Option<MoveView>> {
        let mut conn = self.services.store().conn().await?;
        Ok(stored(&mut conn).await?.map(|report| self.view_of(report)))
    }

    async fn begin(&self, admin: AdminId) -> ServiceResult<MoveReport> {
        let Some(squad) = self.services.settings().shared_remna.external_squad else {
            return Err(ServiceError::rejected(
                MOVE_OFF,
                "Сначала выберите внешний сквад панели и сохраните настройку",
            ));
        };
        let remna = self.services.remna()?;
        let known = remna.external_squads().await?;
        if !known.external_squads.iter().any(|s| s.uuid == squad.0) {
            return Err(squad_gone(squad));
        }
        let now = self.services.now();
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::RemnaShared, 0).await?;
        if let Some(current) = stored(&mut tx).await?
            && current.stage == MoveStage::Running
            && now - current.updated_at <= stale_after()
        {
            tx.rollback().await?;
            return Err(ServiceError::rejected(
                MOVE_RUNNING,
                "Перевод подписок уже идёт. Дождитесь итога",
            ));
        }
        let report = MoveReport {
            stage: MoveStage::Running,
            squad,
            started_at: now,
            updated_at: now,
            finished_at: None,
            admin: Some(admin),
            scanned: 0,
            ours: 0,
            moved: 0,
            already: 0,
            foreign: 0,
            changed: 0,
            missing: 0,
            failed: 0,
            examples: Vec::new(),
            error: None,
        };
        store(&mut tx, &report).await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                AUDIT_MOVE_STARTED,
                "settings",
                None,
                json!({ "squad": squad }),
            ))
            .await?;
        tx.commit().await?;
        Ok(report)
    }

    pub async fn start_move(&self, admin: AdminId) -> ServiceResult<MoveView> {
        let report = self.begin(admin).await?;
        let services = self.services.clone();
        let pace = self.pace;
        tokio::spawn(async move {
            let ops = RemnaShared::new(&services).with_pace(pace);
            if let Err(err) = ops.execute(report).await {
                tracing::warn!(error = %err, "перевод подписок во внешний сквад не записал итог");
            }
        });
        self.move_status()
            .await?
            .ok_or(ServiceError::NotFound("перевод подписок"))
    }

    pub async fn move_now(&self, admin: AdminId) -> ServiceResult<MoveReport> {
        let report = self.begin(admin).await?;
        self.execute(report).await
    }

    async fn execute(&self, mut report: MoveReport) -> ServiceResult<MoveReport> {
        let result = self.walk(&mut report).await;
        let now = self.services.now();
        report.updated_at = now;
        report.finished_at = Some(now);
        match result {
            Ok(()) => report.stage = MoveStage::Done,
            Err(err) => {
                report.stage = MoveStage::Failed;
                report.error = Some(format!(
                    "Перевод остановился: {err}. Переведённые подписки останутся в скваде, нажмите кнопку ещё раз"
                ));
            }
        }
        let actor = report.admin.map_or(Actor::System, Actor::Admin);
        let mut tx = self.services.store().begin().await?;
        store(&mut tx, &report).await?;
        tx.audit()
            .record(&actor.audit(
                AUDIT_MOVE_FINISHED,
                "settings",
                None,
                json!({
                    "squad": report.squad,
                    "stage": report.stage,
                    "moved": report.moved,
                    "already": report.already,
                    "foreign": report.foreign,
                    "changed": report.changed,
                    "missing": report.missing,
                    "failed": report.failed,
                }),
            ))
            .await?;
        tx.commit().await?;
        Ok(report)
    }

    async fn heartbeat(&self, report: &mut MoveReport) -> ServiceResult<()> {
        report.updated_at = self.services.now();
        let mut conn = self.services.store().conn().await?;
        store(&mut conn, report).await
    }

    async fn walk(&self, report: &mut MoveReport) -> ServiceResult<()> {
        let remna = self.services.remna()?;
        let tariffs = {
            let mut conn = self.services.store().conn().await?;
            tariff_squads(&mut conn).await?
        };
        let own = OwnSquads::new(report.squad, tariffs.values().copied());
        let former: HashSet<Uuid> = self
            .services
            .settings()
            .shared_remna
            .former
            .iter()
            .map(|s| s.0)
            .collect();
        let mut seen: HashSet<i64> = HashSet::new();
        let mut pending: BTreeMap<Uuid, Vec<RemnaUserId>> = BTreeMap::new();
        let mut cursor: Option<String> = None;
        let mut cursors: HashSet<String> = HashSet::new();
        loop {
            let query = UsersStreamQuery {
                cursor: cursor.clone(),
                size: Some(self.pace.page.clamp(1, 1000)),
                ..UsersStreamQuery::default()
            };
            let page = retry(&self.pace, || remna.stream_users(&query)).await?;
            report.scanned += page.users.len() as u64;
            let rows = self.own_rows(&page.users).await?;
            for user in &page.users {
                let Some(row) = rows.get(&user.id.0) else {
                    continue;
                };
                seen.insert(row.id);
                let link = RemnaLink {
                    user_id: RemnaUserId(row.remna_user_id),
                    username: row.remna_username.clone().unwrap_or_default(),
                    short_uuid: row.short_uuid.clone(),
                };
                if !same_user(&link, user) {
                    report.changed += 1;
                    report.example(format!(
                        "Подписка №{}: под номером {} в Remnawave теперь другой пользователь, {}",
                        row.id, user.id.0, user.username
                    ));
                    continue;
                }
                report.ours += 1;
                let target = row.tariff_squad.unwrap_or(report.squad.0);
                match user.external_squad_uuid {
                    Some(current) if current == target => report.already += 1,
                    Some(current) if own.foreign(user) && !former.contains(&current) => {
                        report.foreign += 1;
                        report.example(format!(
                            "Подписка №{}: пользователь {} в скваде другой панели, не тронут",
                            row.id, user.username
                        ));
                    }
                    _ => pending.entry(target).or_default().push(user.id),
                }
            }
            for (squad, ids) in pending.iter_mut() {
                while ids.len() >= BULK_LIMIT {
                    let chunk: Vec<RemnaUserId> = ids.drain(..BULK_LIMIT).collect();
                    self.flush(&*remna, *squad, chunk, report).await?;
                }
            }
            self.heartbeat(report).await?;
            match page.next_cursor {
                Some(next) if page.has_more && cursors.insert(next.clone()) => {
                    cursor = Some(next);
                }
                _ => break,
            }
            if !self.pace.pause.is_zero() {
                tokio::time::sleep(self.pace.pause).await;
            }
        }
        for (squad, ids) in std::mem::take(&mut pending) {
            for chunk in ids.chunks(BULK_LIMIT) {
                self.flush(&*remna, squad, chunk.to_vec(), report).await?;
            }
        }
        let linked: i64 = {
            let mut conn = self.services.store().conn().await?;
            sqlx::query_scalar("SELECT count(*) FROM subscriptions WHERE remna_user_id IS NOT NULL")
                .fetch_one(conn.conn())
                .await?
        };
        report.missing = u64::try_from(linked)
            .unwrap_or(0)
            .saturating_sub(seen.len() as u64);
        Ok(())
    }

    async fn own_rows(&self, users: &[RemnaUser]) -> ServiceResult<HashMap<i64, OwnRow>> {
        if users.is_empty() {
            return Ok(HashMap::new());
        }
        let ids: Vec<i64> = users.iter().map(|u| u.id.0).collect();
        let mut conn = self.services.store().conn().await?;
        let rows: Vec<OwnRow> = sqlx::query_as(
            "SELECT s.id, s.remna_user_id, s.remna_username, s.short_uuid, t.external_squad_uuid AS tariff_squad \
             FROM subscriptions s LEFT JOIN tariffs t ON t.id = s.tariff_id \
             WHERE s.remna_user_id = ANY($1) ORDER BY s.id",
        )
        .bind(&ids)
        .fetch_all(conn.conn())
        .await?;
        let mut out = HashMap::new();
        for row in rows {
            out.entry(row.remna_user_id).or_insert(row);
        }
        Ok(out)
    }

    async fn flush(
        &self,
        remna: &dyn RemnawaveApi,
        squad: Uuid,
        ids: Vec<RemnaUserId>,
        report: &mut MoveReport,
    ) -> ServiceResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let request = BulkUpdateRequest {
            user_ids: ids,
            fields: BulkUserFields {
                external_squad_uuid: Some(Some(squad)),
                ..BulkUserFields::default()
            },
        };
        let count = request.user_ids.len() as u64;
        match retry(&self.pace, || remna.bulk_update_users(&request)).await {
            Ok(()) => {
                report.moved += count;
                Ok(())
            }
            Err(err) if panel_down(&err) => {
                report.failed += count;
                Err(err.into())
            }
            Err(err) => {
                report.failed += count;
                report.example(format!("Remnawave не перевела {count} подписок: {err}"));
                Ok(())
            }
        }
    }
}
