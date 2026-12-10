use super::*;
use crate::context::{BalanceChange, CoreApi, NodeDaily, NodeOnline, Notification};
use crate::error::ModuleError;
use async_trait::async_trait;
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_domain::module::ModuleId;
use sn_domain::money::Money;
use sn_store::testing::test_store;
use uuid::Uuid;

const DE: Uuid = Uuid::from_u128(1);
const NL: Uuid = Uuid::from_u128(2);
const FI: Uuid = Uuid::from_u128(3);
const GONE: Uuid = Uuid::from_u128(4);
const WINDOW: f64 = 1_263_600.0;

struct InfraCore {
    reach: bool,
    remna: bool,
}

fn online(uuid: Uuid, name: &str, count: i64, connected: bool) -> NodeOnline {
    NodeOnline {
        uuid,
        name: name.into(),
        online: count,
        connected,
    }
}

#[async_trait]
impl CoreApi for InfraCore {
    async fn change_balance(&self, _change: BalanceChange) -> Result<Money, ModuleError> {
        Err(ModuleError::NotImplemented("change_balance"))
    }

    async fn add_days(
        &self,
        _id: SubscriptionId,
        _days: u32,
        _reason: &str,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented("add_days"))
    }

    async fn notify(
        &self,
        _client_id: ClientId,
        _notification: Notification,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented("notify"))
    }

    async fn enqueue(&self, _job: JobPayload) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented("enqueue"))
    }

    fn module_enabled(&self, module: ModuleId) -> bool {
        self.reach && module == ModuleId::Reach
    }

    async fn nodes_online(&self) -> Result<Vec<NodeOnline>, ModuleError> {
        if !self.remna {
            return Err(ModuleError::Core("нет связи".into()));
        }
        Ok(vec![
            online(DE, "DE-1", 10, true),
            online(NL, "NL-1", 5, true),
            online(FI, "FI-1", 0, false),
        ])
    }

    async fn nodes_daily(
        &self,
        _from: NaiveDate,
        _to: NaiveDate,
    ) -> Result<Vec<NodeDaily>, ModuleError> {
        if !self.remna {
            return Err(ModuleError::Core("нет связи".into()));
        }
        Ok(vec![
            NodeDaily {
                uuid: DE,
                name: "DE-1".into(),
                days: vec![
                    (day(2026, 3, 10), 40),
                    (day(2026, 3, 31), 999),
                    (day(2026, 4, 1), 100),
                    (day(2026, 4, 2), 50),
                ],
            },
            NodeDaily {
                uuid: NL,
                name: "NL-1".into(),
                days: vec![(day(2026, 3, 3), 20), (day(2026, 4, 3), 30)],
            },
        ])
    }
}

async fn event(seed: &Seed, node: Uuid, name: &str, event: &str, at: &str) {
    seed.exec(&format!(
        "INSERT INTO remna_events (body_sha256, scope, event, occurred_at, subject_kind, subject_id, payload) \
         VALUES (sha256('{node}{event}{at}'::bytea), 'node', '{event}', '{at}', 'node', '{node}', \
         jsonb_build_object('event', '{event}', 'data', jsonb_build_object('uuid', '{node}', 'name', '{name}')))"
    ))
    .await;
}

async fn scene(store: &Store) -> Seed {
    let seed = Seed {
        store: store.clone(),
    };
    for (node, name, kind, at) in [
        (DE, "DE-1", "node.connection_lost", "2026-04-10 10:00+00"),
        (
            DE,
            "DE-1",
            "node.connection_restored",
            "2026-04-10 11:00+00",
        ),
        (NL, "NL-1", "node.connection_lost", "2026-03-20 08:00+00"),
        (
            NL,
            "NL-1",
            "node.connection_restored",
            "2026-04-02 09:00+00",
        ),
        (FI, "FI-1", "node.connection_lost", "2025-12-01 00:00+00"),
        (
            FI,
            "FI-1",
            "node.connection_restored",
            "2025-12-01 01:00+00",
        ),
        (FI, "FI-1", "node.connection_lost", "2026-01-05 00:00+00"),
        (GONE, "OLD-1", "node.connection_lost", "2026-02-01 00:00+00"),
        (GONE, "OLD-1", "node.deleted", "2026-02-02 00:00+00"),
    ] {
        event(&seed, node, name, kind, at).await;
    }
    seed.exec(&format!(
        "INSERT INTO node_reach_blocks (node_uuid, name, started_at, ended_at, problem) VALUES \
           ('{DE}', 'DE-1', '2026-03-01 09:00+00', '2026-03-01 10:00+00', 'давно'), \
           ('{DE}', 'DE-1', '2026-04-12 09:00+00', '2026-04-12 10:30+00', 'через прокси порт 443 закрыт'), \
           ('{NL}', 'NL-1', '2026-04-15 11:00+00', NULL, NULL)"
    ))
    .await;
    seed
}

fn subs(r: &TabReport, key: &str) -> Vec<(String, Option<String>, Vec<Option<f64>>)> {
    match &metric(r, key).detail {
        Detail::Table { rows, .. } => rows
            .iter()
            .map(|row| (row.label.clone(), row.sub.clone(), row.cells.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

fn line(label: &str, sub: &str, seconds: f64) -> (String, Option<String>, Vec<Option<f64>>) {
    (label.into(), Some(sub.into()), vec![Some(seconds)])
}

#[tokio::test]
async fn аптайм_простои_и_недоступность_из_рф_за_период() {
    let Some(db) = test_store().await else {
        return;
    };
    scene(&db.store).await;
    let core = InfraCore {
        reach: true,
        remna: true,
    };
    let r = ctx_report_with(&db.store, "infra", month(4, Compare::None), &core).await;

    assert_eq!(value(&r, "uptime"), 63.1);
    assert_eq!(metric(&r, "uptime").note.as_deref(), Some("3 ноды"));
    assert_eq!(
        table(&r, "uptime"),
        vec![
            ("FI-1".to_string(), vec![Some(0.0), Some(WINDOW), Some(1.0)]),
            (
                "NL-1".to_string(),
                vec![Some(89.7), Some(129_600.0), Some(1.0)]
            ),
            (
                "DE-1".to_string(),
                vec![Some(99.7), Some(3_600.0), Some(1.0)]
            ),
        ]
    );

    assert_eq!(value(&r, "outages"), 3_600.0 + 129_600.0 + WINDOW);
    assert_eq!(metric(&r, "outages").note.as_deref(), Some("3 раза"));
    assert_eq!(
        subs(&r, "outages"),
        vec![
            line("DE-1", "10 апреля, 13:00 — 14:00", 3_600.0),
            line("NL-1", "20 марта, 11:00 — 2 апреля, 12:00", 1_126_800.0),
            line("FI-1", "5 января, 03:00 — сейчас", 8_683_200.0),
        ]
    );

    assert_eq!(value(&r, "reach"), 5_400.0 + 3_600.0);
    assert_eq!(metric(&r, "reach").note.as_deref(), Some("2 раза"));
    assert_eq!(
        subs(&r, "reach"),
        vec![
            line("NL-1", "15 апреля, 14:00 — сейчас", 3_600.0),
            line(
                "DE-1",
                "12 апреля, 12:00 — 13:30 · через прокси порт 443 закрыт",
                5_400.0
            ),
        ]
    );

    assert_eq!(value(&r, "traffic"), 180.0);
    assert_eq!(
        breakdown(&r, "traffic", "node"),
        vec![(DE.to_string(), 150.0), (NL.to_string(), 30.0)]
    );
    let Detail::Series { points, prev, .. } = &metric(&r, "traffic").detail else {
        panic!("у трафика нет ряда по дням");
    };
    assert_eq!(points.len(), 15);
    assert_eq!(
        points[..4].iter().map(|p| p.value).collect::<Vec<_>>(),
        vec![100.0, 50.0, 30.0, 0.0]
    );
    assert!(prev.is_empty());
    assert_eq!(value(&r, "online"), 15.0);
    assert_eq!(value(&r, "node_clients"), 0.0);
}

#[tokio::test]
async fn сравнение_с_прошлым_периодом_и_выключенная_проверка() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = scene(&db.store).await;
    let core = InfraCore {
        reach: true,
        remna: true,
    };
    let r = ctx_report_with(&db.store, "infra", month(4, Compare::Prev), &core).await;
    assert_eq!(metric(&r, "uptime").prev, Some(66.6));
    assert_eq!(metric(&r, "outages").prev, Some(WINDOW));
    assert_eq!(metric(&r, "traffic").prev, Some(60.0));
    let Detail::Series { breakdowns, .. } = &metric(&r, "traffic").detail else {
        panic!("у трафика нет ряда по дням");
    };
    assert_eq!(
        breakdowns[0]
            .rows
            .iter()
            .map(|row| (row.label.as_str(), row.prev))
            .collect::<Vec<_>>(),
        vec![("DE-1", Some(40.0)), ("NL-1", Some(20.0))]
    );
    assert_eq!(metric(&r, "reach").prev, None);

    let off = InfraCore {
        reach: false,
        remna: false,
    };
    let r = ctx_report_with(&db.store, "infra", month(4, Compare::None), &off).await;
    assert_eq!(value(&r, "reach"), 9_000.0);
    assert_eq!(
        match &metric(&r, "reach").detail {
            Detail::Table { note, .. } => note.clone(),
            _ => None,
        },
        Some("Модуль «Проверка из РФ» сейчас выключен".to_string())
    );
    assert_eq!(
        metric(&r, "uptime").note.as_deref(),
        Some("Remnawave не ответила")
    );
    assert_eq!(
        table(&r, "uptime")
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        vec!["FI-1", "NL-1", "DE-1"]
    );
    assert_eq!(metric(&r, "traffic").value, None);
    assert_eq!(metric(&r, "online").value, None);

    seed.exec("DELETE FROM node_reach_blocks").await;
    let r = ctx_report_with(&db.store, "infra", month(4, Compare::None), &off).await;
    let reach = metric(&r, "reach");
    assert_eq!(reach.value, None);
    assert_eq!(reach.note.as_deref(), Some("модуль выключен"));
    assert!(matches!(reach.detail, Detail::None));
}

#[test]
fn вкладка_инфраструктуры_требует_своего_права() {
    use sn_domain::access::Permission;
    assert_eq!(
        super::super::tab_permission("infra"),
        Permission::Infrastructure
    );
    for tab in super::super::TABS.iter().filter(|t| **t != "infra") {
        assert_eq!(
            super::super::tab_permission(tab),
            Permission::Money,
            "{tab}"
        );
    }
}

#[tokio::test]
async fn чистка_журнала_remnawave_не_меняет_простои() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = scene(&db.store).await;
    seed.exec("UPDATE remna_events SET received_at = occurred_at")
        .await;
    seed.exec(
        "INSERT INTO remna_events (body_sha256, scope, event, occurred_at, subject_kind, subject_id, payload, received_at) \
         SELECT sha256(convert_to('user' || n, 'UTF8')), 'user_hwid_devices', 'user_hwid_devices.added', now(), 'user', '1', \
                '{\"data\": {\"hwidUserDevice\": {\"hwid\": \"hw\", \"requestIp\": \"203.0.113.7\"}}}', \
                now() - make_interval(days => n * 100) FROM generate_series(0, 1) n ORDER BY n DESC",
    )
    .await;
    let core = InfraCore {
        reach: true,
        remna: true,
    };
    let shown = |r: &TabReport| {
        (
            table(r, "uptime"),
            subs(r, "outages"),
            value(r, "outages"),
            subs(r, "reach"),
        )
    };
    let before = shown(&ctx_report_with(&db.store, "infra", month(4, Compare::None), &core).await);
    let mut conn = db.store.conn().await.unwrap();
    let expired = conn.remna_events().expire(0, 90, 1_000).await.unwrap();
    let scrubbed = conn.remna_events().scrub_addresses(0, 1_000).await.unwrap();
    drop(conn);
    assert_eq!((expired.changed, scrubbed.changed), (1, 1));
    let after = shown(&ctx_report_with(&db.store, "infra", month(4, Compare::None), &core).await);
    assert_eq!(before, after);
    assert!(!after.1.is_empty());
    db.cleanup().await;
}
