use super::store::canonical;
use super::*;
use chrono::TimeZone;
use serde_json::json;

fn at(day: u32, hour: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, day, hour, 0, 0).unwrap()
}

fn config(value: serde_json::Value) -> ModuleConfig {
    ModuleConfig::from_value(&value)
}

fn input(warn: bool, restrict: bool) -> MeasuresInput {
    MeasuresInput {
        warn: WarnInput {
            on: warn,
            reports: 3,
            days: 7,
        },
        restrict: RestrictInput {
            on: restrict,
            reports: 10,
            days: 7,
            hours: 24,
        },
    }
}

#[test]
fn настройки_по_умолчанию_и_проверка_введённого() {
    let plain = Settings::parse(&ModuleConfig::default()).unwrap();
    assert_eq!(plain.days, 14);
    assert!(plain.skip.is_empty());
    let read = Settings::parse(&config(
        json!({"retention_days": "30", "skip": "12, №7\n#9; 12"}),
    ))
    .unwrap();
    assert_eq!(read.days, 30);
    assert_eq!(read.skip.into_iter().collect::<Vec<_>>(), [7, 9, 12]);
    assert_eq!(
        Settings::parse(&config(json!({"retention_days": ""})))
            .unwrap()
            .days,
        14
    );
    for bad in ["0", "31", "две недели", "-1"] {
        let err = Settings::parse(&config(json!({"retention_days": bad}))).unwrap_err();
        assert!(err.to_string().contains("от 1 до 30"), "{bad}: {err}");
    }
    for bad in ["иванов", "12 -5", "0"] {
        assert!(Settings::parse(&config(json!({"skip": bad}))).is_err());
    }
    let many: Vec<String> = (1..=SKIP_MAX + 1).map(|n| n.to_string()).collect();
    assert!(Settings::parse(&config(json!({"skip": many.join(",")}))).is_err());
    let broken = Settings::lenient(&config(json!({"retention_days": "900", "skip": "5, x, 8"})));
    assert_eq!(broken.days, DAYS_MAX);
    assert_eq!(broken.skip.into_iter().collect::<Vec<_>>(), [5, 8]);
}

#[test]
fn меры_выключены_пока_их_не_включили() {
    let measures = Measures::default();
    assert!(!measures.warn.on);
    assert!(!measures.restrict.on);
    assert_eq!(measures.warn.since, None);
    assert_eq!(measures.restrict.since, None);
    let read: Measures = serde_json::from_value(json!({})).unwrap();
    assert_eq!(read, measures);
    let odd: Measures = serde_json::from_value(json!({"warn": {"reports": 4}})).unwrap();
    assert!(!odd.warn.on);
    assert_eq!(odd.warn.reports, 4);
}

#[test]
fn мера_считает_отчёты_с_момента_включения() {
    let first = Measures::default()
        .changed(&input(true, false), 14, at(1, 12))
        .unwrap();
    assert_eq!(first.warn.since, Some(at(1, 12)));
    assert_eq!(first.restrict.since, None);
    let mut other = input(true, true);
    other.warn.reports = 5;
    let second = first.changed(&other, 14, at(2, 12)).unwrap();
    assert_eq!(second.warn.since, Some(at(1, 12)));
    assert_eq!(second.restrict.since, Some(at(2, 12)));
    let off = second.changed(&input(false, true), 14, at(3, 12)).unwrap();
    assert_eq!(off.warn.since, None);
    let again = off.changed(&input(true, true), 14, at(4, 12)).unwrap();
    assert_eq!(again.warn.since, Some(at(4, 12)));
    assert_eq!(again.restrict.since, Some(at(2, 12)));
}

#[test]
fn пороги_мер_проверяются() {
    let check = |change: fn(&mut MeasuresInput)| {
        let mut asked = input(false, false);
        change(&mut asked);
        Measures::default().changed(&asked, 14, at(1, 0))
    };
    assert!(check(|_| ()).is_ok());
    assert!(check(|i| i.warn.days = 14).is_ok());
    assert!(check(|i| i.restrict.hours = HOURS_MAX).is_ok());
    let wrong: [fn(&mut MeasuresInput); 7] = [
        |i| i.warn.reports = 0,
        |i| i.warn.reports = REPORTS_MAX + 1,
        |i| i.warn.days = 0,
        |i| i.warn.days = 15,
        |i| i.restrict.days = 15,
        |i| i.restrict.hours = 0,
        |i| i.restrict.hours = HOURS_MAX + 1,
    ];
    for (n, change) in wrong.into_iter().enumerate() {
        assert!(check(change).is_err(), "проверка {n}");
    }
}

#[test]
fn журнал_видит_меры_словами() {
    let mut asked = input(true, false);
    asked.warn.reports = 1;
    asked.warn.days = 1;
    let described = Measures::default()
        .changed(&asked, 14, at(1, 0))
        .unwrap()
        .describe();
    assert_eq!(described["warn"], "после 1 отчёта за 1 день");
    assert_eq!(
        described["restrict"],
        "выключено, порог: после 10 отчётов за 7 дней, на 24 ч"
    );
}

#[test]
fn сообщение_клиенту_говорит_срок_по_местному_времени() {
    let offset = offset_of(180);
    let off = notice(
        SubscriptionId(3),
        TEMPLATE_RESTRICTED,
        Some(at(10, 22)),
        offset,
    );
    assert_eq!(off.params["until"], "11.12 в 01:00");
    assert_eq!(off.params["also_mail"], true);
    assert_eq!(off.params["subscription_id"], 3);
    let warned = notice(SubscriptionId(3), TEMPLATE_WARNING, None, offset);
    assert!(warned.params.get("until").is_none());
    assert_eq!(warned.params["also_mail"], true);
    let back = notice(SubscriptionId(3), TEMPLATE_LIFTED, None, offset);
    assert_eq!(back.params["also_mail"], false);
}

#[test]
fn адреса_приводятся_к_одному_виду() {
    assert_eq!(canonical(" 203.0.113.7 ").as_deref(), Some("203.0.113.7"));
    assert_eq!(
        canonical("::ffff:203.0.113.7").as_deref(),
        Some("203.0.113.7")
    );
    assert_eq!(canonical("2001:DB8:0:0::1").as_deref(), Some("2001:db8::1"));
    for odd in ["", "203.0.113.0/24", "пример", "203.0.113.7:443"] {
        assert_eq!(canonical(odd), None, "{odd}");
    }
}

#[test]
fn выключенный_модуль_только_прибирает_за_собой() {
    let names = |tasks: Vec<ScheduledTask>| tasks.iter().map(|t| t.name).collect::<Vec<_>>();
    assert_eq!(names(TorrentsModule.tasks()), [POLL_TASK]);
    assert_eq!(
        names(TorrentsModule.cleanup_tasks()),
        [LIFT_TASK, PRUNE_TASK]
    );
}
