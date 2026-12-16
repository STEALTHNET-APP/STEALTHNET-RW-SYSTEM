use super::{ExtModulesOps, rejected};
use crate::alert_channels::Tap;
use crate::error::{ServiceError, ServiceResult};
use crate::limits::rules;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::{AdminPrincipal, Permission};
use sn_domain::alerts::AlertKind;
use sn_domain::ids::ClientId;
use sn_store::Db;

pub const TITLE_MAX: usize = 200;
pub const SOURCE_MAX: usize = 100;
pub const NOTE_MAX: usize = 300;
pub const NOTE_KEEP_DAYS: i64 = 7;
const PRIZE: &str = "prize";
const EVENTS: [&str; 2] = ["won", "contacts"];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AlertRequest {
    pub kind: String,
    pub event: String,
    pub reference: String,
    pub client_id: ClientId,
    pub title: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertStatus {
    Accepted,
    Duplicate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AlertResult {
    pub reference: String,
    pub event: String,
    pub status: AlertStatus,
    pub listening: bool,
}

fn wrong(message: impl Into<String>) -> ServiceError {
    rejected("alert.invalid", message)
}

fn text(raw: Option<&str>, name: &str, max: usize) -> ServiceResult<Option<String>> {
    let flat = raw
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if flat.chars().count() > max {
        return Err(wrong(format!("{name} — не длиннее {max} символов")));
    }
    Ok((!flat.is_empty()).then_some(flat))
}

impl ExtModulesOps<'_> {
    pub async fn alert(
        &self,
        principal: &AdminPrincipal,
        request: &AlertRequest,
    ) -> ServiceResult<AlertResult> {
        let module = self.reward_module(principal).await?;
        if !principal.can(Permission::ClientsRead) {
            return Err(ServiceError::Forbidden);
        }
        if request.kind != PRIZE {
            return Err(wrong("kind — только prize"));
        }
        if !EVENTS.contains(&request.event.as_str()) {
            return Err(wrong("event — won или contacts"));
        }
        let reference = super::rewards::reference_of(&request.reference)?;
        let title = text(Some(&request.title), "название приза", TITLE_MAX)?
            .ok_or_else(|| wrong("напишите название приза"))?;
        let source = text(request.source.as_deref(), "источник", SOURCE_MAX)?
            .unwrap_or_else(|| module.manifest.name.clone());
        let note = text(request.note.as_deref(), "примечание", NOTE_MAX)?;
        self.services
            .limits()
            .hit(rules::MODULE_ALERTS, module.id())
            .await?;
        let now = self.services.now();
        let at = request
            .at
            .filter(|at| *at <= now && *at > now - Duration::days(30))
            .unwrap_or(now);
        let mut conn = self.services.store().conn().await?;
        match conn.clients().get(request.client_id).await {
            Ok(_) => {}
            Err(err) if err.is_not_found() => {
                return Err(rejected(
                    "alert.client",
                    format!("клиента №{} нет в панели", request.client_id.0),
                ));
            }
            Err(err) => return Err(err.into()),
        }
        let fresh: Option<i64> = sqlx::query_scalar(
            "INSERT INTO ext_module_alerts (module_id, reference, event, client_id, title, source, note, happened_at, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
             ON CONFLICT (module_id, reference, event) DO NOTHING RETURNING id",
        )
        .bind(module.id())
        .bind(&reference)
        .bind(&request.event)
        .bind(request.client_id.0)
        .bind(&title)
        .bind(&source)
        .bind(&note)
        .bind(at)
        .bind(now)
        .fetch_optional(conn.conn())
        .await?;
        drop(conn);
        let group = self.services.alerts().config().await?;
        let listening = Tap::load(self.services, &group)
            .await?
            .hears(&group, AlertKind::Prizes);
        Ok(AlertResult {
            reference,
            event: request.event.clone(),
            status: match fresh {
                Some(_) => AlertStatus::Accepted,
                None => AlertStatus::Duplicate,
            },
            listening,
        })
    }
}
