use super::pay_watch::*;
use super::revenue_watch::*;
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, TimeZone, Utc};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use sn_domain::money::Currency;

const NB: char = '\u{a0}';

fn at(hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 10, hour, minute, 0).unwrap()
}

fn msk() -> FixedOffset {
    FixedOffset::east_opt(3 * 3600).unwrap()
}

fn refused(client: i64, when: DateTime<Utc>) -> Try {
    Try {
        client,
        at: when,
        paid_at: None,
        dropped: false,
        outcome: Outcome::Refused("платёжная система ответила ошибкой HTTP 502".into()),
    }
}

fn issued(client: i64, when: DateTime<Utc>, paid: bool) -> Try {
    Try {
        client,
        at: when,
        paid_at: paid.then(|| when + Duration::minutes(3)),
        dropped: false,
        outcome: Outcome::Issued,
    }
}

fn usual(share: f64) -> Usual {
    Usual {
        clients: 1000,
        paid: (1000.0 * share) as i64,
        since: at(0, 0) - Duration::days(27),
        wait_seconds: 300.0,
    }
}

#[test]
fn отказы_подряд_у_разных_клиентов_дают_тревогу() {
    let tries = [
        issued(1, at(8, 0), true),
        refused(2, at(9, 0)),
        refused(3, at(9, 10)),
        refused(3, at(9, 20)),
    ];
    let found = refusals(&tries, at(9, 25)).unwrap();
    assert_eq!((found.count, found.clients, found.since), (3, 2, at(9, 0)));
}

#[test]
fn один_клиент_короткий_сбой_и_удачный_счёт_тревоги_не_дают() {
    let lone: Vec<Try> = (0..9).map(|i| refused(7, at(9, i * 2))).collect();
    assert!(refusals(&lone, at(9, 30)).is_none());
    let burst: Vec<Try> = (0..9).map(|i| refused(i, at(9, 0))).collect();
    assert!(refusals(&burst, at(9, 2)).is_none());
    let mixed = [
        refused(1, at(9, 0)),
        refused(2, at(9, 5)),
        issued(3, at(9, 10), false),
        refused(4, at(9, 15)),
        refused(5, at(9, 20)),
    ];
    assert!(refusals(&mixed, at(9, 40)).is_none());
    let old = [
        refused(1, at(1, 0)),
        refused(2, at(1, 5)),
        refused(3, at(1, 10)),
    ];
    assert!(refusals(&old, at(9, 0)).is_none());
}

#[test]
fn отказ_из_за_данных_клиента_сбоем_не_считается() {
    for text in [
        "Счёт не выставлен: для оплаты этим способом нужна почта покупателя",
        "Счёт не выставлен: минимальная сумма 100 рублей",
        "Счёт не выставлен: amount is too small",
        "expired",
        "счёт отменён клиентом",
        "клиент удалён",
    ] {
        assert_eq!(outcome("failed", false, Some(text)), Outcome::Skipped);
    }
    assert_eq!(
        outcome(
            "failed",
            false,
            Some("Счёт не выставлен: платёжная система ответила ошибкой HTTP 502")
        ),
        Outcome::Refused("платёжная система ответила ошибкой HTTP 502".into())
    );
    assert_eq!(outcome("canceled", true, Some("expired")), Outcome::Issued);
    assert_eq!(outcome("pending", false, None), Outcome::Skipped);
}

#[test]
fn счета_без_единой_оплаты_дают_тревогу() {
    let mut tries: Vec<Try> = (0..20).map(|i| issued(i, at(1, i as u32), true)).collect();
    tries.extend((0..24).map(|i| issued(100 + i, at(9, i as u32), false)));
    let now = at(11, 0);
    assert!(suspicious(&tries, now));
    let found = unpaid(&tries, &usual(0.6), now).unwrap();
    assert_eq!((found.paid, found.clients, found.since), (0, 24, at(9, 0)));
    assert_eq!(found.usual_percent, 60);
}

#[test]
fn мало_счетов_новая_платёжка_и_отменённые_счета_молчат() {
    let now = at(11, 0);
    let few: Vec<Try> = (0..9).map(|i| issued(i, at(8, i as u32), false)).collect();
    assert!(!suspicious(&few, now));
    let many: Vec<Try> = (0..40).map(|i| issued(i, at(8, i as u32), false)).collect();
    let fresh = Usual {
        since: now - Duration::days(2),
        ..usual(0.6)
    };
    assert!(unpaid(&many, &fresh, now).is_none());
    let rare = Usual {
        clients: 25,
        paid: 15,
        ..usual(0.6)
    };
    assert!(unpaid(&many, &rare, now).is_none());
    let dropped: Vec<Try> = many
        .iter()
        .cloned()
        .map(|one| Try {
            dropped: true,
            ..one
        })
        .collect();
    assert!(!suspicious(&dropped, now));
    let same: Vec<Try> = (0..40).map(|i| issued(5, at(8, i), false)).collect();
    assert!(!suspicious(&same, now));
    let ripe: Vec<Try> = (0..40).map(|i| issued(i, at(10, 30), false)).collect();
    assert!(unpaid(&ripe, &usual(0.6), now).is_none());
}

#[test]
fn платёжка_которой_платят_редко_молчит() {
    let many: Vec<Try> = (0..60)
        .map(|i| issued(i, at(8, (i % 60) as u32), false))
        .collect();
    assert!(unpaid(&many, &usual(0.05), at(11, 0)).is_none());
}

#[test]
fn после_рассылки_оплат_меньше_но_они_есть_и_тревоги_нет() {
    let tries: Vec<Try> = (0..400)
        .map(|i| issued(i, at(6, 0) + Duration::seconds(i * 30), i % 8 == 0))
        .collect();
    assert!(unpaid(&tries, &usual(0.5), at(11, 0)).is_none());
}

#[test]
fn восстановление_ждёт_второго_удачного_счёта() {
    let mut tries = vec![
        refused(1, at(9, 0)),
        refused(2, at(9, 5)),
        refused(3, at(9, 10)),
    ];
    let (from, told) = (at(9, 0), at(9, 12));
    assert_eq!(back(Sign::Invoice, &tries, from, told), None);
    tries.push(issued(4, at(10, 0), false));
    assert_eq!(back(Sign::Invoice, &tries, from, told), None);
    tries.push(issued(5, at(10, 5), false));
    let found = back(Sign::Invoice, &tries, from, told).unwrap();
    assert_eq!((found.at, found.lost), (at(10, 0), 3));

    let mut silent: Vec<Try> = (0..5).map(|i| issued(i, at(9, i as u32), false)).collect();
    silent.push(issued(8, at(12, 0), true));
    assert_eq!(back(Sign::Unpaid, &silent, at(9, 0), at(11, 0)), None);
    silent.push(issued(9, at(12, 10), true));
    let found = back(Sign::Unpaid, &silent, at(9, 0), at(11, 0)).unwrap();
    assert_eq!((found.at, found.lost), (at(12, 3), 5));
}

#[test]
fn год_обычных_продаж_не_даёт_ни_одной_тревоги_о_платёжке() {
    for (seed, per_day, share) in [
        (1u64, 5.0, 0.6),
        (2, 12.0, 0.5),
        (3, 60.0, 0.45),
        (4, 400.0, 0.35),
        (5, 40.0, 0.8),
    ] {
        let mut rng = StdRng::seed_from_u64(seed);
        let start = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        let mut tries = Vec::new();
        let mut client = 0;
        for step in 0..(365 * 48) {
            let when = start + Duration::minutes(30 * step);
            let night = (step % 48) < 14;
            let rate = per_day / 48.0 * if night { 0.25 } else { 1.3 };
            let mut left: f64 = rate;
            while left > 0.0 {
                if rng.r#gen::<f64>() < left.min(1.0) {
                    client += 1;
                    let paid = rng.r#gen::<f64>() < share;
                    let wait = Duration::seconds((rng.r#gen::<f64>().powi(3) * 5400.0) as i64);
                    tries.push(Try {
                        client,
                        at: when,
                        paid_at: paid.then(|| when + wait),
                        dropped: false,
                        outcome: Outcome::Issued,
                    });
                }
                left -= 1.0;
            }
        }
        let usual = Usual {
            clients: (per_day * 28.0) as i64,
            paid: (per_day * 28.0 * share) as i64,
            since: start - Duration::days(60),
            wait_seconds: 4000.0,
        };
        let (mut head, mut tail) = (0, 0);
        for step in 48..(365 * 48) {
            let now = start + Duration::minutes(30 * step);
            while tail < tries.len() && tries[tail].at <= now {
                tail += 1;
            }
            while tries[head].at < now - Duration::hours(24) {
                head += 1;
            }
            let seen: Vec<Try> = tries[head..tail]
                .iter()
                .cloned()
                .map(|one| Try {
                    paid_at: one.paid_at.filter(|p| *p <= now),
                    ..one
                })
                .collect();
            assert!(unpaid(&seen, &usual, now).is_none(), "{seed}: {now}");
        }
    }
}

#[test]
fn вероятность_считается_верно() {
    assert!((chance(10, 0, 0.5) - 0.5f64.powi(10)).abs() < 1e-12);
    assert!((chance(4, 1, 0.5) - 5.0 / 16.0).abs() < 1e-12);
    assert!((chance(4, 4, 0.3) - 1.0).abs() < 1e-9);
    assert_eq!(chance(4, 0, 0.0), 1.0);
}

#[test]
fn в_последней_ошибке_нет_ключей_и_личных_данных() {
    let raw = "shop=4821 token=\"live_9fK2mQpX77aaB31cD\" mail ivan@example.com https://pay.example.com/x?key=1 79161234567 10.20.30.40: доступ запрещён";
    let text = clean_reason(raw);
    for secret in [
        "live_9f", "ivan@", "https", "key=1", "7916", "10.20", "example",
    ] {
        assert!(!text.contains(secret), "{secret}: {text}");
    }
    assert!(text.contains("доступ запрещён"));
    assert_eq!(
        clean_reason("платёжная система ответила ошибкой HTTP 502"),
        "платёжная система ответила ошибкой HTTP 502"
    );
}

#[test]
fn сообщения_о_платёжке_читаются_по_русски() {
    let found = Refusals {
        since: at(11, 20),
        count: 5,
        clients: 4,
        reason: "платёжная система ответила ошибкой HTTP 502".into(),
    };
    assert_eq!(
        refused_text("ЮKassa", &found, msk(), at(11, 40)),
        format!(
            "<b>ЮKassa: счёт не выставляется</b>\nС 14:20 — 5{NB}ошибок подряд без единого удачного счёта, 4{NB}клиента\nПоследняя ошибка: платёжная система ответила ошибкой HTTP 502"
        )
    );
    let found = Unpaid {
        since: at(9, 5),
        invoices: 27,
        clients: 21,
        paid: 0,
        usual_percent: 62,
    };
    assert_eq!(
        unpaid_text("Platega", &found, msk(), at(12, 0)),
        format!(
            "<b>Platega: счета создаются, оплат нет</b>\nС 12:05 — 27{NB}счетов на 21{NB}клиента, ни одной оплаты\nОбычно через неё платят 62{NB}из{NB}100 клиентов"
        )
    );
    assert_eq!(
        back_text(
            "ЮKassa",
            Sign::Invoice,
            at(11, 20),
            &Back {
                at: at(12, 40),
                lost: 14
            }
        ),
        format!(
            "<b>ЮKassa снова принимает оплаты</b>\nСбой длился 1 ч 20 мин, не выставлено: 14{NB}счетов"
        )
    );
}

fn day(n: i64) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 10).unwrap() + Duration::days(n)
}

fn sold(n: i64, minor: i64, pays: i64) -> Sold {
    Sold {
        day: day(n),
        provider: "yookassa".into(),
        kind: "Продления".into(),
        minor,
        pays,
    }
}

fn steady() -> Vec<Sold> {
    (1..=42).map(|n| sold(-n, 900_000, 30)).collect()
}

fn long_ago() -> NaiveDate {
    day(-200)
}

fn check(rows: &[Sold]) -> Option<Low> {
    low(rows, day(0), long_ago(), RevenueBelow::Half, &[])
}

fn with(rows: Vec<Sold>, n: i64, minor: i64, pays: i64) -> Vec<Sold> {
    let mut rows: Vec<Sold> = rows.into_iter().filter(|r| r.day != day(n)).collect();
    rows.push(sold(n, minor, pays));
    rows
}

#[test]
fn выручка_вдвое_ниже_обычной_даёт_тревогу() {
    let found = check(&with(steady(), 0, 320_000, 9)).unwrap();
    assert_eq!((found.minor, found.usual_minor), (320_000, 900_000));
    assert!(check(&steady()).is_some());
    assert!(check(&with(steady(), 0, 500_000, 9)).is_none());
}

#[test]
fn порог_выбирает_оператор() {
    let rows = with(steady(), 0, 400_000, 9);
    let at = |below| low(&rows, day(0), long_ago(), below, &[]);
    assert!(at(RevenueBelow::Third).is_none());
    assert!(at(RevenueBelow::Half).is_some());
    let rows = with(steady(), 0, 550_000, 9);
    assert!(low(&rows, day(0), long_ago(), RevenueBelow::TwoThirds, &[]).is_some());
}

#[test]
fn мало_истории_или_оплат_молчит() {
    let rows = with(steady(), 0, 0, 0);
    assert!(low(&rows, day(0), day(-20), RevenueBelow::Half, &[]).is_none());
    assert!(low(&rows, day(0), day(-21), RevenueBelow::Half, &[]).is_some());
    let few: Vec<Sold> = (1..=42).map(|n| sold(-n, 90_000, 3)).collect();
    assert!(check(&few).is_none());
}

#[test]
fn выходной_сравнивается_с_такими_же_выходными() {
    let mut rows: Vec<Sold> = (1..=42)
        .map(|n| {
            let quiet = n % 7 == 0 || n % 7 == 1;
            sold(
                -n,
                if quiet { 380_000 } else { 900_000 },
                if quiet { 13 } else { 30 },
            )
        })
        .collect();
    rows.push(sold(0, 370_000, 12));
    assert!(check(&rows).is_none());
}

#[test]
fn праздник_неделю_назад_и_вчера_тревоги_не_дают() {
    let rows = with(with(steady(), -7, 100_000, 3), 0, 420_000, 14);
    assert!(check(&rows).is_none());
    let rows = with(with(steady(), -1, 250_000, 8), 0, 470_000, 16);
    assert!(check(&rows).is_none());
}

#[test]
fn день_после_большой_рассылки_тревоги_не_даёт() {
    let rows = with(with(steady(), -7, 4_000_000, 130), 0, 850_000, 28);
    assert!(check(&rows).is_none());
    let rows = with(with(steady(), -1, 3_500_000, 120), 0, 520_000, 17);
    assert!(check(&rows).is_none());
}

#[test]
fn дорогая_покупка_в_маленькой_установке_не_создаёт_тревогу() {
    let rows: Vec<Sold> = (1..=42).map(|n| sold(-n, 600_000, 12)).collect();
    let rows = with(rows, 0, 280_000, 11);
    assert!(check(&rows).is_none());
}

#[test]
fn затяжной_спад_не_повторяется_каждый_день() {
    let rows = with(with(steady(), -1, 200_000, 6), 0, 190_000, 6);
    let sent = [Sent {
        day: day(-1),
        at: at(12, 0) - Duration::days(1),
    }];
    let again = |rows: &[Sold]| low(rows, day(0), long_ago(), RevenueBelow::Half, &sent);
    assert!(again(&rows).is_none());
    assert!(again(&with(rows, 0, 40_000, 1)).is_some());
}

#[test]
fn видно_какая_платёжка_просела() {
    let mut rows = steady();
    rows.extend((1..=42).map(|n| Sold {
        provider: "stars_card".into(),
        kind: "Новые продажи".into(),
        ..sold(-n, 300_000, 10)
    }));
    rows.push(Sold {
        provider: "stars_card".into(),
        kind: "Новые продажи".into(),
        ..sold(0, 290_000, 9)
    });
    rows.push(sold(0, 40_000, 2));
    let found = check(&rows).unwrap();
    let cause = found.cause.clone().unwrap();
    assert_eq!((cause.cut, cause.key.as_str()), (Cut::Provider, "yookassa"));
    let local = msk().with_ymd_and_hms(2026, 12, 10, 18, 0, 0).unwrap();
    assert_eq!(
        low_text(&found, Currency::Rub, local, |_| "оплаты через ЮKassa"
            .into()),
        format!(
            "<b>Выручка ниже обычной</b>\nК 18:00 пришло 3{NB}300{NB}₽, обычно к этому часу — около 12{NB}000{NB}₽\nСильнее всего просело: оплаты через ЮKassa — 400{NB}₽ вместо 9{NB}000{NB}₽"
        )
    );
}

#[test]
fn два_года_обычных_продаж_почти_не_дают_тревог_о_выручке() {
    let mut alarms = 0;
    for (seed, pays) in [(1u64, 4.0), (2, 14.0), (3, 40.0), (4, 150.0)] {
        let mut rng = StdRng::seed_from_u64(seed);
        let rows: Vec<Sold> = (-730..=0)
            .map(|n: i64| {
                let week = if n.rem_euclid(7) < 2 { 0.7 } else { 1.1 };
                let mood = 0.75 + rng.r#gen::<f64>() * 0.5;
                let mut left: f64 = 3.0 * pays * week * mood;
                let (mut count, mut minor) = (0, 0);
                while left > 0.0 {
                    if rng.r#gen::<f64>() < left.min(1.0) / 3.0 {
                        count += 1;
                        minor +=
                            [14_900, 29_900, 29_900, 79_900, 249_900][rng.gen_range(0..5usize)];
                    }
                    left -= 1.0;
                }
                sold(n, minor, count)
            })
            .collect();
        for n in -600..=0 {
            let near: Vec<Sold> = rows
                .iter()
                .filter(|r| r.day <= day(n) && r.day >= day(n - 42))
                .cloned()
                .collect();
            alarms += i32::from(low(&near, day(n), long_ago(), RevenueBelow::Half, &[]).is_some());
        }
    }
    assert!(alarms <= 2, "{alarms}");
}
