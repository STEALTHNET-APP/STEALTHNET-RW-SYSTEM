mod cert;
mod judge;
pub mod names;
mod rdap;
mod routes;
pub mod store;
#[cfg(test)]
mod tests;
mod tls;
mod whois;

pub use judge::{Notice, State, Thresholds};
pub use store::{DomainNotice, NoticeKind, Source, take_notices};

use crate::catalog::config_number;
use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::module::{Module, ModuleConfig, ScheduledTask};
use async_trait::async_trait;
use axum::Router;
use chrono::{DateTime, Utc};
use rdap::{Bootstrap, Lookup};
use sn_domain::module::ModuleId;
use sn_domain::settings::SettingField;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;
use store::{Checked, Key, Looked, TargetRow};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_rustls::rustls::RootCertStore;
use tokio_rustls::rustls::pki_types::CertificateDer;

pub const CHECK_TASK: &str = "check";
pub const PAGE_PATH: &str = "/admin/infra/domains";
const LIMIT: Duration = Duration::from_secs(8);
const TARGET_LIMIT: Duration = Duration::from_secs(45);
const PARALLEL_TLS: usize = 8;
const PARALLEL_LOOKUPS: usize = 4;
const NAMES_SHOWN: usize = 5;

#[derive(Debug, Clone)]
pub struct Probe {
    pub bootstrap: String,
    pub whois: (String, u16),
    pub local: bool,
    pub roots: Vec<CertificateDer<'static>>,
    pub limit: Duration,
}

impl Probe {
    pub fn live() -> Self {
        Probe {
            bootstrap: rdap::BOOTSTRAP.to_string(),
            whois: (whois::SERVER.to_string(), whois::PORT),
            local: false,
            roots: Vec::new(),
            limit: LIMIT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub thresholds: Thresholds,
}

impl Settings {
    pub fn from_config(config: &ModuleConfig) -> Self {
        let soon = config_number(config, "soon")
            .filter(|n| (judge::SOON_RANGE.0..=judge::SOON_RANGE.1).contains(n))
            .unwrap_or(judge::SOON_DEFAULT);
        let urgent = config_number(config, "urgent")
            .filter(|n| (judge::URGENT_RANGE.0..=judge::URGENT_RANGE.1).contains(n))
            .filter(|n| *n < soon)
            .unwrap_or(judge::URGENT_DEFAULT.min(soon - 1));
        Settings {
            thresholds: Thresholds { soon, urgent },
        }
    }
}

fn core_text(err: ModuleError) -> String {
    match err {
        ModuleError::Core(text) => text,
        other => other.to_string(),
    }
}

fn listed(names: &[String]) -> String {
    let mut shown: Vec<String> = names
        .iter()
        .take(NAMES_SHOWN)
        .map(|n| names::shown(n))
        .collect();
    if names.len() > NAMES_SHOWN {
        shown.push(format!("ещё {}", names.len() - NAMES_SHOWN));
    }
    shown.join(", ")
}

fn assess(
    key: &Key,
    chain: &[CertificateDer<'static>],
    now: DateTime<Utc>,
    roots: Arc<RootCertStore>,
    thresholds: Thresholds,
) -> Checked {
    let facts = chain.first().and_then(|c| cert::facts(c.as_ref()));
    let trust = cert::trust(chain, &key.name, now, roots);
    let lifetime = facts.as_ref().map(|f| f.not_after - f.not_before);
    let (state, problem) = match (&trust, &facts) {
        (_, Some(f)) if f.not_after <= now => (State::Expired, None),
        (cert::Trust::Expired, _) => (State::Expired, None),
        (cert::Trust::Valid, Some(f)) => (thresholds.state(f.not_after, now, lifetime), None),
        (cert::Trust::Valid, None) => (
            State::Ok,
            Some("срок сертификата прочитать не удалось".to_string()),
        ),
        (cert::Trust::NotYet, _) => (
            State::Invalid,
            Some("сертификат ещё не начал действовать".to_string()),
        ),
        (cert::Trust::WrongName, facts) => (
            State::Invalid,
            Some(match facts.as_ref().filter(|f| !f.names.is_empty()) {
                Some(f) => format!("сертификат выдан на другие имена: {}", listed(&f.names)),
                None => "сертификат выдан на другое имя".to_string(),
            }),
        ),
        (cert::Trust::SelfSigned, _) => (
            State::Invalid,
            Some("самоподписанный сертификат: клиенты и браузеры ему не доверяют".to_string()),
        ),
        (cert::Trust::Untrusted(text), _) => (State::Invalid, Some(text.clone())),
    };
    Checked {
        key: key.clone(),
        state,
        not_before: facts.as_ref().map(|f| f.not_before),
        not_after: facts.as_ref().map(|f| f.not_after),
        issuer: facts
            .as_ref()
            .map(|f| f.issuer.clone())
            .filter(|i| !i.is_empty()),
        names: facts.map(|f| f.names).unwrap_or_default(),
        problem,
    }
}

fn failed(key: &Key, state: State, problem: String) -> Checked {
    Checked {
        key: key.clone(),
        state,
        not_before: None,
        not_after: None,
        issuer: None,
        names: Vec::new(),
        problem: Some(problem),
    }
}

fn worse(a: &Checked, b: &Checked) -> bool {
    let ra = judge::rank(a.state);
    let rb = judge::rank(b.state);
    ra > rb || (ra == rb && a.not_after <= b.not_after)
}

async fn certificate(
    row: &TargetRow,
    probe: &Probe,
    roots: Arc<RootCertStore>,
    thresholds: Thresholds,
    now: DateTime<Utc>,
) -> Checked {
    let key = row.key();
    if !row.tls {
        return failed(
            &key,
            State::Skipped,
            "TLS здесь не используется".to_string(),
        );
    }
    let address = if key.address.is_empty() {
        key.name.clone()
    } else {
        key.address.clone()
    };
    let addrs = match tls::resolve(&address, key.port, probe.local, probe.limit).await {
        Ok(addrs) => addrs,
        Err(tls::Unresolved::Internal(problem)) => return failed(&key, State::Skipped, problem),
        Err(tls::Unresolved::Missing(problem)) => return failed(&key, State::Failed, problem),
    };
    let mut best: Option<Checked> = None;
    let mut problem: Option<String> = None;
    for addr in addrs {
        match tls::chain(addr, &key.name, probe.limit).await {
            Err(text) => {
                problem.get_or_insert(text);
            }
            Ok(chain) => {
                let check = assess(&key, &chain, now, roots.clone(), thresholds);
                best = Some(match best {
                    Some(kept) if worse(&kept, &check) => kept,
                    _ => check,
                });
            }
        }
    }
    best.unwrap_or_else(|| {
        failed(
            &key,
            State::Failed,
            problem.unwrap_or_else(|| "сервер не ответил".to_string()),
        )
    })
}

async fn certificates(
    targets: Vec<TargetRow>,
    probe: &Probe,
    thresholds: Thresholds,
    now: DateTime<Utc>,
) -> Vec<Checked> {
    let roots = Arc::new(cert::roots(&probe.roots));
    let gate = Arc::new(Semaphore::new(PARALLEL_TLS));
    let probe = Arc::new(probe.clone());
    let mut jobs = JoinSet::new();
    for row in targets {
        let gate = gate.clone();
        let probe = probe.clone();
        let roots = roots.clone();
        jobs.spawn(async move {
            let _permit = gate.acquire_owned().await;
            let key = row.key();
            match tokio::time::timeout(
                TARGET_LIMIT,
                certificate(&row, &probe, roots, thresholds, now),
            )
            .await
            {
                Ok(checked) => checked,
                Err(_) => failed(
                    &key,
                    State::Failed,
                    format!("проверка не уложилась в {} с", TARGET_LIMIT.as_secs()),
                ),
            }
        });
    }
    let mut out = Vec::new();
    while let Some(done) = jobs.join_next().await {
        match done {
            Ok(checked) => out.push(checked),
            Err(err) => tracing::warn!(error = %err, "проверка сертификата оборвалась"),
        }
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

struct Registry {
    http: reqwest::Client,
    bootstrap: Option<Result<Bootstrap, String>>,
    probe: Probe,
}

impl Registry {
    async fn ask(&self, domain: &str) -> (Lookup, Option<&'static str>) {
        let zone = names::zone(domain);
        if whois::serves(zone) {
            let (server, port) = &self.probe.whois;
            let limit = self.probe.limit * 2;
            return (
                whois::lookup(server, *port, domain, self.probe.local, limit).await,
                Some("whois"),
            );
        }
        match &self.bootstrap {
            Some(Ok(bootstrap)) => match bootstrap.base(zone) {
                Some(base) => (
                    rdap::lookup(&self.http, base, domain, self.probe.local).await,
                    Some("rdap"),
                ),
                None => (Lookup::NoService, None),
            },
            Some(Err(problem)) => (Lookup::Failed(problem.clone()), Some("rdap")),
            None => (
                Lookup::Failed("справочник RDAP не загружен".to_string()),
                Some("rdap"),
            ),
        }
    }
}

fn looked(
    domain: &str,
    lookup: Lookup,
    source: Option<&'static str>,
    thresholds: Thresholds,
    now: DateTime<Utc>,
) -> Looked {
    let base = Looked {
        domain: domain.to_string(),
        state: State::Unknown,
        expires_at: None,
        registrar: None,
        source,
        problem: None,
    };
    match lookup {
        Lookup::Found {
            expires_at: Some(at),
            registrar,
        } => Looked {
            state: thresholds.state(at, now, None),
            expires_at: Some(at),
            registrar,
            ..base
        },
        Lookup::Found {
            expires_at: None,
            registrar,
        } => Looked {
            registrar,
            problem: Some("реестр не сообщает срок регистрации".to_string()),
            ..base
        },
        Lookup::Missing => Looked {
            problem: Some("реестр не нашёл такой домен".to_string()),
            ..base
        },
        Lookup::NoService => Looked {
            problem: Some(format!(
                "у зоны .{} нет RDAP, срок регистрации не проверяется",
                names::shown(names::zone(domain))
            )),
            ..base
        },
        Lookup::Failed(problem) => Looked {
            state: State::Failed,
            problem: Some(problem),
            ..base
        },
    }
}

pub fn groups(names: &BTreeSet<String>) -> BTreeMap<String, BTreeSet<String>> {
    let mut groups: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for name in names {
        let candidates = names::candidates(name);
        let Some(first) = candidates.first() else {
            continue;
        };
        let deeper = groups.entry(first.clone()).or_default();
        if let Some(next) = candidates.get(1) {
            deeper.insert(next.clone());
        }
    }
    groups
}

async fn group(
    registry: &Registry,
    top: &str,
    deeper: &BTreeSet<String>,
    thresholds: Thresholds,
    now: DateTime<Utc>,
) -> Vec<Looked> {
    let (first, source) = registry.ask(top).await;
    if first != Lookup::Missing || deeper.is_empty() {
        return vec![looked(top, first, source, thresholds, now)];
    }
    let mut found = Vec::new();
    for domain in deeper {
        let (lookup, source) = registry.ask(domain).await;
        if lookup != Lookup::Missing {
            found.push(looked(domain, lookup, source, thresholds, now));
        }
    }
    if found.is_empty() {
        vec![looked(top, Lookup::Missing, source, thresholds, now)]
    } else {
        found
    }
}

async fn registrations(
    names: &BTreeSet<String>,
    probe: &Probe,
    thresholds: Thresholds,
    now: DateTime<Utc>,
) -> Vec<Looked> {
    let groups = groups(names);
    if groups.is_empty() {
        return Vec::new();
    }
    let http = rdap::client(probe.local, probe.limit * 2);
    let bootstrap = if groups.keys().any(|d| !whois::serves(names::zone(d))) {
        Some(rdap::bootstrap(&http, &probe.bootstrap, probe.local).await)
    } else {
        None
    };
    let registry = Arc::new(Registry {
        http,
        bootstrap,
        probe: probe.clone(),
    });
    let gate = Arc::new(Semaphore::new(PARALLEL_LOOKUPS));
    let mut jobs = JoinSet::new();
    for (top, deeper) in groups {
        let registry = registry.clone();
        let gate = gate.clone();
        jobs.spawn(async move {
            let _permit = gate.acquire_owned().await;
            group(&registry, &top, &deeper, thresholds, now).await
        });
    }
    let mut out = Vec::new();
    while let Some(done) = jobs.join_next().await {
        match done {
            Ok(found) => out.extend(found),
            Err(err) => tracing::warn!(error = %err, "проверка регистрации домена оборвалась"),
        }
    }
    out.sort_by(|a, b| a.domain.cmp(&b.domain));
    out.dedup_by(|a, b| a.domain == b.domain);
    out
}

pub async fn round(ctx: &ModuleContext, probe: &Probe) -> Result<bool, ModuleError> {
    if !ctx.core.module_enabled(ModuleId::Domains) {
        return Ok(false);
    }
    let settings = Settings::from_config(&ctx.core.module_config(ModuleId::Domains));
    let started = ctx.core.now();
    {
        let mut conn = ctx.store.conn().await?;
        if !store::claim(&mut conn, started).await? {
            return Ok(false);
        }
    }
    let mut problems: Vec<String> = Vec::new();
    let (found, complete) = match ctx.core.domain_sightings().await {
        Ok(sightings) => {
            let complete = sightings.problems.is_empty();
            problems.extend(sightings.problems);
            (sightings.found, complete)
        }
        Err(err) => {
            problems.push(format!("список доменов не собран: {}", core_text(err)));
            (Vec::new(), false)
        }
    };
    let mut tx = ctx.store.begin().await?;
    store::sync(&mut tx, &found, complete, started).await?;
    tx.commit().await?;
    let targets = {
        let mut conn = ctx.store.conn().await?;
        store::targets(&mut conn).await?
    };
    let names: BTreeSet<String> = targets.iter().map(|t| t.name.clone()).collect();
    let checked = certificates(targets, probe, settings.thresholds, started).await;
    let looked = registrations(&names, probe, settings.thresholds, started).await;
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    store::save_checks(&mut tx, &checked, now).await?;
    store::save_registrations(&mut tx, &looked, now).await?;
    let problem = (!problems.is_empty()).then(|| problems.join("; "));
    store::finish(&mut tx, started, problem.as_deref()).await?;
    tx.commit().await?;
    Ok(true)
}

fn range_problem(
    config: &ModuleConfig,
    key: &str,
    label: &str,
    range: (i64, i64),
) -> Option<String> {
    match config.get(key) {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(s)) if s.trim().is_empty() => None,
        Some(_) => {
            let ok = config_number(config, key).is_some_and(|n| (range.0..=range.1).contains(&n));
            (!ok).then(|| format!("«{label}» — целое число от {} до {}", range.0, range.1))
        }
    }
}

pub struct DomainsModule;

#[async_trait]
impl Module for DomainsModule {
    fn id(&self) -> ModuleId {
        ModuleId::Domains
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::number(
                "soon",
                "Предупредить заранее, дней",
                "Первое сообщение придёт, когда до конца сертификата или регистрации домена останется столько дней. От 2 до 90.",
            )
            .with_default("14"),
            SettingField::number(
                "urgent",
                "Напомнить ещё раз, дней",
                "Второе сообщение — когда останется столько дней. От 1 до 30 и меньше первого порога. Для коротких сертификатов пороги сами уменьшаются до четверти срока сертификата.",
            )
            .with_default("3"),
        ]
    }

    fn validate_config(&self, config: &ModuleConfig) -> Result<(), ModuleError> {
        let mut problems: Vec<String> = [
            range_problem(config, "soon", "Предупредить заранее", judge::SOON_RANGE),
            range_problem(config, "urgent", "Напомнить ещё раз", judge::URGENT_RANGE),
        ]
        .into_iter()
        .flatten()
        .collect();
        if problems.is_empty() {
            let soon = config_number(config, "soon").unwrap_or(judge::SOON_DEFAULT);
            let urgent = config_number(config, "urgent").unwrap_or(judge::URGENT_DEFAULT);
            if urgent >= soon {
                problems.push(
                    "второе напоминание должно приходить позже первого: дней в нём должно быть меньше"
                        .to_string(),
                );
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(ModuleError::Invalid(problems.join("; ")))
        }
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::admin(ctx))
    }

    fn tasks(&self) -> Vec<ScheduledTask> {
        vec![ScheduledTask {
            name: CHECK_TASK,
            every: Duration::from_secs(60),
        }]
    }

    async fn run_task(&self, ctx: &ModuleContext, task: &str) -> Result<(), ModuleError> {
        match task {
            CHECK_TASK => round(ctx, &ctx.core.domain_probe()).await.map(|_| ()),
            other => Err(ModuleError::Invalid(format!("у модуля нет задачи {other}"))),
        }
    }
}
