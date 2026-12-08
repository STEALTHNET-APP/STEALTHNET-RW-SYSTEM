mod judge;
mod routes;
pub mod store;
#[cfg(test)]
mod tests;

pub use judge::{Change, FAILS_TO_BLOCK, PASSES_TO_OPEN, State, Track, Verdict};
pub use store::{Block, NodeView, Point, ReachNotice, STALL_AFTER, take_notices};

use crate::catalog::config_number;
use crate::context::{ModuleContext, ReachNode, ReachTarget};
use crate::error::ModuleError;
use crate::module::{Module, ModuleConfig, ScheduledTask};
use async_trait::async_trait;
use axum::Router;
use sn_domain::module::ModuleId;
use sn_domain::settings::{FieldCase, SettingField};
use sn_egress::{Proxy, ProxyServer, REACH_TIMEOUT, Refusal};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use uuid::Uuid;

pub const CHECK_TASK: &str = "check";
pub const EVERY_DEFAULT: i64 = 5;
pub const EVERY_RANGE: (i64, i64) = (1, 60);
const PARALLEL: usize = 16;
const EARLY_SECONDS: i64 = 5;
const SKIP_MAX: usize = 2000;
const VIA: [&str; 2] = ["proxy", "direct"];
const VIA_LABELS: [&str; 2] = ["Через прокси в России", "С этого сервера"];
const DIRECT_HINT: &str = "Не нужен: проверки идут с сервера панели.";
const PROXY_CASES: [FieldCase; 2] = [
    FieldCase::new("proxy")
        .placeholder("socks5://203.0.113.5:1080")
        .hint(
            "Прокси на сервере в России: socks5, socks5h или http. Логин и пароль — в полях ниже.",
        ),
    FieldCase::new("direct").hint(DIRECT_HINT),
];
const LOGIN_CASES: [FieldCase; 2] = [
    FieldCase::new("proxy").hint("Если прокси без логина, оставьте пустым."),
    FieldCase::new("direct").hint(DIRECT_HINT),
];
const PASSWORD_CASES: [FieldCase; 2] = [
    FieldCase::new("proxy").hint("Хранится зашифрованным."),
    FieldCase::new("direct").hint(DIRECT_HINT),
];
pub const SKIP_LISTED: &str = "не проверяется по настройкам модуля";
pub const SKIP_INTERNAL: &str = "адрес ноды внутренний, из России его не проверить";
pub const SKIP_EMPTY: &str = "у ноды нет входящих TCP, к которым подключаются клиенты";
const NO_PROXY: &str = "не указан адрес прокси в России";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Proxy,
    Direct,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub via: Via,
    pub proxy: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub every: i64,
    pub skip: Vec<String>,
}

fn names(raw: &str) -> Vec<String> {
    raw.split([',', ';', '\n'])
        .map(|name| name.trim().to_lowercase())
        .filter(|name| !name.is_empty())
        .collect()
}

impl Settings {
    pub fn from_config(config: &ModuleConfig) -> Self {
        Settings {
            via: if config.text("via") == Some("direct") {
                Via::Direct
            } else {
                Via::Proxy
            },
            proxy: config.text("proxy").map(str::to_string),
            username: config.text("username").map(str::to_string),
            password: config.text("password").map(str::to_string),
            every: config_number(config, "every")
                .filter(|n| (EVERY_RANGE.0..=EVERY_RANGE.1).contains(n))
                .unwrap_or(EVERY_DEFAULT),
            skip: config.text("skip").map(names).unwrap_or_default(),
        }
    }

    pub fn proxy(&self) -> Result<Option<Proxy>, String> {
        if self.via == Via::Direct {
            return Ok(None);
        }
        let raw = self.proxy.as_deref().ok_or(NO_PROXY)?;
        let server = ProxyServer::parse(raw).map_err(|e| e.to_string())?;
        if !sn_egress::tunnel_scheme(server.scheme()) {
            return Err("для проверки подойдёт прокси socks5, socks5h или http".into());
        }
        Proxy::new(server, self.username.as_deref(), self.password.as_deref())
            .map(Some)
            .map_err(|e| e.to_string())
    }

    pub fn skipped(&self, name: &str) -> bool {
        let name = name.trim().to_lowercase();
        self.skip.contains(&name)
    }

    fn address(&self) -> Option<(&str, Option<&str>)> {
        (self.via == Via::Proxy).then(|| {
            (
                self.proxy.as_deref().unwrap_or_default(),
                self.username.as_deref(),
            )
        })
    }
}

pub fn internal(address: &str) -> bool {
    let host = address.trim().trim_matches(['[', ']']).to_ascii_lowercase();
    if host.is_empty()
        || host == "localhost"
        || [".localhost", ".local", ".internal", ".lan", ".home.arpa"]
            .iter()
            .any(|tail| host.ends_with(tail))
    {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            let [a, b, ..] = ip.octets();
            ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || (a == 100 && (b & 0xc0) == 64)
        }
        Ok(IpAddr::V6(ip)) => {
            let first = ip.segments()[0];
            ip.is_loopback()
                || ip.is_unspecified()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
        }
        Err(_) => !host.contains('.'),
    }
}

pub fn label(address: &str, target: &ReachTarget) -> String {
    let host = if address.contains(':') && !address.starts_with('[') {
        format!("[{address}]")
    } else {
        address.to_string()
    };
    match &target.sni {
        Some(sni) => format!("{host}:{} · {sni}", target.port),
        None => format!("{host}:{}", target.port),
    }
}

fn precheck(node: &ReachNode, settings: &Settings) -> Option<Verdict> {
    if settings.skipped(&node.name) {
        Some(Verdict::Skip(SKIP_LISTED.into()))
    } else if internal(&node.address) {
        Some(Verdict::Skip(SKIP_INTERNAL.into()))
    } else if node.targets.is_empty() {
        Some(Verdict::Skip(SKIP_EMPTY.into()))
    } else if !node.serving {
        Some(Verdict::Hold)
    } else {
        None
    }
}

pub struct Survey {
    pub verdicts: Vec<(Uuid, String, Verdict)>,
    pub refused: Option<String>,
}

pub async fn survey(
    nodes: &[ReachNode],
    settings: &Settings,
    proxy: Option<Proxy>,
    limit: Duration,
) -> Survey {
    let gate = Arc::new(Semaphore::new(PARALLEL));
    let proxy = proxy.map(Arc::new);
    let mut jobs = JoinSet::new();
    let mut verdicts = Vec::with_capacity(nodes.len());
    for (index, node) in nodes.iter().enumerate() {
        let early = precheck(node, settings);
        verdicts.push((
            node.uuid,
            node.name.clone(),
            early.clone().unwrap_or(Verdict::Pass),
        ));
        if early.is_some() {
            continue;
        }
        for target in &node.targets {
            let gate = gate.clone();
            let proxy = proxy.clone();
            let host = node.address.clone();
            let target = target.clone();
            jobs.spawn(async move {
                let _permit = gate.acquire_owned().await;
                let result = sn_egress::reach(
                    proxy.as_deref(),
                    &host,
                    target.port,
                    target.sni.as_deref(),
                    limit,
                )
                .await;
                (index, target, result)
            });
        }
    }
    let mut results: Vec<(usize, ReachTarget, Result<Duration, Refusal>)> = Vec::new();
    while let Some(done) = jobs.join_next().await {
        match done {
            Ok(result) => results.push(result),
            Err(err) => tracing::warn!(error = %err, "проверка ноды из РФ оборвалась"),
        }
    }
    results.sort_by(|a, b| (a.0, a.1.port, &a.1.sni).cmp(&(b.0, b.1.port, &b.1.sni)));
    let mut refused = None;
    for (index, target, result) in results {
        let Err(refusal) = result else {
            continue;
        };
        let verdict = &mut verdicts[index].2;
        if !refusal.blames_target() {
            refused.get_or_insert(refusal.text);
            if *verdict == Verdict::Pass {
                *verdict = Verdict::Hold;
            }
        } else if !matches!(verdict, Verdict::Fail { .. }) {
            *verdict = Verdict::Fail {
                problem: refusal.text,
                target: label(&nodes[index].address, &target),
            };
        }
    }
    Survey { verdicts, refused }
}

fn core_text(err: ModuleError) -> String {
    match err {
        ModuleError::Core(text) => text,
        other => other.to_string(),
    }
}

pub async fn round(ctx: &ModuleContext) -> Result<(), ModuleError> {
    let settings = Settings::from_config(&ctx.core.module_config(ModuleId::Reach));
    let now = ctx.core.now();
    let mut conn = ctx.store.conn().await?;
    let last = store::point(&mut conn).await?.and_then(|p| p.checked_at);
    drop(conn);
    let gap = chrono::Duration::seconds(settings.every * 60 - EARLY_SECONDS);
    if last.is_some_and(|at| now - at < gap) {
        return Ok(());
    }
    let outcome = match settings.proxy() {
        Err(problem) => Err(problem),
        Ok(proxy) => match ctx.core.reach_nodes().await {
            Err(err) => Err(format!("нет списка нод из Remnawave: {}", core_text(err))),
            Ok(nodes) => match &proxy {
                Some(gate) => match sn_egress::alive(gate, REACH_TIMEOUT).await {
                    Err(refusal) => Err(refusal.text),
                    Ok(()) => Ok(survey(&nodes, &settings, proxy, REACH_TIMEOUT).await),
                },
                None => Ok(survey(&nodes, &settings, None, REACH_TIMEOUT).await),
            },
        },
    };
    let mut tx = ctx.store.begin().await?;
    match outcome {
        Ok(done) => {
            store::apply(&mut tx, &done.verdicts, now).await?;
            store::point_done(&mut tx, done.refused.as_deref(), now).await?;
        }
        Err(problem) => store::point_done(&mut tx, Some(&problem), now).await?,
    }
    tx.commit().await?;
    Ok(())
}

pub struct ReachModule;

#[async_trait]
impl Module for ReachModule {
    fn id(&self) -> ModuleId {
        ModuleId::Reach
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::select(
                "via",
                "Откуда проверять",
                "Проверка должна идти из России: через прокси на российском сервере или с сервера панели, если он сам в России.",
                &VIA,
            )
            .labels(&VIA_LABELS)
            .with_default("proxy"),
            SettingField::text("proxy", "Адрес прокси", "")
                .optional()
                .depends("via", &PROXY_CASES, false),
            SettingField::text("username", "Логин прокси", "")
                .optional()
                .depends("via", &LOGIN_CASES, false),
            SettingField::secret("password", "Пароль прокси", "")
                .optional()
                .depends("via", &PASSWORD_CASES, false),
            SettingField::number(
                "every",
                "Как часто проверять, минут",
                "От 1 до 60. Нода считается недоступной из России после трёх неудачных проверок подряд и снова доступной после двух удачных.",
            )
            .with_default("5"),
            SettingField::text(
                "skip",
                "Не проверять ноды",
                "Имена нод через запятую, например закрытых для всех, кроме CDN.",
            )
            .optional(),
        ]
    }

    fn validate_config(&self, config: &ModuleConfig) -> Result<(), ModuleError> {
        let settings = Settings::from_config(config);
        let mut problems = Vec::new();
        if let Some(via) = config.text("via")
            && !VIA.contains(&via)
        {
            problems.push("выберите, откуда проверять".to_string());
        }
        if settings.via == Via::Proxy {
            match settings.proxy() {
                Err(problem) if problem == NO_PROXY => {
                    problems.push("укажите адрес прокси в России".into())
                }
                Err(problem) => problems.push(problem),
                Ok(_) => {}
            }
        }
        match config.get("every") {
            None | Some(serde_json::Value::Null) => {}
            Some(serde_json::Value::String(s)) if s.trim().is_empty() => {}
            Some(_) => {
                let ok = config_number(config, "every")
                    .is_some_and(|n| (EVERY_RANGE.0..=EVERY_RANGE.1).contains(&n));
                if !ok {
                    problems.push(format!(
                        "«Как часто проверять» — целое число от {} до {}",
                        EVERY_RANGE.0, EVERY_RANGE.1
                    ));
                }
            }
        }
        if config
            .text("skip")
            .is_some_and(|text| text.chars().count() > SKIP_MAX)
        {
            problems.push(format!("список нод длиннее {SKIP_MAX} знаков"));
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(ModuleError::Invalid(problems.join("; ")))
        }
    }

    fn config_warning(&self, config: &ModuleConfig) -> Option<&'static str> {
        let settings = Settings::from_config(config);
        (settings.via == Via::Proxy && settings.proxy.is_none())
            .then_some("Укажите адрес прокси в России: без него проверка не идёт")
    }

    fn validate_change(
        &self,
        before: &ModuleConfig,
        after: &ModuleConfig,
        new_secrets: &[&str],
    ) -> Result<(), ModuleError> {
        let old = Settings::from_config(before);
        let new = Settings::from_config(after);
        if new.via == Via::Direct
            || new.password.is_none()
            || new_secrets.contains(&"password")
            || old.address() == new.address()
        {
            return Ok(());
        }
        Err(ModuleError::SecretsAgain(
            "При смене адреса или логина прокси вставьте пароль заново: сохранённый пароль не отправляется на новый адрес".into(),
        ))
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
            CHECK_TASK => round(ctx).await,
            other => Err(ModuleError::Invalid(format!("у модуля нет задачи {other}"))),
        }
    }
}
