use super::guard::{Refusal, parse, refusal};
use super::*;
use crate::context::{OwnAddress, OwnPlace};
use chrono::TimeZone;
use serde_json::json;
use std::net::IpAddr;

const OFFICE: &str = "203.0.113.7";
const HOME: &str = "198.51.100.24";

fn at(hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 10, hour, minute, 0).unwrap()
}

fn ip(raw: &str) -> IpAddr {
    raw.parse().unwrap()
}

fn config(value: serde_json::Value) -> ModuleConfig {
    ModuleConfig::from_value(&value)
}

fn node(n: u128) -> BlockNode {
    BlockNode {
        uuid: Uuid::from_u128(n),
        name: format!("NL-{n}"),
        connected: true,
        trouble: None,
        version: None,
        epoch: "1|".into(),
        started_at: None,
    }
}

fn block(id: i64, address: &str, created: DateTime<Utc>) -> Block {
    Block {
        id,
        address: address.into(),
        reason: String::new(),
        admin: None,
        nodes: None,
        created_at: created,
        until: None,
        lifted_at: None,
    }
}

fn mark(n: u128, synced: DateTime<Utc>) -> Mark {
    Mark {
        node_uuid: Uuid::from_u128(n),
        epoch: "1|".into(),
        synced_at: synced,
    }
}

fn seconds(plan: &Plan<'_>) -> Vec<u64> {
    plan.orders.iter().map(|order| order.seconds).collect()
}

#[test]
fn список_не_блокировать_читается_по_адресам_и_подсетям() {
    assert_eq!(
        Settings::parse(&ModuleConfig::default()).unwrap(),
        Settings::default()
    );
    let read = Settings::parse(&config(
        json!({"protected": "203.0.113.0/28, 198.51.100.24\n2001:db8::/48; [2001:db8:1::5]"}),
    ))
    .unwrap();
    assert_eq!(read.protected.len(), 4);
    let held = |raw: &str| read.protected.iter().any(|range| range.holds(ip(raw)));
    for inside in [OFFICE, HOME, "2001:db8:0:5::1", "2001:db8:1::5"] {
        assert!(held(inside), "{inside}");
    }
    for outside in ["203.0.113.16", "198.51.100.25", "2001:db8:1::6"] {
        assert!(!held(outside), "{outside}");
    }
    for bad in ["офис", "203.0.113.0/33", "203.0.113.0/x", "2001:db8::/129"] {
        let err = Settings::parse(&config(json!({ "protected": bad }))).unwrap_err();
        assert!(err.to_string().contains("Не блокировать"), "{bad}: {err}");
    }
    let many: Vec<String> = (0..=PROTECTED_MAX)
        .map(|n| format!("2001:db8::{n:x}"))
        .collect();
    assert!(Settings::parse(&config(json!({"protected": many.join(" ")}))).is_err());
}

#[test]
fn заблокировать_можно_только_один_обычный_адрес() {
    assert_eq!(parse(" 203.0.113.7 "), Ok(ip(OFFICE)));
    assert_eq!(parse("203.0.113.7/32"), Ok(ip(OFFICE)));
    assert_eq!(parse("::ffff:203.0.113.7"), Ok(ip(OFFICE)));
    assert_eq!(parse("[2001:db8::7]"), Ok(ip("2001:db8::7")));
    for wrong in [
        "",
        "адрес",
        "203.0.113",
        "203.0.113.256",
        "example.com",
        "203.0.113.7:443",
    ] {
        assert_eq!(parse(wrong), Err(Refusal::NotAddress), "{wrong}");
    }
    for wide in [
        "203.0.113.0/24",
        "0.0.0.0/0",
        "203.0.113.7/31",
        "2001:db8::/64",
        "::/0",
    ] {
        assert_eq!(parse(wide), Err(Refusal::Subnet), "{wide}");
    }
    for inner in [
        "10.1.2.3",
        "192.168.0.1",
        "172.16.5.5",
        "127.0.0.1",
        "100.64.0.1",
        "169.254.1.1",
        "0.0.0.0",
        "255.255.255.255",
        "::1",
        "fd00::1",
        "fe80::1",
        "::ffff:10.0.0.1",
    ] {
        assert_eq!(parse(inner), Err(Refusal::Private), "{inner}");
    }
    assert!(Refusal::Subnet.text().contains("Ingress Filter"));
}

#[test]
fn свои_адреса_заблокировать_нельзя() {
    let own = |raw: &str, place: OwnPlace, name: &str| OwnAddress {
        ip: ip(raw),
        place,
        name: name.into(),
    };
    let known = [
        own("192.0.2.1", OwnPlace::Node, "NL-1"),
        own("192.0.2.2", OwnPlace::Host, "Нидерланды"),
        own("192.0.2.3", OwnPlace::Panel, ""),
        own("192.0.2.4", OwnPlace::Subscription, ""),
        own("192.0.2.5", OwnPlace::Remnawave, ""),
        own("::ffff:192.0.2.6", OwnPlace::Node, "DE-1"),
    ];
    let settings = Settings::parse(&config(json!({"protected": "203.0.113.0/28"}))).unwrap();
    let said = |raw: &str, yours: Option<&str>| {
        refusal(ip(raw), &settings, &known, yours.map(ip)).map(|found| found.text())
    };
    for (raw, words) in [
        ("192.0.2.1", "вашей ноды «NL-1»"),
        ("192.0.2.2", "хост «Нидерланды»"),
        ("192.0.2.3", "вашей панели"),
        ("192.0.2.4", "страницы подписки"),
        ("192.0.2.5", "вашей Remnawave"),
        ("192.0.2.6", "вашей ноды «DE-1»"),
        (OFFICE, "Не блокировать"),
    ] {
        let text = said(raw, None).unwrap_or_default();
        assert!(text.contains(words), "{raw}: {text}");
    }
    assert!(said(HOME, Some(HOME)).unwrap().contains("ваш адрес"));
    assert!(said(HOME, Some("::ffff:198.51.100.24")).is_some());
    assert!(said("2001:db8:5::9", Some("2001:db8:5::1")).is_some());
    assert_eq!(said("2001:db8:6::9", Some("2001:db8:5::1")), None);
    assert_eq!(said(HOME, Some("198.51.100.25")), None);
    assert_eq!(said(HOME, None), None);
}

#[test]
fn нода_получает_список_когда_это_нужно() {
    let here = node(1);
    let live = [block(1, OFFICE, at(9, 0))];
    let due = |mark: Option<&Mark>, node: &BlockNode, now| {
        plan(node, &live, &[], mark, None, now).is_some()
    };
    assert!(due(None, &here, at(9, 1)));
    let fresh = mark(1, at(9, 1));
    assert!(!due(Some(&fresh), &here, at(9, 5)));
    assert!(due(Some(&fresh), &here, at(9, 11)));
    assert!(due(Some(&mark(1, at(9, 0))), &here, at(9, 1)));
    let restarted = BlockNode {
        started_at: Some(at(9, 3)),
        ..node(1)
    };
    assert!(due(Some(&fresh), &restarted, at(9, 5)));
    let reconnected = BlockNode {
        epoch: "2|".into(),
        ..node(1)
    };
    assert!(due(Some(&fresh), &reconnected, at(9, 5)));
    let older = [block(7, OFFICE, at(8, 0))];
    assert!(plan(&here, &older, &[], Some(&fresh), None, at(9, 5)).is_none());
    assert!(plan(&here, &older, &[], Some(&fresh), Some(7), at(9, 5)).is_some());
    assert!(plan(&here, &[], &[], None, None, at(9, 5)).is_none());
}

#[test]
fn нода_получает_только_своё_и_остаток_срока() {
    let mut chosen = block(1, OFFICE, at(9, 0));
    chosen.nodes = Some(vec![Uuid::from_u128(2)]);
    let mut short = block(2, HOME, at(9, 0));
    short.until = Some(at(10, 0));
    let live = [chosen, short];
    let first = node(1);
    let one = plan(&first, &live, &[], None, None, at(9, 30)).unwrap();
    assert_eq!(seconds(&one), [1_800]);
    let second = node(2);
    let two = plan(&second, &live, &[], None, None, at(9, 30)).unwrap();
    assert_eq!(seconds(&two), [0, 1_800]);
    let late = plan(&first, &live, &[], None, None, at(10, 0));
    assert!(late.is_none(), "истёкшее на ноду не уходит");
}

#[test]
fn снятое_уходит_на_ноду_один_раз_и_до_нового_срока() {
    let here = node(1);
    let mut lifted = block(1, OFFICE, at(8, 0));
    lifted.lifted_at = Some(at(9, 0));
    let gone = [lifted.clone()];
    let lifts = |live: &[Block], mark: &Mark, touched| {
        plan(&here, live, &gone, Some(mark), touched, at(9, 30))
            .map(|found| found.lifts)
            .unwrap_or_default()
    };
    assert_eq!(lifts(&[], &mark(1, at(8, 30)), None), [OFFICE]);
    assert_eq!(lifts(&[], &mark(1, at(9, 0)), None), [OFFICE]);
    assert!(lifts(&[], &mark(1, at(9, 1)), None).is_empty());
    assert_eq!(lifts(&[], &mark(1, at(9, 1)), Some(1)), [OFFICE]);
    assert!(plan(&here, &[], &gone, None, None, at(9, 30)).is_none());
    let again = [block(2, OFFICE, at(9, 20))];
    assert!(
        lifts(&again, &mark(1, at(9, 0)), None).is_empty(),
        "нода уже сняла прежнюю блокировку"
    );
    assert_eq!(
        lifts(&again, &mark(1, at(8, 30)), None),
        [OFFICE],
        "пока ноды не было, остался прежний срок"
    );
}

#[test]
fn в_уведомлении_сказано_что_сделала_панель() {
    let said = |action: &str, state: &str, present: bool, note: Option<&str>| {
        outcome_text(&Notice {
            client_id: 1,
            title: "iPhone".into(),
            action: action.into(),
            state: state.into(),
            present,
            note: note.map(str::to_string),
        })
    };
    assert!(said(NOTIFY, DONE, true, None).contains("только сообщает"));
    assert!(said(UNLINK, DONE, false, None).contains("отвязала"));
    assert!(said(DISABLE, OFF, true, None).contains("выключила подписку"));
    assert!(said(DISABLE, DONE, true, Some("подписка уже была выключена")).contains("уже была"));
    assert!(said(UNLINK, FAILED, true, Some("нет связи")).contains("нет связи"));
    assert!(said(DISABLE, FAILED, true, Some("нет связи")).contains("нет связи"));
}

#[test]
fn модуль_выключен_и_работает_минутными_задачами() {
    assert!(!ModuleId::Blocks.info().enabled_by_default);
    let names = |tasks: Vec<ScheduledTask>| tasks.iter().map(|t| t.name).collect::<Vec<_>>();
    assert_eq!(names(BlocksModule.tasks()), [NODES_TASK, DEVICES_TASK]);
    assert_eq!(names(BlocksModule.cleanup_tasks()), [SWEEP_TASK]);
    assert!(
        BlocksModule
            .validate_config(&ModuleConfig::default())
            .is_ok()
    );
    assert_eq!(BlocksModule.settings_schema().len(), 1);
    assert_eq!(action_title(NOTIFY), "только сообщить");
    for action in ACTIONS {
        assert!(!action_title(action).is_empty());
    }
}

#[test]
fn адрес_не_попадает_в_отладочный_вывод() {
    let order = AddressOrder {
        address: OFFICE.into(),
        seconds: 60,
    };
    let own = OwnAddress {
        ip: ip(OFFICE),
        place: OwnPlace::Node,
        name: "NL-1".into(),
    };
    let range = Range::parse(OFFICE).unwrap();
    let told = format!(
        "{order:?} {own:?} {range:?} {:?}",
        block(1, OFFICE, at(9, 0))
    );
    assert!(!told.contains("203.0.113"), "{told}");
}
