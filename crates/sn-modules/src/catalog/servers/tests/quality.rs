use super::*;
use crate::catalog::servers::quality::measure;
use crate::context::ReachTarget;
use crate::ip_networks::NetworkKind;
use sn_agent::quality::Quality;
use sn_agent::sockets::{Info, Seen};
use std::time::Instant;

const FIRST: u32 = 64_500;
const SECOND: u32 = 64_501;

pub fn network(ip: IpAddr) -> Option<IpNetwork> {
    let (asn, name, kind) = match ip.to_string().as_str() {
        text if text.starts_with("203.0.113.") => (FIRST, "Первый", NetworkKind::Mobile),
        text if text.starts_with("2001:db8:") => (FIRST, "Первый", NetworkKind::Mobile),
        text if text.starts_with("198.51.100.") => (SECOND, "Второй", NetworkKind::Home),
        text if text.starts_with("192.0.2.") => (64_600, "Хостер", NetworkKind::Hosting),
        _ => return None,
    };
    Some(IpNetwork {
        asn: Some(asn),
        name: Some(name.to_string()),
        country: Some("RU".to_string()),
        kind,
    })
}

fn logs(value: f64, times: i64) -> i64 {
    (value.ln() * 1000.0).round() as i64 * times
}

fn row(net: &str, mbit: f64, stuck: i64) -> Value {
    json!([
        net,
        12,
        200,
        20_000,
        120,
        50,
        logs(mbit * 125_000.0, 50),
        200,
        logs(60_000.0, 200),
        100 - stuck,
        stuck
    ])
}

fn batch(rows: &[Value]) -> String {
    json!({ "agent": AGENT, "failed": false, "rows": rows }).to_string()
}

fn fresh() -> Value {
    with(json!({ "agent": AGENT }))
}

impl Bench {
    fn measure(&self, on: bool) {
        *self.core.config.lock().unwrap() =
            ModuleConfig::from_value(&json!({ "quality": if on { "true" } else { "false" } }));
    }

    async fn aim(&self) {
        self.module
            .run_task(&self.ctx(), QUALITY_TASK)
            .await
            .unwrap();
    }

    async fn quality(&self, token: &str, body: impl Into<Body>) -> (StatusCode, String) {
        self.post("/quality", token, body).await
    }

    async fn measured(&self, name: &str, ports: &[u16]) -> (i64, String) {
        let (id, token) = self.joined(name).await;
        self.ok("PUT", &format!("/{id}"), json!({ "ports": ports }))
            .await;
        self.core.pass(Span::minutes(1));
        let (status, _) = self.report(&token, fresh().to_string()).await;
        assert_eq!(status, StatusCode::OK);
        (id, token)
    }

    async fn usual(&self, id: i64, asn: u32, mbit: f64) {
        let now = self.core.now().to_rfc3339();
        let speed = logs(mbit * 125_000.0, 1);
        let delay = logs(60_000.0, 1);
        self.run(&format!(
            "INSERT INTO agent_networks (asn, name, kind) VALUES ({asn}, 'Первый', 'mobile') \
             ON CONFLICT DO NOTHING"
        ))
        .await;
        self.run(&format!(
            "INSERT INTO agent_quality (server_id, at, asn, people, active, sent, lost, speeds, speed, \
                    delays, delay, passed, stuck) \
             SELECT {id}, t, {asn}, 12, 200, 20000, 120, 50, {speed} * 50, 200, {delay} * 200, 100, 0 \
             FROM generate_series(date_trunc('hour', '{now}'::timestamptz) - interval '13 days', \
                                  date_trunc('hour', '{now}'::timestamptz) - interval '3 hours', interval '1 hour') t"
        ))
        .await;
    }
}

#[test]
fn новый_агент_и_панель_понимают_замеры_друг_друга() {
    assert_eq!(
        sn_agent::send::QUALITY,
        format!("/api/public/m/{}/quality", ModuleId::Servers.as_str())
    );
    let mut agent = Quality::default();
    agent.watch(&[443], Instant::now());
    let seen = |id: u64, remote: &str, acked: u64| Seen {
        id,
        port: 443,
        remote: remote.parse().unwrap(),
        open: true,
        info: Info {
            acked,
            sent: 3000,
            lost: 30,
            rtt_us: 60_000,
            rate: 3_000_000,
            ..Info::default()
        },
    };
    agent.begin();
    agent.end();
    agent.begin();
    agent.record(&seen(1, "203.0.113.7", 4_000_000));
    agent.record(&seen(2, "203.0.113.8", 4_000_000));
    agent.record(&seen(3, "2001:db8:5:6::7", 30_000));
    agent.end();
    let bodies = agent.take();
    let batch = measure::Batch::parse(bodies[0].as_bytes()).unwrap();
    assert!(!batch.failed);
    assert_eq!(batch.rows.len(), 2);
    let row = batch.rows[0];
    assert_eq!(row.net.to_string(), "203.0.113.0");
    assert_eq!(
        (row.sum.people, row.sum.active, row.sum.sent, row.sum.lost),
        (2, 2, 6000, 60)
    );
    assert_eq!((row.sum.speeds, row.sum.delays, row.sum.passed), (2, 2, 2));
    assert_eq!(row.sum.speed, logs(3_000_000.0, 2));
    assert_eq!(row.sum.delay, logs(60_000.0, 2));
    assert_eq!(batch.rows[1].net.to_string(), "2001:db8:5::");
    assert_eq!(batch.rows[1].sum.speeds, 0);
    assert_eq!(bodies.len(), 1);
    const { assert!(sn_agent::quality::BODY_LONGEST + 1024 < intake::QUALITY_MAX) };
}

#[tokio::test]
async fn пока_качество_связи_выключено_ничего_не_собирается() {
    let Some(b) = bench().await else {
        return;
    };
    let (id, token) = b.measured("DE-1", &[443]).await;
    let (status, reply) = b.report(&token, fresh().to_string()).await;
    assert_eq!((status, reply.as_str()), (StatusCode::OK, "interval=60\n"));
    let (status, reply) = b
        .quality(&token, batch(&[row("203.0.113.0", 20.0, 0)]))
        .await;
    assert_eq!((status, reply.as_str()), (StatusCode::NOT_FOUND, ""));
    b.aim().await;
    assert!(b.core.calls.lock().unwrap().is_empty());
    for table in ["agent_quality", "agent_networks"] {
        assert_eq!(
            b.number(&format!("SELECT count(*) FROM {table}")).await,
            0,
            "{table}"
        );
    }
    let view = b.ok("GET", "/quality", Value::Null).await;
    assert_eq!(view["on"], false);
    assert_eq!(view["servers"], json!([]));
    assert_eq!(b.ok("GET", "/status", Value::Null).await["quality"], false);

    b.measure(true);
    b.core.pass(Span::minutes(1));
    let (_, reply) = b.report(&token, fresh().to_string()).await;
    assert_eq!(reply, "interval=60\nports=443\n");
    assert_eq!(
        b.quality(&token, batch(&[row("203.0.113.0", 20.0, 0)]))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(b.number("SELECT count(*) FROM agent_quality").await, 1);

    b.measure(false);
    b.core.pass(Span::minutes(1));
    let (_, reply) = b.report(&token, fresh().to_string()).await;
    assert_eq!(reply, "interval=60\n");
    assert_eq!(b.ok("GET", "/quality", Value::Null).await["on"], false);
    assert_eq!(b.server(id).await["ports"], json!([443]));
    b.db.cleanup().await;
}

#[tokio::test]
async fn порты_берутся_у_ноды_а_вписанные_важнее() {
    let Some(b) = bench().await else {
        return;
    };
    b.measure(true);
    let node = b.core.nodes[0].uuid;
    let target = |port| ReachTarget { port, sni: None };
    *b.core.reach.lock().unwrap() = vec![ReachNode {
        uuid: node,
        name: "Германия".into(),
        address: "node.example.com".into(),
        serving: true,
        targets: vec![
            target(8443),
            target(443),
            ReachTarget {
                port: 443,
                sni: Some("example.com".into()),
            },
        ],
    }];
    let (id, token) = b.joined("DE-1").await;
    let uri = format!("/{id}");
    b.aim().await;
    assert_eq!(b.server(id).await["node_ports"], json!([]));
    b.ok("PUT", &uri, json!({ "node": node })).await;
    b.aim().await;
    assert_eq!(
        b.server(id).await["node_ports"],
        json!([]),
        "раз в пять минут"
    );
    b.core.pass(Span::minutes(5));
    b.aim().await;
    assert_eq!(b.server(id).await["node_ports"], json!([443, 8443]));
    assert_eq!(
        *b.core.calls.lock().unwrap(),
        [
            "reach_nodes",
            "refresh_ip_book",
            "reach_nodes",
            "refresh_ip_book"
        ]
    );
    let ports = async || {
        b.core.pass(Span::minutes(1));
        let (_, reply) = b.report(&token, fresh().to_string()).await;
        let mut pace = sn_agent::pace::Pace::default();
        pace.next(sn_agent::pace::Outcome::Accepted(reply));
        pace.ports().to_vec()
    };
    assert_eq!(ports().await, [443, 8443]);

    let view = b
        .ok("PUT", &uri, json!({ "ports": [2053, 443, 2053] }))
        .await;
    assert_eq!(view["servers"][0]["ports"], json!([443, 2053]));
    assert_eq!(ports().await, [443, 2053]);
    b.ok("PUT", &uri, json!({ "ports": [2053, 443] })).await;
    for bad in [
        json!([0]),
        json!([65_536]),
        json!([-1]),
        json!((1..=17).collect::<Vec<i32>>()),
    ] {
        let (status, _) = b.boss("PUT", &uri, json!({ "ports": bad })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    b.ok("PUT", &uri, json!({ "ports": [] })).await;
    assert_eq!(ports().await, [443, 8443]);
    let changes = b
        .texts(&format!(
            "SELECT details->>'from' || ' -> ' || (details->>'to') FROM audit_log \
             WHERE action = '{CHANGED_AUDIT}' AND details->'to' ? 'ports' ORDER BY id"
        ))
        .await;
    assert_eq!(
        changes,
        [
            "{\"ports\": null} -> {\"ports\": \"443, 2053\"}",
            "{\"ports\": \"443, 2053\"} -> {\"ports\": null}"
        ]
    );

    b.ok("PUT", &uri, json!({ "node": null })).await;
    b.core.pass(Span::minutes(5));
    b.aim().await;
    assert!(ports().await.is_empty());
    b.ok("DELETE", &uri, json!({})).await;
    assert_eq!(b.number("SELECT count(*) FROM agent_ports").await, 0);
    b.db.cleanup().await;
}

#[tokio::test]
async fn в_базе_остаются_операторы_а_не_адреса() {
    let Some(b) = bench().await else {
        return;
    };
    b.measure(true);
    let (id, token) = b.measured("DE-1", &[443]).await;
    let rows = [
        row("203.0.113.0", 20.0, 0),
        row("2001:db8:5::", 20.0, 0),
        row("198.51.100.0", 50.0, 0),
        row("233.252.0.0", 5.0, 0),
    ];
    for _ in 0..2 {
        let (status, _) = b.quality(&token, batch(&rows)).await;
        assert_eq!(status, StatusCode::OK);
    }
    let mut stored = Vec::new();
    for table in b
        .texts(
            "SELECT table_name::text FROM information_schema.tables \
             WHERE table_schema = current_schema() AND table_type = 'BASE TABLE'",
        )
        .await
    {
        stored.extend(
            b.texts(&format!("SELECT row_to_json(t)::text FROM \"{table}\" t"))
                .await,
        );
    }
    let all = stored.join("\n");
    assert!(all.contains("Первый"), "{all}");
    for part in ["203.0.113", "2001:db8", "198.51.100", "233.252"] {
        assert!(!all.contains(part), "{part}");
    }
    let kept = b
        .texts(
            "SELECT asn || ' ' || people || ' ' || active || ' ' || passed FROM agent_quality ORDER BY asn",
        )
        .await;
    assert_eq!(
        kept,
        ["0 12 400 200", "64500 24 800 400", "64501 12 400 200"]
    );
    let view = b.ok("GET", "/quality?span=day", Value::Null).await;
    assert_eq!(view["servers"][0]["id"], id);
    let text = view.to_string();
    assert!(!text.contains("203.0.113"), "{text}");
    b.db.cleanup().await;
}

#[tokio::test]
async fn без_справочника_сетей_замеры_не_хранятся() {
    let Some(b) = bench().await else {
        return;
    };
    b.measure(true);
    *b.core.book.lock().unwrap() = false;
    let (_, token) = b.measured("DE-1", &[443]).await;
    let (status, _) = b
        .quality(&token, batch(&[row("203.0.113.0", 20.0, 0)]))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(b.number("SELECT count(*) FROM agent_quality").await, 0);
    let view = b.ok("GET", "/quality", Value::Null).await;
    assert_eq!(view["ready"], false);
    assert_eq!(view["servers"][0]["state"], "ok");
    b.db.cleanup().await;
}

#[tokio::test]
async fn чужие_большие_и_частые_замеры_отклоняются() {
    let Some(b) = bench().await else {
        return;
    };
    b.measure(true);
    let (id, token) = b.measured("DE-1", &[443]).await;
    let good = batch(&[row("203.0.113.0", 20.0, 0)]);
    let other = secret::token();
    for wrong in ["", "sna_", other.as_str()] {
        assert_eq!(
            b.quality(wrong, good.clone()).await,
            (StatusCode::UNAUTHORIZED, String::new())
        );
    }
    let big = json!({ "rows": [], "x": "x".repeat(intake::QUALITY_MAX) }).to_string();
    assert_eq!(
        b.quality(&token, big).await.0,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    for broken in ["", "[]", "{}", "не json"] {
        assert_eq!(
            b.quality(&token, broken).await.0,
            StatusCode::BAD_REQUEST,
            "{broken}"
        );
    }
    b.core.pass(Span::minutes(1));
    for _ in 0..20 {
        assert_eq!(b.quality(&token, good.clone()).await.0, StatusCode::OK);
    }
    assert_eq!(
        b.quality(&token, good.clone()).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        b.report(&token, fresh().to_string()).await.0,
        StatusCode::OK,
        "замеры не мешают показателям"
    );
    b.core.pass(Span::minutes(1));
    b.ok("POST", &format!("/{id}/revoke"), json!({})).await;
    assert_eq!(b.quality(&token, good).await.0, StatusCode::UNAUTHORIZED);
    b.db.cleanup().await;
}

#[tokio::test]
async fn таблица_показывает_операторов_и_что_хуже_обычного() {
    let Some(b) = bench().await else {
        return;
    };
    b.measure(true);
    let (germany, token) = b.measured("DE-1", &[443]).await;
    let (finland, other) = b.measured("FI-1", &[443]).await;
    let (waiting, _) = b.add("Не установлен").await;
    b.usual(germany, FIRST, 24.0).await;
    b.usual(finland, FIRST, 24.0).await;
    b.quality(
        &token,
        batch(&[row("203.0.113.0", 22.0, 41), row("198.51.100.0", 60.0, 0)]),
    )
    .await;
    b.quality(&other, batch(&[row("203.0.113.0", 23.0, 0)]))
        .await;

    for span in ["hours", "day", "week"] {
        let view = b
            .ok("GET", &format!("/quality?span={span}"), Value::Null)
            .await;
        let names: Vec<&str> = view["operators"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["Первый", "Второй"], "{span}");
        assert_eq!(view["operators"][0]["kind"], "mobile");
        assert_eq!(view["operators"][0]["key"], "64500");
        assert!(view["operators"][0].get("networks").is_none());
        let servers = view["servers"].as_array().unwrap();
        assert_eq!(servers.len(), 2, "{servers:?}");
        assert!(servers.iter().all(|s| s["id"] != waiting));
    }
    let view = b.ok("GET", "/quality?span=hours", Value::Null).await;
    let cell = &view["servers"][0]["cells"][0];
    assert_eq!(cell["now"]["speed"], 22.0, "{cell}");
    assert_eq!(cell["now"]["stuck"], 41.0);
    assert_eq!(cell["usual"]["speed"], 24.0);
    assert_eq!(cell["usual"]["stuck"], 0.0);
    assert_eq!(
        cell["worse"],
        json!([{ "level": "bad", "reason": "stuck" }])
    );
    let second = &view["servers"][0]["cells"][1];
    assert_eq!(second["now"]["speed"], 60.0);
    assert_eq!(second["usual"], Value::Null);
    assert_eq!(second["worse"], json!([]));
    assert_eq!(view["servers"][1]["id"], finland);
    assert_eq!(view["servers"][1]["cells"][0]["worse"], json!([]));
    assert_eq!(view["servers"][1]["cells"][1], Value::Null);

    let hours = b
        .ok(
            "GET",
            &format!("/quality/{germany}?span=hours&operator=64500"),
            Value::Null,
        )
        .await;
    assert_eq!(hours["from"], "2026-12-09T13:00:00Z");
    for series in ["speed", "stuck", "loss", "delay"] {
        assert_eq!(hours[series].as_array().unwrap().len(), 24, "{series}");
    }
    assert_eq!(hours["speed"][0], 24.0);
    assert_eq!(hours["speed"][23], 22.0);
    assert_eq!(hours["speed"][22], Value::Null);
    assert_eq!(hours["stuck"][23], 41.0);
    let week = b
        .ok(
            "GET",
            &format!("/quality/{germany}?span=week&operator=64500"),
            Value::Null,
        )
        .await;
    assert_eq!(week["speed"].as_array().unwrap().len(), 168);
    let nothing = b
        .ok(
            "GET",
            &format!("/quality/{germany}?span=day&operator=нет"),
            Value::Null,
        )
        .await;
    assert!(
        nothing["speed"]
            .as_array()
            .unwrap()
            .iter()
            .all(Value::is_null)
    );
    b.db.cleanup().await;
}

#[tokio::test]
async fn видно_почему_сервер_не_измеряется() {
    let Some(b) = bench().await else {
        return;
    };
    b.measure(true);
    let (soon, soon_token) = b.measured("Скоро", &[443]).await;
    let (ports, _) = b.measured("Без портов", &[]).await;
    let (kernel, kernel_token) = b.measured("Ядро", &[443]).await;
    let (old, old_token) = b.joined("Старый").await;
    let (node, node_token) = b.joined("Нода").await;
    let uri = format!("/{node}");
    b.ok("PUT", &uri, json!({ "node": b.core.nodes[0].uuid }))
        .await;
    b.core.pass(Span::minutes(1));
    for (token, body) in [
        (&old_token, calm()),
        (&kernel_token, fresh()),
        (&soon_token, fresh()),
        (&node_token, fresh()),
    ] {
        b.report(token, body.to_string()).await;
    }
    let failed = json!({ "agent": AGENT, "failed": true, "rows": [] }).to_string();
    b.quality(&kernel_token, failed).await;

    let view = b.ok("GET", "/quality", Value::Null).await;
    assert_eq!(
        view["skipped"],
        json!([
            { "id": ports, "name": "Без портов", "why": "ports" },
            { "id": kernel, "name": "Ядро", "why": "kernel" },
            { "id": old, "name": "Старый", "why": "agent" }
        ])
    );
    let state = |view: &Value, id: i64| {
        let servers = view["servers"].as_array().unwrap();
        let found = servers.iter().find(|server| server["id"] == json!(id));
        found.map(|server| server["state"].as_str().unwrap().to_string())
    };
    assert_eq!(view["servers"].as_array().unwrap().len(), 2);
    assert_eq!(state(&view, soon).as_deref(), Some("soon"));
    assert_eq!(state(&view, node).as_deref(), Some("soon"));

    b.aim().await;
    b.quality(&soon_token, batch(&[])).await;
    let view = b.ok("GET", "/quality", Value::Null).await;
    assert_eq!(state(&view, soon).as_deref(), Some("ok"));
    assert_eq!(state(&view, node), None);
    let why = view["skipped"].as_array().unwrap().iter();
    let why = why.filter(|skipped| skipped["id"] == json!(node));
    assert_eq!(why.map(|s| &s["why"]).collect::<Vec<_>>(), ["ports"]);
    b.core.pass(Span::minutes(10));
    let view = b.ok("GET", "/quality", Value::Null).await;
    assert_eq!(state(&view, soon).as_deref(), Some("lost"));
    b.db.cleanup().await;
}

#[tokio::test]
async fn замеры_старше_двух_недель_удаляются() {
    let Some(b) = bench().await else {
        return;
    };
    b.measure(true);
    let (id, token) = b.measured("DE-1", &[443]).await;
    b.usual(id, FIRST, 24.0).await;
    b.quality(&token, batch(&[row("198.51.100.0", 60.0, 0)]))
        .await;
    assert_eq!(b.number("SELECT count(*) FROM agent_networks").await, 2);
    b.core.pass(Span::days(14) - Span::hours(1));
    b.module.run_task(&b.ctx(), CLEAN_TASK).await.unwrap();
    assert_eq!(b.number("SELECT count(*) FROM agent_quality").await, 1);
    assert_eq!(b.texts("SELECT name FROM agent_networks").await, ["Второй"]);
    b.core.pass(Span::hours(2));
    b.module.run_task(&b.ctx(), CLEAN_TASK).await.unwrap();
    for table in ["agent_quality", "agent_networks"] {
        assert_eq!(
            b.number(&format!("SELECT count(*) FROM {table}")).await,
            0,
            "{table}"
        );
    }
    b.db.cleanup().await;
}
