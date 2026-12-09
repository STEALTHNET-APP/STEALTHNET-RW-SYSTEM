use super::SupportOps;
use crate::error::ServiceResult;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::ids::{AdminId, TicketId};
use sn_domain::module::ModuleId;
use sn_domain::paging::{Page, PageRequest};
use sn_domain::support::{
    AiState, MessageAuthor, Ticket, TicketAi, TicketFilter, TicketMessage, TicketOrder,
    TicketStatus,
};
use sn_modules::catalog::support_queue::store::{self as claims, Claim};
use sn_modules::catalog::support_queue::{QueueRules, Settings, schedule};
use sn_store::{Db, QueueAdmin, QueueMark, TicketCounts, TicketListItem};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Filter(TicketFilter),
    Mine,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThreadQueue {
    pub claimed_by: Option<QueueAdmin>,
    pub due_at: Option<DateTime<Utc>>,
    pub late: bool,
    pub first_reply_at: Option<DateTime<Utc>>,
    pub rules: QueueRules,
}

#[derive(Debug, Clone)]
pub struct QueueList {
    pub items: Page<TicketListItem>,
    pub counts: TicketCounts,
    pub rules: QueueRules,
}

fn person(claim: Claim) -> QueueAdmin {
    QueueAdmin {
        id: claim.admin_id,
        email: claim.email,
    }
}

fn by_robot(ai_on: bool, ai: Option<&TicketAi>) -> bool {
    ai_on && ai.is_some_and(|ai| ai.state == AiState::Active)
}

impl SupportOps<'_> {
    pub fn queue_on(&self) -> bool {
        self.services.modules().is_enabled(ModuleId::SupportQueue)
    }

    fn queue_settings(&self) -> Settings {
        Settings::of(&self.services.modules().config(ModuleId::SupportQueue))
    }

    fn due(&self, settings: &Settings, since: DateTime<Utc>) -> DateTime<Utc> {
        settings.due(since, self.services.settings().remna_offset())
    }

    pub async fn queue_list(
        &self,
        scope: Scope,
        viewer: AdminId,
        order: TicketOrder,
        page: PageRequest,
        after_id: Option<TicketId>,
        query: Option<&str>,
    ) -> ServiceResult<QueueList> {
        let mut conn = self.services.store().conn().await?;
        let mut items = match scope {
            Scope::Filter(filter) => {
                conn.tickets()
                    .list_view(filter, order, page, after_id, query)
                    .await?
            }
            Scope::Mine => {
                conn.tickets()
                    .list_claimed(viewer, order, page, after_id, query)
                    .await?
            }
        };
        let mut counts = conn.tickets().counts().await?;
        counts.mine = Some(claims::mine(&mut conn, viewer).await?);
        let ids: Vec<TicketId> = items.items.iter().map(|item| item.ticket.id).collect();
        let mut taken: HashMap<TicketId, Claim> =
            claims::claims(&mut conn, &ids).await?.into_iter().collect();
        drop(conn);
        let settings = self.queue_settings();
        let ai_on = self.services.modules().is_enabled(ModuleId::Ai);
        let now = self.services.now();
        for item in &mut items.items {
            let due_at = item
                .waiting_since
                .filter(|_| !by_robot(ai_on, item.ai.as_ref()))
                .map(|since| self.due(&settings, since));
            let claim = taken.remove(&item.ticket.id);
            item.queue = Some(QueueMark {
                claimed_by: claim
                    .filter(|_| item.ticket.status == TicketStatus::Open)
                    .map(person),
                due_at,
                late: due_at.is_some_and(|due| schedule::is_late(due, now)),
            });
        }
        Ok(QueueList {
            items,
            counts,
            rules: QueueRules::from(&settings),
        })
    }

    pub(super) async fn thread_queue(
        &self,
        db: &mut impl Db,
        ticket: &Ticket,
        messages: &[TicketMessage],
        ai: Option<&TicketAi>,
    ) -> ServiceResult<ThreadQueue> {
        let settings = self.queue_settings();
        let claimed_by = claims::claim_of(db, ticket.id)
            .await?
            .filter(|_| ticket.status == TicketStatus::Open)
            .map(person);
        let waiting = claims::waiting_since(db, ticket.id).await?;
        let ai_on = self.services.modules().is_enabled(ModuleId::Ai);
        let due_at = waiting
            .filter(|_| !by_robot(ai_on, ai))
            .map(|since| self.due(&settings, since));
        let now = self.services.now();
        Ok(ThreadQueue {
            claimed_by,
            due_at,
            late: due_at.is_some_and(|due| schedule::is_late(due, now)),
            first_reply_at: messages
                .iter()
                .find(|m| matches!(m.author, MessageAuthor::Support | MessageAuthor::Ai))
                .map(|m| m.created_at),
            rules: QueueRules::from(&settings),
        })
    }
}
