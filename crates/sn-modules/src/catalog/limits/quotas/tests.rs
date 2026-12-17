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
        sell: false,
        carry: false,
        show_client: false,
        early_percent: None,
        early_message: None,
        early_message_en: None,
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
        self.step_of(&sub(), now, days)
    }

    fn step_of(&mut self, sub: &Sub, now: DateTime<Utc>, days: &[NodeDay]) -> u64 {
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
            grace: Duration::minutes(20),
        };
        if let Some(next) = pass.advance(sub, self.counter.as_ref(), self.rule.limit_bytes) {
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

fn minute(month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, month, day, hour, minute, 0)
        .unwrap()
}

#[test]
fn после_перерыва_расход_прошлых_суток_не_попадает_в_текущие() {
    let week = |friday, saturday| {
        vec![
            day(at(11, 2, 0), &[(1, 2)]),
            day(at(11, 3, 0), &[(1, 2)]),
            day(at(11, 4, 0), &[(1, 2)]),
            day(at(11, 5, 0), &[(1, 2)]),
            day(at(11, 6, 0), &[(1, friday)]),
            day(at(11, 7, 0), &[(1, saturday)]),
        ]
    };
    let mut unseen = Run::new(QuotaPeriod::Day);
    unseen.step(at(11, 2, 10), &[day(at(11, 2, 0), &[])]);
    assert!(unseen.counter.is_none());
    assert_eq!(unseen.step(at(11, 7, 10), &week(2, 1)), 1);

    let mut known = Run::new(QuotaPeriod::Day);
    known.step(at(11, 2, 10), &[day(at(11, 2, 0), &[(1, 1)])]);
    assert!(known.counter.is_some());
    assert_eq!(known.step(at(11, 7, 10), &week(9, 1)), 1);
    assert_eq!(
        known.step(at(11, 7, 11), &[day(at(11, 7, 0), &[(1, 6)])]),
        6
    );
}

#[test]
fn простой_внутри_периода_засчитывается() {
    let mut run = Run::new(QuotaPeriod::Month);
    run.step(at(11, 10, 10), &[day(at(11, 10, 0), &[])]);
    assert_eq!(
        run.step(
            at(11, 12, 10),
            &[
                day(at(11, 10, 0), &[(1, 3)]),
                day(at(11, 11, 0), &[(1, 4)]),
                day(at(11, 12, 0), &[(1, 1)]),
            ]
        ),
        8
    );
}

#[test]
fn последние_минуты_старых_суток_не_попадают_в_новые() {
    let first = |now| {
        let mut run = Run::new(QuotaPeriod::Day);
        run.step(at(11, 1, 12), &[day(at(11, 1, 0), &[(1, 1)])]);
        run.step(now, &[day(at(11, 1, 0), &[(1, 1)])]);
        run
    };
    let mut run = first(minute(11, 1, 23, 50));
    assert_eq!(
        run.step(
            at(11, 2, 0),
            &[day(at(11, 1, 0), &[(1, 7)]), day(at(11, 2, 0), &[])]
        ),
        0
    );
    let mut run = first(minute(11, 1, 23, 59));
    assert_eq!(
        run.step(
            minute(11, 2, 0, 9),
            &[day(at(11, 1, 0), &[(1, 7)]), day(at(11, 2, 0), &[(1, 3)])]
        ),
        3
    );
}

#[test]
fn начало_периода_посреди_суток_берётся_от_ближайшей_проверки() {
    let start = at(11, 10, 9);
    let first = |now| {
        let mut run = Run::new(QuotaPeriod::Billing);
        run.step(at(11, 10, 1), &[day(at(11, 10, 0), &[(1, 1)])]);
        run.step(now, &[day(at(11, 10, 0), &[(1, 1)])]);
        run
    };
    let next = |run: &mut Run, now| {
        let anchored = Sub {
            anchor: start,
            ..sub()
        };
        run.step_of(&anchored, now, &[day(at(11, 10, 0), &[(1, 6)])])
    };
    assert_eq!(
        next(&mut first(minute(11, 10, 8, 52)), minute(11, 10, 9, 2)),
        0
    );
    assert_eq!(
        next(&mut first(minute(11, 10, 8, 58)), minute(11, 10, 9, 8)),
        5
    );
    assert_eq!(
        next(&mut first(minute(11, 10, 5, 0)), minute(11, 10, 9, 8)),
        0
    );
}

fn carrying(period: QuotaPeriod) -> Run {
    let mut run = Run::new(period);
    run.rule.carry = true;
    run
}

fn buy(run: &mut Run, at: DateTime<Utc>, gb: u64) {
    if let Some(counter) = &mut run.counter
        && counter.window_end > at
    {
        counter.extra += gb * GIB;
    }
    run.bought
        .entry(SubscriptionId(1))
        .or_default()
        .push((at, gb * GIB));
}

#[test]
fn докупленный_остаток_переходит_в_новый_период_один_раз() {
    let mut run = carrying(QuotaPeriod::Month);
    let empty = |at| day(at, &[]);
    run.step(at(11, 10, 10), &[empty(at(11, 10, 0))]);
    run.step(at(11, 10, 11), &[day(at(11, 10, 0), &[(1, 4)])]);
    buy(&mut run, at(11, 11, 0), 10);
    run.step(
        at(11, 30, 23),
        &[day(at(11, 10, 0), &[(1, 4)]), day(at(11, 30, 0), &[(1, 9)])],
    );
    assert_eq!(run.counter.unwrap().extra, 10 * GIB);
    run.step(
        at(12, 1, 0),
        &[day(at(11, 30, 0), &[(1, 9)]), empty(at(12, 1, 0))],
    );
    let carried = run.counter.unwrap();
    assert_eq!((carried.used(), carried.extra), (0, 7 * GIB));
    run.step(at(12, 1, 1), &[day(at(12, 1, 0), &[(1, 12)])]);
    run.step(
        Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap(),
        &[day(at(12, 1, 0), &[(1, 12)])],
    );
    assert_eq!(run.counter.unwrap().extra, 5 * GIB);
}

#[test]
fn без_переноса_докупленное_сгорает_с_периодом() {
    let mut run = Run::new(QuotaPeriod::Month);
    run.step(at(11, 10, 10), &[day(at(11, 10, 0), &[])]);
    run.step(at(11, 10, 11), &[day(at(11, 10, 0), &[(1, 4)])]);
    buy(&mut run, at(11, 11, 0), 10);
    run.step(at(12, 1, 0), &[day(at(11, 10, 0), &[(1, 4)])]);
    assert_eq!(run.counter.unwrap().extra, 0);
}

#[test]
fn после_простоя_остаток_считается_по_каждому_периоду() {
    let mut run = carrying(QuotaPeriod::Day);
    run.step(at(11, 2, 10), &[day(at(11, 2, 0), &[])]);
    run.step(at(11, 2, 11), &[day(at(11, 2, 0), &[(1, 1)])]);
    buy(&mut run, at(11, 2, 12), 10);
    buy(&mut run, at(11, 3, 12), 5);
    run.step(
        at(11, 5, 10),
        &[
            day(at(11, 2, 0), &[(1, 8)]),
            day(at(11, 3, 0), &[(1, 9)]),
            day(at(11, 4, 0), &[(1, 13)]),
            day(at(11, 5, 0), &[(1, 1)]),
        ],
    );
    let counter = run.counter.unwrap();
    assert_eq!((counter.used() / GIB, counter.extra / GIB), (1, 12));
}

#[test]
fn покупка_сразу_после_границы_не_считается_дважды() {
    let mut run = carrying(QuotaPeriod::Day);
    run.step(at(11, 2, 10), &[day(at(11, 2, 0), &[])]);
    run.step(at(11, 2, 11), &[day(at(11, 2, 0), &[(1, 1)])]);
    buy(&mut run, minute(11, 2, 23, 59), 3);
    buy(&mut run, minute(11, 3, 0, 1), 5);
    run.step(
        minute(11, 3, 0, 5),
        &[day(at(11, 2, 0), &[(1, 1)]), day(at(11, 3, 0), &[])],
    );
    assert_eq!(run.counter.unwrap().extra, 8 * GIB);
    run.step(minute(11, 3, 0, 15), &[day(at(11, 3, 0), &[])]);
    assert_eq!(run.counter.unwrap().extra, 8 * GIB);
}
