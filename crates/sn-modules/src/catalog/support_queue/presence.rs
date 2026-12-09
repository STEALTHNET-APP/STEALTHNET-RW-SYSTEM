use sn_domain::ids::{AdminId, TicketId};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const PRESENCE_TTL: Duration = Duration::from_secs(45);
const MAX_TICKETS: usize = 10_000;

type Seen = HashMap<i64, HashMap<i64, Instant>>;

#[derive(Default)]
pub struct Presence {
    seen: Mutex<Seen>,
}

fn prune(seen: &mut Seen, now: Instant) {
    seen.retain(|_, viewers| {
        viewers.retain(|_, at| now.saturating_duration_since(*at) < PRESENCE_TTL);
        !viewers.is_empty()
    });
}

impl Presence {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub fn touch(&self, ticket: TicketId, admin: AdminId, now: Instant) -> Vec<AdminId> {
        let mut seen = self.seen();
        prune(&mut seen, now);
        if seen.len() < MAX_TICKETS || seen.contains_key(&ticket.0) {
            seen.entry(ticket.0).or_default().insert(admin.0, now);
        }
        let mut others: Vec<AdminId> = seen
            .get(&ticket.0)
            .map(|viewers| {
                viewers
                    .keys()
                    .filter(|id| **id != admin.0)
                    .map(|id| AdminId(*id))
                    .collect()
            })
            .unwrap_or_default();
        others.sort_by_key(|id| id.0);
        others
    }

    pub fn leave(&self, ticket: TicketId, admin: AdminId) {
        let mut seen = self.seen();
        if let Some(viewers) = seen.get_mut(&ticket.0) {
            viewers.remove(&admin.0);
            if viewers.is_empty() {
                seen.remove(&ticket.0);
            }
        }
    }
}
