use super::*;
use crate::catalog::limits::SubFacts;
use chrono::TimeZone;
use sn_domain::ids::ClientId;
use sn_domain::traffic::GIB;

fn at(month: u32, day: u32, hour: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, month, day, hour, 0, 0).unwrap()
}

fn offset(hours: i32) -> FixedOffset {
    FixedOffset::east_opt(hours * 3600).unwrap()
}

fn node(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn input() -> QuotaInput {
    QuotaInput {
        enabled: true,
        title: "  Игровые   серверы ".into(),
        title_en: None,
        nodes: vec![node(1), node(1), node(2)],
        squad: None,
        audience: Audience::All,
        traffic: TrafficScope::Any,
        tariff_ids: Vec::new(),
        devices_min: None,
        period: QuotaPeriod::Month,
        limit_gb: 10.0,
        per_device: false,
        warn: false,
        alert: false,
        cut_squad: Some(node(10)),
        fallback_squad: None,
        message: None,
        message_en: None,
        note: None,
    }
}

fn sub() -> Sub {
    Sub {
        facts: SubFacts {
            subscription_id: SubscriptionId(1),
            client_id: ClientId(1),
            tariff_id: None,
            trial: false,
            unlimited: true,
            devices: None,
        },
        remna_user_id: RemnaUserId(7),
        active: true,
        anchor: at(10, 31, 9),
    }
}

fn day(at: DateTime<Utc>, usage: &[(u128, u64)]) -> NodeDay {
    NodeDay {
        day: at.date_naive(),
        users: HashMap::from([(
            RemnaUserId(7),
            usage.iter().map(|(n, gb)| (node(*n), gb * GIB)).collect(),
        )]),
    }
}

struct Run {
    rule: QuotaRule,
    counter: Option<Counter>,
    bought: Bought,
}

impl Run {
    fn new(period: QuotaPeriod) -> Self {
        Run {
            rule: QuotaRule {
                period,
                ..validate(&input(), at(11, 1, 0)).unwrap()
            },
            counter: None,
            bought: HashMap::new(),
        }
    }

    fn step(&mut self, now: DateTime<Utc>, days: &[NodeDay]) -> u64 {
        let nodes: HashSet<Uuid> = self.rule.nodes.iter().copied().collect();
        let counted = if self.rule.scanned_at.is_some() {
            self.rule.counted_nodes.iter().copied().collect()
        } else {
            HashSet::new()
        };
        let pass = Pass {
            rule: &self.rule,
            counted,
            nodes,
            days,
            bought: &self.bought,
            today: now.date_naive(),
            now,
            offset: offset(0),
        };
        if let Some(next) = pass.advance(&sub(), self.counter.as_ref(), self.rule.limit_bytes) {
            self.counter = Some(next);
        }
        self.rule.scanned_at = Some(now);
        self.rule.counted_nodes = self.rule.nodes.clone();
        self.counter.map_or(0, |c| c.used() / GIB)
    }
}

#[test]
fn окна_суток_недели_и_месяца_идут_по_часам_панели() {
    let window = |period, now, hours| {
        let found = quota_window(period, now, now, offset(hours));
        (found.starts_at, found.ends_at)
    };
    assert_eq!(
        window(QuotaPeriod::Month, at(11, 30, 22), 0),
        (at(11, 1, 0), at(12, 1, 0))
    );
    assert_eq!(
        window(QuotaPeriod::Month, at(10, 31, 22), 3),
        (at(10, 31, 21), at(11, 30, 21))
    );
    assert_eq!(
        window(QuotaPeriod::Day, at(11, 5, 22), 3),
        (at(11, 5, 21), at(11, 6, 21))
    );
}

#[test]
fn месяц_со_дня_оплаты_не_сдвигается_на_коротких_месяцах() {
    let window = |now| {
        let found = quota_window(QuotaPeriod::Billing, at(8, 31, 9), now, offset(0));
        (found.starts_at, found.ends_at)
    };
    assert_eq!(window(at(8, 31, 10)), (at(8, 31, 9), at(9, 30, 9)));
    assert_eq!(window(at(9, 30, 8)), (at(8, 31, 9), at(9, 30, 9)));
    assert_eq!(window(at(9, 30, 9)), (at(9, 30, 9), at(10, 31, 9)));
    assert_eq!(window(at(11, 15, 0)), (at(10, 31, 9), at(11, 30, 9)));
    let ahead = quota_window(QuotaPeriod::Billing, at(9, 5, 9), at(8, 20, 0), offset(0));
    assert_eq!(ahead.starts_at, at(8, 5, 9));
}

#[test]
fn расход_копится_по_дням_и_начинается_заново_в_новом_окне() {
    let mut run = Run::new(QuotaPeriod::Month);
    assert_eq!(
        run.step(at(11, 10, 10), &[day(at(11, 10, 0), &[(1, 40)])]),
        0
    );
    assert_eq!(
        run.step(at(11, 10, 11), &[day(at(11, 10, 0), &[(1, 43), (3, 99)])]),
        3
    );
    assert_eq!(
        run.step(
            at(11, 12, 1),
            &[
                day(at(11, 10, 0), &[(1, 44)]),
                day(at(11, 11, 0), &[(2, 5)]),
                day(at(11, 12, 0), &[(1, 1)]),
            ]
        ),
        10
    );
    assert!(run.counter.unwrap().over());
    assert_eq!(
        run.step(at(11, 12, 2), &[day(at(11, 12, 0), &[(1, 1)])]),
        10
    );
    let later = at(12, 1, 0);
    assert_eq!(
        run.step(
            later,
            &[day(at(11, 12, 0), &[(1, 1)]), day(later, &[(1, 2)])]
        ),
        0
    );
    assert!(!run.counter.unwrap().over());
    assert_eq!(run.step(at(12, 1, 1), &[day(later, &[(1, 4)])]), 2);
}

#[test]
fn смена_нод_не_приписывает_старый_расход() {
    let mut run = Run::new(QuotaPeriod::Month);
    let today = at(11, 10, 0);
    run.step(at(11, 10, 10), &[day(today, &[(1, 1), (3, 70)])]);
    assert_eq!(
        run.step(at(11, 10, 11), &[day(today, &[(1, 4), (3, 70)])]),
        3
    );
    run.rule.nodes = vec![node(3)];
    run.rule.scanned_at = None;
    assert_eq!(
        run.step(at(11, 10, 12), &[day(today, &[(1, 4), (3, 70)])]),
        3
    );
    assert_eq!(
        run.step(at(11, 10, 13), &[day(today, &[(1, 9), (3, 72)])]),
        5
    );
}

#[test]
fn форма_проверяет_серверы_действия_и_заглушку() {
    let now = at(11, 1, 0);
    let rule = validate(&input(), now).unwrap();
    assert_eq!(rule.title, "Игровые серверы");
    assert_eq!(rule.nodes, [node(1), node(2)]);
    assert_eq!(rule.limit_bytes, 10 * GIB);
    let refused = |change: fn(&mut QuotaInput)| {
        let mut input = input();
        change(&mut input);
        validate(&input, now).is_err()
    };
    assert!(refused(|i| i.title = " ".into()));
    assert!(refused(|i| i.nodes.clear()));
    assert!(refused(|i| i.cut_squad = None));
    assert!(refused(|i| i.fallback_squad = i.cut_squad));
    assert!(refused(|i| i.limit_gb = 0.0));
    assert!(refused(|i| i.message = Some("{когда} {nope}".into())));
    let squad = validate(
        &QuotaInput {
            squad: Some(node(5)),
            ..input()
        },
        now,
    )
    .unwrap();
    assert!(squad.nodes.is_empty());
}

#[test]
fn заглушка_одного_правила_не_снимается_другим() {
    let now = at(11, 1, 0);
    let first = QuotaRule {
        id: 1,
        fallback_squad: Some(node(11)),
        ..validate(&input(), now).unwrap()
    };
    let second = QuotaRule {
        id: 2,
        cut_squad: Some(node(11)),
        ..first.clone()
    };
    let calm = QuotaRule {
        id: 3,
        cut_squad: Some(node(12)),
        ..first.clone()
    };
    assert!(clashes(&second, std::slice::from_ref(&first)));
    assert!(!clashes(&calm, std::slice::from_ref(&first)));
    assert!(!clashes(&first, std::slice::from_ref(&first)));
}
