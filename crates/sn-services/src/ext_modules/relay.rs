use super::runtime;
use super::store;
use crate::services::Services;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_egress::relay::{Denied, Gate, Pass, Relay};
use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;

pub const PORT: u16 = 8081;
const KNOWN_FOR: Duration = Duration::from_secs(5);
const STRANGER_FOR: Duration = Duration::from_secs(1);
const LOOKUP: Duration = Duration::from_secs(2);
const LOG_EVERY_SECONDS: i64 = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LastDenied {
    pub at: DateTime<Utc>,
    pub text: String,
    #[serde(skip)]
    proxy_fault: bool,
}

#[derive(Debug)]
struct Written {
    at: DateTime<Utc>,
    skipped: u64,
}

#[derive(Debug, Default)]
pub struct RelayLog {
    last: Mutex<HashMap<String, LastDenied>>,
    written: Mutex<HashMap<String, Written>>,
}

impl RelayLog {
    pub fn last(&self, module: &str) -> Option<LastDenied> {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(module)
            .cloned()
    }

    pub fn forget(&self, module: &str) {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(module);
    }

    pub fn opened(&self, module: &str) {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if last.get(module).is_some_and(|denied| denied.proxy_fault) {
            last.remove(module);
        }
    }

    fn due(&self, module: &str, now: DateTime<Utc>) -> Option<u64> {
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        match written.get_mut(module) {
            Some(line) if (now - line.at).num_seconds() < LOG_EVERY_SECONDS => {
                line.skipped += 1;
                None
            }
            Some(line) => {
                line.at = now;
                Some(std::mem::take(&mut line.skipped))
            }
            None => {
                written.insert(
                    module.to_string(),
                    Written {
                        at: now,
                        skipped: 0,
                    },
                );
                Some(0)
            }
        }
    }

    pub fn denied(&self, module: &str, denied: &Denied, now: DateTime<Utc>) {
        if let Some(skipped) = self.due(module, now) {
            tracing::warn!(
                module,
                reason = %denied.text,
                skipped,
                "прокси панели отказал модулю"
            );
        }
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                module.to_string(),
                LastDenied {
                    at: now,
                    text: denied.text.clone(),
                    proxy_fault: denied.proxy_fault,
                },
            );
    }
}

#[derive(Default)]
struct Book {
    known: HashMap<IpAddr, String>,
    read_at: Option<Instant>,
    strangers: HashMap<IpAddr, Instant>,
}

pub struct ModuleGate {
    services: Services,
    book: tokio::sync::Mutex<Book>,
}

impl ModuleGate {
    pub fn new(services: Services) -> Self {
        ModuleGate {
            services,
            book: tokio::sync::Mutex::default(),
        }
    }

    async fn read(&self) -> HashMap<IpAddr, String> {
        let config = self.services.update_config();
        let Some(dir) = config.as_deref().and_then(|c| c.dir.clone()) else {
            return HashMap::new();
        };
        let rows = async {
            let mut conn = self.services.store().conn().await?;
            store::managed_enabled(&mut conn).await
        }
        .await;
        let rows = match rows {
            Ok(rows) => rows,
            Err(err) => {
                tracing::warn!(error = %err, "список модулей для прокси не прочитан");
                return HashMap::new();
            }
        };
        let mut known = HashMap::new();
        for row in rows {
            let online = row.manifest.run.as_ref().is_some_and(|run| run.internet);
            if !online || !runtime::proxied(runtime::read_status(&dir, row.id()).as_ref()) {
                continue;
            }
            let host = runtime::host(config.as_deref(), row.id());
            if let Ok(Ok(found)) =
                tokio::time::timeout(LOOKUP, tokio::net::lookup_host((host.as_str(), PORT))).await
            {
                for address in found {
                    known.insert(address.ip().to_canonical(), row.id().to_string());
                }
            }
        }
        known
    }

    async fn module_at(&self, peer: IpAddr) -> Option<String> {
        let mut book = self.book.lock().await;
        if book.read_at.is_some_and(|at| at.elapsed() < KNOWN_FOR)
            && let Some(id) = book.known.get(&peer)
        {
            return Some(id.clone());
        }
        if book
            .strangers
            .get(&peer)
            .is_some_and(|at| at.elapsed() < STRANGER_FOR)
        {
            return None;
        }
        book.known = self.read().await;
        book.read_at = Some(Instant::now());
        book.strangers.retain(|_, at| at.elapsed() < STRANGER_FOR);
        let found = book.known.get(&peer).cloned();
        if found.is_none() {
            book.strangers.insert(peer, Instant::now());
        }
        found
    }

    fn panel_hosts(&self) -> Vec<String> {
        [
            self.services.settings().public_url.clone(),
            self.services.env().public_url.clone(),
        ]
        .into_iter()
        .flatten()
        .filter_map(|url| reqwest::Url::parse(&url).ok())
        .filter_map(|url| url.host_str().map(str::to_ascii_lowercase))
        .collect()
    }
}

impl Gate for ModuleGate {
    async fn admit(&self, peer: IpAddr) -> Option<Pass> {
        let id = self.module_at(peer).await?;
        Some(Pass {
            id,
            proxy: self.services.egress().plan().proxy.clone(),
            closed: self.panel_hosts(),
        })
    }

    fn opened(&self, id: &str) {
        self.services.relay_log().opened(id);
    }

    fn denied(&self, id: &str, denied: &Denied) {
        self.services
            .relay_log()
            .denied(id, denied, self.services.now());
    }
}

pub async fn run(services: Services, bind: SocketAddr, stop: impl Future<Output = ()>) {
    let relay = match Relay::new(ModuleGate::new(services)) {
        Ok(relay) => relay,
        Err(err) => {
            tracing::warn!(error = %err, "прокси для модулей не запущен");
            return;
        }
    };
    match TcpListener::bind(bind).await {
        Ok(listener) => relay.serve(listener, stop).await,
        Err(err) => tracing::warn!(error = %err, %bind, "прокси для модулей не запущен"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata, Subscriber};

    #[derive(Debug, Clone, Default, PartialEq)]
    struct Line {
        module: String,
        reason: String,
        skipped: u64,
    }

    impl Visit for Line {
        fn record_str(&mut self, field: &Field, value: &str) {
            if field.name() == "module" {
                self.module = value.to_string();
            }
        }

        fn record_u64(&mut self, field: &Field, value: u64) {
            if field.name() == "skipped" {
                self.skipped = value;
            }
        }

        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            if field.name() == "reason" {
                self.reason = format!("{value:?}");
            }
        }
    }

    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<Line>>>);

    impl Subscriber for Lines {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }

        fn record(&self, _: &Id, _: &Record<'_>) {}

        fn record_follows_from(&self, _: &Id, _: &Id) {}

        fn event(&self, event: &Event<'_>) {
            let mut line = Line::default();
            event.record(&mut line);
            self.0.lock().unwrap().push(line);
        }

        fn enter(&self, _: &Id) {}

        fn exit(&self, _: &Id) {}
    }

    #[test]
    fn отказы_модуля_пишутся_в_журнал_не_чаще_раза_в_минуту() {
        let lines = Lines::default();
        let log = RelayLog::default();
        let start = Utc::now();
        let deny = |module: &str, n: i64| {
            let denied = Denied {
                status: 403,
                reason: "closed",
                text: format!("адрес {n}.example.com закрыт"),
                proxy_fault: n % 2 == 0,
            };
            let at = start + chrono::Duration::milliseconds(n * 100);
            log.denied(module, &denied, at);
        };
        tracing::subscriber::with_default(lines.clone(), || {
            for n in 0..600 {
                deny("nodes", n);
                log.opened("nodes");
                if n % 100 == 0 {
                    log.forget("nodes");
                }
            }
            deny("crm", 599);
            deny("nodes", 600);
        });
        let line = |module: &str, n: i64, skipped: u64| Line {
            module: module.into(),
            reason: format!("адрес {n}.example.com закрыт"),
            skipped,
        };
        assert_eq!(
            *lines.0.lock().unwrap(),
            [
                line("nodes", 0, 0),
                line("crm", 599, 0),
                line("nodes", 600, 599),
            ]
        );
        assert_eq!(
            log.last("nodes").unwrap().text,
            "адрес 600.example.com закрыт"
        );
    }
}
