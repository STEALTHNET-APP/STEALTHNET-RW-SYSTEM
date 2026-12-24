use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use serde::Serialize;
use serde_json::{Value, json};
use sn_domain::counters::{Counter, Counters};
use sn_domain::ids::AdminId;
use sn_domain::settings::keys;
use sn_store::Db;

pub const INVALID: &str = "counters.invalid";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CountersView {
    #[serde(flatten)]
    pub counters: Counters,
    pub own_site: bool,
}

fn places(counter: &Counter) -> Value {
    let mut out = Vec::new();
    if counter.landing {
        out.push("landing");
    }
    if counter.cabinet {
        out.push("cabinet");
    }
    json!(out)
}

fn details(counters: &Counters) -> Value {
    let mut out = json!({ "ask_consent": counters.ask_consent });
    for (id, shown, counter) in [
        ("metrika", "metrika_places", &counters.metrika),
        (
            "google_analytics",
            "google_analytics_places",
            &counters.google,
        ),
    ] {
        if counter.id.is_empty() {
            out[id] = json!("off");
        } else {
            out[id] = json!(counter.id);
            out[shown] = places(counter);
        }
    }
    out
}

pub struct CountersOps<'a> {
    services: &'a Services,
}

impl<'a> CountersOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        CountersOps { services }
    }

    pub fn view(&self) -> CountersView {
        CountersView {
            counters: self.services.settings().counters.clone(),
            own_site: self.services.own_site().showing(),
        }
    }

    pub async fn update(&self, next: Counters, admin: AdminId) -> ServiceResult<()> {
        let next = next
            .checked()
            .map_err(|err| ServiceError::rejected(INVALID, err.to_string()))?;
        if next == self.services.settings().counters {
            return Ok(());
        }
        let mut tx = self.services.store().begin().await?;
        if next == Counters::default() {
            tx.settings().delete(keys::COUNTERS).await?;
        } else {
            tx.settings()
                .set_as(keys::COUNTERS, &next, Some(admin))
                .await?;
        }
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "settings.counters",
                "settings",
                None,
                details(&next),
            ))
            .await?;
        tx.commit().await?;
        self.services.reload().await?;
        self.services.notify_settings_changed().await
    }
}
