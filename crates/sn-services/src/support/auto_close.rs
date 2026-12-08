use super::{SupportOps, tell_client};
use crate::Actor;
use crate::error::ServiceResult;
use chrono::Duration;
use serde::Serialize;
use sn_domain::ids::TicketId;
use sn_domain::settings::{AutoClose, keys};
use sn_domain::support::MessageAuthor;
use sn_store::{Db, NewReply};

pub const AUTO_CLOSED_AUDIT: &str = "ticket.auto_closed";
const QUIET_BATCH: i64 = 500;
const NOTIFY_BATCH: i64 = 100;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct AutoClosed {
    pub quiet: usize,
    pub notified: usize,
}

fn audit_details(closed: &[TicketId], days: u32, notified: bool) -> serde_json::Value {
    serde_json::json!({
        "count": closed.len(),
        "days": days,
        "notified": notified,
        "tickets": closed.iter().map(|id| id.0).collect::<Vec<_>>(),
    })
}

impl SupportOps<'_> {
    async fn auto_close_setting(&self) -> ServiceResult<AutoClose> {
        let mut conn = self.services.store().conn().await?;
        let saved = conn.settings().get(keys::SUPPORT_AUTO_CLOSE).await?;
        Ok(saved
            .and_then(|value| match serde_json::from_value::<AutoClose>(value) {
                Ok(setting) => Some(setting),
                Err(err) => {
                    tracing::warn!(error = %err, "настройка автозакрытия обращений не разобрана");
                    None
                }
            })
            .unwrap_or_default())
    }

    pub async fn auto_close(&self) -> ServiceResult<AutoClosed> {
        let setting = self.auto_close_setting().await?;
        if !setting.on() {
            return Ok(AutoClosed::default());
        }
        let wait = Duration::days(i64::from(setting.days));
        let idle_before = self.services.now() - wait;
        let stale_before = setting.since.map(|since| since - wait);
        let mut report = AutoClosed::default();
        if let Some(stale_before) = stale_before {
            let mut tx = self.services.store().begin().await?;
            let closed = tx
                .tickets()
                .close_idle_quietly(idle_before, stale_before, QUIET_BATCH)
                .await?;
            if !closed.is_empty() {
                tx.audit()
                    .record(&Actor::System.audit(
                        AUTO_CLOSED_AUDIT,
                        "ticket",
                        None,
                        audit_details(&closed, setting.days, false),
                    ))
                    .await?;
            }
            tx.commit().await?;
            report.quiet = closed.len();
        }
        let candidates = {
            let mut conn = self.services.store().conn().await?;
            conn.tickets()
                .idle(idle_before, stale_before, NOTIFY_BATCH)
                .await?
        };
        let body = setting.message();
        let mut notified = Vec::new();
        for id in candidates {
            let mut tx = self.services.store().begin().await?;
            let Some(ticket) = tx.tickets().lock_idle(id, idle_before).await? else {
                tx.rollback().await?;
                continue;
            };
            tx.tickets()
                .reply(&NewReply {
                    ticket_id: id,
                    author: MessageAuthor::System,
                    admin_id: None,
                    body: body.clone(),
                    attachments: Vec::new(),
                    close: true,
                })
                .await?;
            tell_client(&mut tx, &ticket, &body, true, &[]).await?;
            tx.commit().await?;
            notified.push(id);
        }
        if !notified.is_empty() {
            let mut conn = self.services.store().conn().await?;
            conn.audit()
                .record(&Actor::System.audit(
                    AUTO_CLOSED_AUDIT,
                    "ticket",
                    None,
                    audit_details(&notified, setting.days, true),
                ))
                .await?;
        }
        report.notified = notified.len();
        Ok(report)
    }
}
