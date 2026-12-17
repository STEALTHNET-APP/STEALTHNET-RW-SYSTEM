use super::carry_tests::{
    CLIENT, Old, forget, gb, held, issues, new_id, ready, rows, tariff_of, told,
};
use super::runs::IssueRow;
use super::tests::{Env, S1, import, scalar, user};
use sn_domain::ids::{RemnaUserId, SubscriptionId, TariffId};
use sn_store::Db;

pub(super) const END: &str = "2026-12-10 00:00:00";

pub(super) fn at(day: u32) -> String {
    format!("2026-10-{day:02} 10:00:00|2026-10-{day:02} 10:00:00")
}

pub(super) fn client(n: usize) -> String {
    format!("k{n}|CLIENT|0|{}|f|-|f|-|-", 1000 + n)
}

pub(super) fn sub(n: usize, tariff: &str, renew: &str) -> String {
    format!("u{n}|k{n}|{}|0|{tariff}|-|0|0|{renew}|-|-|-|{END}", 500 + n)
}

pub(super) fn line(report: &[IssueRow], code: &str, old: &str) -> Option<String> {
    report
        .iter()
        .find(|i| i.code == code && i.old_id.as_deref() == Some(old))
        .map(|i| i.details.clone())
}

pub(super) async fn run(env: &Env, sql: &str) {
    let mut conn = env.services.store().conn().await.unwrap();
    sqlx::query(sql).execute(conn.conn()).await.unwrap();
}

#[derive(Debug, PartialEq, sqlx::FromRow)]
pub(super) struct Seen {
    pub tariff: String,
    pub kind: String,
    pub renews: bool,
    pub days: Option<i32>,
    pub extra: i32,
    pub device_limit: Option<i32>,
    pub price: Option<i64>,
}

pub(super) async fn seen(env: &Env, sub: &str) -> Seen {
    let id = new_id(env, "subscription", sub).await;
    let mut conn = env.services.store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT t.name AS tariff, s.kind, s.autorenew_enabled AS renews, p.days, s.extra_devices AS extra, \
         s.device_limit, s.device_price_minor AS price FROM subscriptions s \
         JOIN tariffs t ON t.id = s.tariff_id LEFT JOIN tariff_periods p ON p.id = s.autorenew_period_id \
         AND p.tariff_id = s.tariff_id WHERE s.id = $1",
    )
    .bind(id)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

pub(super) fn place(env: &Env, n: usize, size: u64) {
    let id = n as i64;
    if env.remna.user(RemnaUserId(500 + id)).is_none() {
        env.remna.insert_user(user(
            500 + id,
            &format!("short{id}"),
            &format!("user_{id}"),
            Some(1000 + id),
            None,
        ));
    }
    held(env, id, size);
}

fn mode_tariff(id: &str, mode: &str) -> String {
    format!(
        "{id}|cat1|Тариф {id}|150|30|rub|{{{S1}}}|{}|{mode}|3|5|50|f|-|-|-",
        gb(50)
    )
}

pub(super) fn mode_options(id: &str) -> Vec<String> {
    [(50, 0), (100, 70), (200, 150)]
        .map(|(size, more)| format!("{id}o{size}|{id}|{size} ГБ|{}|{more}", gb(size)))
        .to_vec()
}

#[tokio::test]
async fn объём_и_оплата_сверяются_по_режиму_сброса() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let modes = [
        "no_reset",
        "monthly_rolling",
        "carry_over",
        "on_purchase",
        "monthly",
    ];
    let mut old = Old {
        tariffs: Vec::new(),
        prices: Vec::new(),
        options: Vec::new(),
        clients: Vec::new(),
        ..Old::default()
    };
    let mut cases = Vec::new();
    let mut n = 0;
    for (index, mode) in modes.iter().enumerate() {
        let id = format!("m{index}");
        old.tariffs.push(mode_tariff(&id, mode));
        old.prices.push(format!("{id}p|{id}|30|150|0"));
        old.options.extend(mode_options(&id));
        let adds = index < 2;
        for times in [1, 2] {
            for size in [50, 100, 200] {
                for visible in [true, false] {
                    n += 1;
                    place(&env, n, size);
                    old.clients.push(client(n));
                    old.subs.push(sub(n, &id, "-|f"));
                    let (last, first) = if visible { (220, 150) } else { (999, 998) };
                    old.payments.push(format!(
                        "a{n}|k{n}|{last}|rub|PAID|yookassa|{id}|{id}p|-|u{n}|-|{}",
                        at(9)
                    ));
                    if times == 2 {
                        old.payments.push(format!(
                            "b{n}|k{n}|{first}|rub|PAID|yookassa|{id}|{id}p|-|u{n}|-|{}",
                            at(2)
                        ));
                    }
                    let (taken, marked) = match (visible, size) {
                        (true, 200) if adds => (100, true),
                        (true, 200) => (200, true),
                        (true, _) => (size, false),
                        (false, _) => (size, adds && times == 2),
                    };
                    let case = format!("{mode}, оплат {times}, лимит {size}, видно {visible}");
                    cases.push((n, format!("Тариф {id} · {taken} ГБ"), marked, case));
                }
            }
        }
    }
    import(&env, &old.bytes(), Some(admin)).await;
    let report = issues(&env).await;
    for (n, tariff, marked, case) in cases {
        let sub = format!("u{n}");
        assert_eq!(tariff_of(&env, &sub).await, tariff, "{case}");
        assert_eq!(
            line(&report, "variant_unclear", &sub).is_some(),
            marked,
            "{case}"
        );
    }
}

#[tokio::test]
async fn докупка_безлимит_и_чужая_оплата_не_подменяют_вариант() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = Old {
        tariffs: vec![
            mode_tariff("m1", "on_purchase"),
            mode_tariff("m2", "carry_over"),
        ],
        prices: rows(["p1|m1|30|150|0", "p2|m2|30|150|0"]),
        options: mode_options("m1"),
        clients: (1..=8).map(client).collect(),
        ..Old::default()
    };
    old.options.extend(mode_options("m2"));
    old.options.push("m2free|m2|Безлимит|-|500".into());
    let top = |id: &str, n: usize, day: u32| {
        format!(
            "{id}|k{n}|90|rub|PAID|balance|-|-|-|-|{{\"extraOption\":{{\"kind\":\"traffic\",\"trafficBytes\":{}}},\"targetSubscriptionId\":\"u{n}\"}}|{}",
            gb(50),
            at(day)
        )
    };
    let paid = |id: &str, n: usize, amount: u32, tariff: &str, rest: &str, day: u32| {
        format!(
            "{id}|k{n}|{amount}|rub|PAID|yookassa|{tariff}|p{}|{rest}|{}",
            &tariff[1..],
            at(day)
        )
    };
    old.subs = (1..=8)
        .map(|n| sub(n, if n == 4 { "m2" } else { "m1" }, "-|f"))
        .collect();
    old.payments = vec![
        paid("a1", 1, 150, "m1", "-|u1|-", 5),
        top("t1", 1, 8),
        paid("a2", 2, 999, "m1", "-|u2|-", 5),
        top("t2", 2, 8),
        top("t3", 3, 2),
        paid("a3", 3, 999, "m1", "-|u3|-", 5),
        paid("a4", 4, 150, "m2", "-|u4|-", 5),
        paid("a5", 5, 220, "m1", "-|u5|-", 2),
        paid(
            "b5",
            5,
            150,
            "m1",
            "-|-|{\"autoRenew\":true,\"extendsSecondarySubId\":\"u5\"}",
            8,
        ),
        paid("a6", 6, 300, "m1", "m1o200|-|-", 5),
        paid("a7", 7, 150, "m1", "m1o200|u7|-", 5),
        paid("a8", 8, 220, "m1", "-|u8|-", 2),
        paid("b8", 8, 999, "m1", "-|u8|-", 5),
    ];
    for (n, size) in [
        (1, 100),
        (2, 100),
        (3, 100),
        (5, 100),
        (6, 100),
        (7, 50),
        (8, 130),
    ] {
        place(&env, n, size);
    }
    let mut endless = env.remna.user(RemnaUserId(504)).unwrap();
    endless.traffic_limit_bytes = 0;
    env.remna.insert_user(endless);
    import(&env, &old.bytes(), Some(admin)).await;
    let report = issues(&env).await;
    for (sub, tariff, marked) in [
        ("u1", "Тариф m1 · 50 ГБ", true),
        ("u2", "Тариф m1 · 100 ГБ", true),
        ("u3", "Тариф m1 · 100 ГБ", false),
        ("u4", "Тариф m2 · 50 ГБ", true),
        ("u5", "Тариф m1 · 100 ГБ", false),
        ("u6", "Тариф m1 · 100 ГБ", false),
        ("u7", "Тариф m1 · 200 ГБ", false),
        ("u8", "Тариф m1 · 100 ГБ", true),
    ] {
        assert_eq!(tariff_of(&env, sub).await, tariff, "{sub}");
        assert_eq!(
            line(&report, "variant_unclear", sub).is_some(),
            marked,
            "{sub}: {report:?}"
        );
    }
}

pub(super) fn plain() -> Old {
    Old {
        options: Vec::new(),
        clients: (1..=6).map(client).collect(),
        ..Old::default()
    }
}

pub(super) fn state(tariff: &str, renews: bool, days: i32, extra: i32) -> Seen {
    Seen {
        tariff: tariff.into(),
        kind: "paid".into(),
        renews,
        days: Some(days),
        extra,
        device_limit: None,
        price: None,
    }
}

#[tokio::test]
async fn вторая_копия_догоняет_то_что_изменили_в_старой_панели() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.subs = vec![
        sub(1, "t1", "-|t"),
        sub(2, "t1", "-|f"),
        format!("u3|k3|503|0|t1|tr1|0|0|-|f|-|-|-|{END}"),
        format!("u4|k4|504|0|t1|-|1|50|-|t|p90|-|-|{END}"),
        sub(5, "t1", "-|t"),
        sub(6, "t1", "-|t"),
    ];
    import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(seen(&env, "u1").await, state("Стандарт", true, 30, 0));
    assert_eq!(seen(&env, "u3").await.kind, "trial");
    let admin_moved = new_id(&env, "subscription", "u5").await;
    let premium = new_id(&env, "tariff", "t2").await;
    run(
        &env,
        &format!("UPDATE subscriptions SET tariff_id = {premium} WHERE id = {admin_moved}"),
    )
    .await;
    let admin_devices = new_id(&env, "subscription", "u6").await;
    run(
        &env,
        &format!("UPDATE subscriptions SET device_limit = 9 WHERE id = {admin_devices}"),
    )
    .await;

    old.subs = vec![
        format!("u1|k1|501|0|t2|-|1|0|-|f|-|-|-|{END}"),
        format!("u2|k2|502|0|t1|-|2|100|-|t|p90|-|-|{END}"),
        sub(3, "t2", "-|t"),
        format!("u4|k4|504|0|t1|-|2|60|-|t|p30|-|-|{END}"),
        format!("u5|k5|505|0|t1|-|2|100|-|f|-|-|-|{END}"),
        format!("u6|k6|506|0|t1|-|1|50|-|f|-|-|-|{END}"),
    ];
    import(&env, &old.bytes(), Some(admin)).await;
    let changed = seen(&env, "u1").await;
    assert_eq!(
        (changed.tariff.as_str(), changed.renews),
        ("Премиум", false)
    );
    assert_eq!((changed.device_limit, changed.extra), (None, 1));
    assert_eq!(seen(&env, "u2").await, state("Стандарт", true, 90, 2));
    let bought = seen(&env, "u3").await;
    assert_eq!((bought.kind.as_str(), bought.renews), ("paid", true));
    assert_eq!(bought.tariff, "Премиум");
    let priced = seen(&env, "u4").await;
    assert_eq!((priced.days, priced.extra), (Some(30), 2));
    assert_eq!(priced.price, Some(3_000));
    let kept = seen(&env, "u5").await;
    assert_eq!(
        (kept.tariff.as_str(), kept.renews, kept.extra),
        ("Премиум", false, 0)
    );
    let limited = seen(&env, "u6").await;
    assert_eq!(
        (limited.renews, limited.device_limit, limited.extra),
        (false, Some(9), 0)
    );
    let report = issues(&env).await;
    let changed = told(&report, "subscription_changed");
    assert_eq!(changed.len(), 2, "{report:?}");
    for sub in ["u5", "u6"] {
        let text = line(&report, "subscription_changed", sub).unwrap();
        assert!(text.contains("доп. устройства"), "{text}");
    }

    let before: Vec<Seen> = {
        let mut all = Vec::new();
        for n in 1..=6 {
            all.push(seen(&env, &format!("u{n}")).await);
        }
        all
    };
    import(&env, &old.bytes(), Some(admin)).await;
    for (n, was) in (1..=6).zip(&before) {
        assert_eq!(seen(&env, &format!("u{n}")).await, *was);
    }
}

#[tokio::test]
async fn вернули_автопродление_в_старой_панели_и_здесь_поменяли_тариф() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.subs = vec![
        sub(1, "t1", "-|f"),
        sub(2, "t1", "-|t"),
        sub(3, "t1", "-|f"),
    ];
    import(&env, &old.bytes(), Some(admin)).await;
    let premium = new_id(&env, "tariff", "t2").await;
    let first = new_id(&env, "subscription", "u1").await;
    run(
        &env,
        &format!("UPDATE subscriptions SET tariff_id = {premium} WHERE id = {first}"),
    )
    .await;
    let second = new_id(&env, "subscription", "u2").await;
    run(
        &env,
        &format!("UPDATE subscriptions SET autorenew_enabled = false WHERE id = {second}"),
    )
    .await;
    let third = new_id(&env, "subscription", "u3").await;
    run(
        &env,
        &format!(
            "INSERT INTO orders (client_id, subscription_id, kind, status, intent, quote, currency, total_minor, paid_at) \
             SELECT client_id, id, 'renewal', 'fulfilled', '{{\"type\":\"renewal\"}}', '{{}}', 'RUB', 15000, now() \
             FROM subscriptions WHERE id = {third}"
        ),
    )
    .await;
    old.subs = vec![
        sub(1, "t1", "-|t"),
        sub(2, "t1", "-|t"),
        sub(3, "t2", "-|t"),
    ];
    import(&env, &old.bytes(), Some(admin)).await;
    let report = issues(&env).await;
    assert!(!seen(&env, "u1").await.renews);
    assert!(
        line(&report, "subscription_changed", "u1")
            .unwrap()
            .contains("автопродление на 30")
    );
    assert!(!seen(&env, "u2").await.renews);
    assert_eq!(line(&report, "subscription_changed", "u2"), None);
    let paid = seen(&env, "u3").await;
    assert_eq!((paid.tariff.as_str(), paid.renews), ("Стандарт", false));
    assert_eq!(told(&report, "subscription_changed").len(), 1, "{report:?}");
}

#[tokio::test]
async fn вариант_под_вопросом_меняется_только_вместе_с_тарифом() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let pay = |n: usize, option: &str, sub: &str| {
        format!(
            "a{n}{option}|k{n}|999|rub|PAID|yookassa|t1|p30|{option}|{sub}|-|{}",
            at(4)
        )
    };
    let mut old = Old {
        clients: (1..=2).map(client).collect(),
        subs: vec![sub(1, "t1", "-|f"), sub(2, "t2", "-|f")],
        payments: vec![pay(1, "o100", "u1")],
        ..Old::default()
    };
    import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(tariff_of(&env, "u1").await, "Стандарт · 100 ГБ");
    old.payments = vec![
        format!("b1|k1|400|rub|PAID|yookassa|t1|p30|-|u1|-|{}", at(9)),
        format!("b2|k2|400|rub|PAID|yookassa|t1|p30|-|u2|-|{}", at(9)),
    ];
    old.subs[1] = sub(2, "t1", "-|f");
    place(&env, 1, 130);
    place(&env, 2, 130);
    import(&env, &old.bytes(), Some(admin)).await;
    let report = issues(&env).await;
    assert_eq!(tariff_of(&env, "u1").await, "Стандарт · 100 ГБ");
    assert_eq!(tariff_of(&env, "u2").await, "Стандарт · 300 ГБ");
    let kept = line(&report, "variant_unclear", "u1").unwrap();
    assert!(kept.contains("Здесь тариф не меняли"), "{kept}");
    assert!(line(&report, "variant_unclear", "u2").is_some());
}

#[tokio::test]
async fn исчезнувшая_подписка_не_списывает_деньги() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.subs = (1..=3).map(|n| sub(n, "t1", "-|t")).collect();
    import(&env, &old.bytes(), Some(admin)).await;
    old.subs.truncate(1);
    old.clients = vec![client(1), client(2)];
    let (preview, _) = import(&env, &old.bytes(), Some(admin)).await;
    assert!(seen(&env, "u1").await.renews);
    assert!(!seen(&env, "u2").await.renews);
    assert!(seen(&env, "u3").await.renews);
    let report = issues(&env).await;
    let gone = told(&report, "subscription_gone");
    assert_eq!(gone.len(), 1, "{report:?}");
    assert!(gone[0].contains("user_2"), "{gone:?}");
    assert!(
        preview
            .skipped
            .iter()
            .any(|s| s.code == "subscription_gone" && s.count == 1)
    );
    import(&env, &old.bytes(), Some(admin)).await;
    assert!(told(&issues(&env).await, "subscription_gone").is_empty());
}

#[tokio::test]
async fn карточка_клиента_ставшая_подпиской_не_считается_исчезнувшей() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.client_columns = format!(
        "{CLIENT}|remnawave_uuid|current_tariff_id|auto_renew_enabled|auto_renew_tariff_id"
    );
    old.clients = vec![format!("{}|501|t1|t|t1", client(1))];
    import(&env, &old.bytes(), Some(admin)).await;
    assert!(seen(&env, "client:k1").await.renews);
    old.subs = vec![sub(1, "t1", "-|t")];
    import(&env, &old.bytes(), Some(admin)).await;
    let report = issues(&env).await;
    assert!(told(&report, "subscription_gone").is_empty(), "{report:?}");
    assert!(seen(&env, "u1").await.renews);
    old.subs = vec![sub(1, "t1", "-|f")];
    import(&env, &old.bytes(), Some(admin)).await;
    assert!(!seen(&env, "u1").await.renews);
    old.subs = vec![sub(1, "t2", "-|t")];
    import(&env, &old.bytes(), Some(admin)).await;
    let back = seen(&env, "u1").await;
    assert_eq!((back.tariff.as_str(), back.renews), ("Премиум", true));
    old.subs.clear();
    old.clients = vec![format!("{}|-|-|f|-", client(1))];
    import(&env, &old.bytes(), Some(admin)).await;
    assert!(!seen(&env, "u1").await.renews);
    assert_eq!(told(&issues(&env).await, "subscription_gone").len(), 1);
    run(&env, "UPDATE subscriptions SET autorenew_enabled = true").await;
    import(&env, &old.bytes(), Some(admin)).await;
    assert!(seen(&env, "u1").await.renews);
}

#[tokio::test]
async fn старая_копия_не_откатывает_подписки() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut fresh = plain();
    fresh.subs = vec![sub(1, "t2", "-|f"), sub(2, "t1", "-|t")];
    fresh.payments = vec![format!(
        "a1|k1|300|rub|PAID|yookassa|t2|q30|-|u1|-|{}",
        at(20)
    )];
    import(&env, &fresh.bytes(), Some(admin)).await;
    let mut stale = plain();
    stale.subs = vec![sub(1, "t1", "-|t")];
    stale.payments = vec![format!(
        "a0|k1|150|rub|PAID|yookassa|t1|p30|-|u1|-|{}",
        at(2)
    )];
    let (preview, _) = import(&env, &stale.bytes(), Some(admin)).await;
    let was = seen(&env, "u1").await;
    assert_eq!((was.tariff.as_str(), was.renews), ("Премиум", false));
    assert!(seen(&env, "u2").await.renews);
    let older: Vec<_> = preview
        .skipped
        .iter()
        .filter(|s| s.code == "copy_older")
        .collect();
    assert_eq!(older.len(), 1);
    assert_eq!(older[0].count, 1);
    fresh.subs[0] = sub(1, "t2", "-|t");
    let (preview, _) = import(&env, &fresh.bytes(), Some(admin)).await;
    assert!(preview.skipped.iter().all(|s| s.code != "copy_older"));
    assert!(seen(&env, "u1").await.renews);
}

#[tokio::test]
async fn подписки_без_отметки_не_меняются_но_отличия_названы() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.subs = (1..=4).map(|n| sub(n, "t1", "-|t")).collect();
    import(&env, &old.bytes(), Some(admin)).await;
    forget(&env).await;
    run(
        &env,
        "DELETE FROM legacy_ids WHERE entity = 'stealthnet:subscription' AND old_id = 'u4'",
    )
    .await;
    let fourth = "UPDATE subscriptions SET autorenew_enabled = false WHERE remna_user_id = 504";
    run(&env, fourth).await;
    old.subs[0] = sub(1, "t2", "-|t");
    old.subs[1] = sub(2, "t1", "-|f");
    let (preview, _) = import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(seen(&env, "u1").await, state("Стандарт", true, 30, 0));
    assert!(seen(&env, "u2").await.renews);
    let report = issues(&env).await;
    let text = |sub| line(&report, "subscription_differs", sub);
    let first = text("u1").unwrap();
    assert!(first.contains("«Премиум», здесь «Стандарт»"), "{first}");
    assert!(text("u2").unwrap().contains("автопродление выключено"));
    assert_eq!(text("u3"), None);
    assert!(
        text("u4")
            .unwrap()
            .contains("здесь автопродление выключено")
    );
    assert!(
        preview
            .skipped
            .iter()
            .any(|s| s.code == "subscription_differs" && s.count == 3)
    );
    old.subs[2] = sub(3, "t1", "-|f");
    import(&env, &old.bytes(), Some(admin)).await;
    assert!(!seen(&env, "u3").await.renews);
}

#[tokio::test]
async fn автопродление_с_нулевой_ценой_не_включается() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.prices.push("p0|t1|7|0|2".into());
    old.clients[1] = "k2|CLIENT|0|1002|f|100|f|-|-".into();
    old.clients[2] = "k3|CLIENT|0|1003|f|50|f|-|-".into();
    old.subs = vec![
        sub(1, "t1", "-|t").replace("|t|-|", "|t|p0|"),
        sub(2, "t1", "-|t"),
        sub(3, "t1", "-|t"),
        format!("u4|k4|504|0|t1|-|1|4|-|t|p0|-|-|{END}"),
        format!("u5|k5|505|0|t1|-|1|50|-|t|p0|-|-|{END}"),
    ];
    let (preview, _) = import(&env, &old.bytes(), Some(admin)).await;
    for (sub, on) in [
        ("u1", false),
        ("u2", false),
        ("u3", true),
        ("u4", false),
        ("u5", true),
    ] {
        assert_eq!(seen(&env, sub).await.renews, on, "{sub}");
    }
    let told = preview
        .skipped
        .iter()
        .find(|s| s.code == "autorenew_free")
        .unwrap();
    assert_eq!(told.count, 3);
}

#[tokio::test]
async fn изменившийся_вариант_назван_со_старым_и_новым_значением() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = Old::default();
    import(&env, &old.bytes(), Some(admin)).await;
    old.options = vec![
        format!("m50|t1|50 ГБ|{}|0", gb(50)),
        format!("m100|t1|100 ГБ|{}|90", gb(120)),
        format!("m300|t1|300 ГБ|{}|250", gb(300)),
    ];
    import(&env, &old.bytes(), Some(admin)).await;
    let report = issues(&env).await;
    let changed = told(&report, "variant_changed");
    assert_eq!(changed.len(), 1, "{report:?}");
    for part in ["100 ГБ, стал 120 ГБ", "220", "240"] {
        assert!(
            changed[0].replace('\u{a0}', " ").contains(part),
            "{changed:?}"
        );
    }
    import(&env, &old.bytes(), Some(admin)).await;
    assert!(told(&issues(&env).await, "variant_changed").is_empty());
}

#[tokio::test]
async fn возвращённая_администратором_цена_устройств_не_отменяется() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.subs = vec![format!("u1|k1|501|0|t1|-|2|0|-|f|-|-|-|{END}")];
    import(&env, &old.bytes(), Some(admin)).await;
    forget(&env).await;
    run(
        &env,
        "UPDATE subscriptions SET device_limit = NULL, extra_devices = 2, device_price_minor = NULL, \
         device_price_currency = NULL",
    )
    .await;
    run(
        &env,
        "UPDATE legacy_ids SET data = data - 'device_limit' || '{\"device_price\": true}' \
         WHERE entity = 'stealthnet:subscription'",
    )
    .await;
    import(&env, &old.bytes(), Some(admin)).await;
    let kept = seen(&env, "u1").await;
    assert_eq!((kept.device_limit, kept.extra), (None, 2));
}

#[tokio::test]
async fn новый_вариант_удалённого_тарифа_не_создаётся() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = Old {
        clients: vec![client(1)],
        ..Old::default()
    };
    import(&env, &old.bytes(), Some(admin)).await;
    let s = &env.services;
    let base = new_id(&env, "tariff", "t1").await;
    s.tariffs().delete(TariffId(base), admin).await.unwrap();
    let count = "SELECT count(*) FROM tariffs";
    let before = scalar(s, count).await;
    old.options.push(format!("o500|t1|500 ГБ|{}|400", gb(500)));
    old.subs = vec![sub(1, "t1", "-|t")];
    old.payments = vec![format!(
        "a1|k1|550|rub|PAID|yookassa|t1|p30|o500|u1|-|{}",
        at(3)
    )];
    import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(scalar(s, count).await, before);
    let report = issues(&env).await;
    assert!(told(&report, "variant_late").is_empty(), "{report:?}");
    assert_eq!(told(&report, "tariff_deleted").len(), 1, "{report:?}");
    assert!(!seen(&env, "u1").await.renews);
}

#[tokio::test]
async fn строки_самого_переноса_попадают_в_отчёт_один_раз() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let old = Old {
        clients: vec![client(1)],
        subs: vec![sub(1, "t1", "-|f")],
        payments: vec![format!(
            "a1|k1|220|rub|PAID|yookassa|t1|p30|-|u1|-|{}",
            at(3)
        )],
        ..Old::default()
    };
    place(&env, 1, 130);
    import(&env, &old.bytes(), Some(admin)).await;
    let report = issues(&env).await;
    let rows: Vec<_> = report
        .iter()
        .filter(|i| i.code == "variant_unclear")
        .collect();
    assert_eq!(rows.len(), 1, "{report:?}");
    assert_eq!(rows[0].stage, "apply");
    let id = SubscriptionId(new_id(&env, "subscription", "u1").await);
    let mut conn = env.services.store().conn().await.unwrap();
    let sub = conn.subscriptions().get(id).await.unwrap();
    assert_eq!(
        sub.tariff_id.map(|t| t.0),
        Some(new_id(&env, "tariff", "t1:o100").await)
    );
}

#[tokio::test]
async fn подписка_сменившая_клиента_не_включает_списания_прежнему() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.clients = (1..=3).map(client).collect();
    old.subs = vec![sub(1, "t1", "-|f"), sub(2, "t1", "-|t")];
    import(&env, &old.bytes(), Some(admin)).await;
    let moved = |n: usize, owner: usize| {
        sub(n, "t2", "-|t").replace(&format!("|k{n}|"), &format!("|k{owner}|"))
    };
    old.clients.push(client(4));
    old.subs = vec![moved(1, 3), moved(2, 4)];
    let (preview, _) = import(&env, &old.bytes(), Some(admin)).await;
    for sub in ["u1", "u2"] {
        assert_eq!(
            seen(&env, sub).await,
            state("Стандарт", false, 30, 0),
            "{sub}"
        );
    }
    let report = issues(&env).await;
    assert_eq!(told(&report, "subscription_owner").len(), 2, "{report:?}");
    let stopped = line(&report, "subscription_owner", "u2").unwrap();
    assert!(stopped.contains("чтобы не списывать"), "{stopped}");
    assert!(
        stopped.contains("теперь у клиента Telegram 1004")
            && stopped.contains("у клиента Telegram 1002"),
        "{stopped}"
    );
    assert!(
        preview
            .skipped
            .iter()
            .any(|s| s.code == "subscription_owner" && s.count == 2)
    );
}

#[tokio::test]
async fn свой_тариф_администратора_не_теряет_автопродление() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.subs = vec![sub(1, "t1", "-|t"), sub(2, "t1", "-|t")];
    import(&env, &old.bytes(), Some(admin)).await;
    run(
        &env,
        "WITH own AS (INSERT INTO tariffs (name, category_id) SELECT 'Свой', min(id) FROM tariff_categories RETURNING id), \
         term AS (INSERT INTO tariff_periods (tariff_id, days, price_rub_minor) \
             SELECT id, 30, 20000 FROM own RETURNING id, tariff_id) \
         UPDATE subscriptions SET tariff_id = term.tariff_id, autorenew_period_id = term.id FROM term",
    )
    .await;
    import(&env, &old.bytes(), Some(admin)).await;
    for sub in ["u1", "u2"] {
        assert_eq!(seen(&env, sub).await, state("Свой", true, 30, 0), "{sub}");
    }
    old.subs[0] = sub(1, "t1", "-|f");
    import(&env, &old.bytes(), Some(admin)).await;
    assert!(!seen(&env, "u1").await.renews);
    assert!(seen(&env, "u2").await.renews);
}

async fn rerun(env: &Env, old: &Old, admin: sn_domain::ids::AdminId) {
    let dump = super::archive::open_bytes(&old.bytes(), &super::wanted).unwrap();
    let mut legacy = super::map_dump(&dump).unwrap();
    let mut conn = env.services.store().conn().await.unwrap();
    let (run, key): (i64, uuid::Uuid) =
        sqlx::query_as("SELECT id, public_id FROM import_runs ORDER BY id DESC LIMIT 1")
            .fetch_one(conn.conn())
            .await
            .unwrap();
    drop(conn);
    super::apply_legacy(&env.services, &mut legacy, run, key, Some(admin), None)
        .await
        .unwrap();
    env.services.set_remna(Some(env.remna.clone()));
}

#[tokio::test]
async fn повторный_запуск_после_сбоя_не_теряет_и_не_повторяет_строки() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.options = mode_options("t1");
    old.subs = vec![
        sub(1, "t1", "-|f"),
        sub(2, "t1", "-|f"),
        sub(3, "t2", "-|t"),
    ];
    old.payments = (1..=2)
        .map(|n| format!("a{n}|k{n}|220|rub|PAID|yookassa|t1|p30|-|u{n}|-|{}", at(3)))
        .collect();
    place(&env, 1, 130);
    place(&env, 2, 130);
    import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(told(&issues(&env).await, "variant_unclear").len(), 2);
    let third = new_id(&env, "subscription", "u3").await;
    run(
        &env,
        &format!("UPDATE subscriptions SET device_limit = 9 WHERE id = {third}"),
    )
    .await;
    let second = new_id(&env, "subscription", "u2").await;
    run(
        &env,
        &format!(
            "DELETE FROM legacy_ids WHERE entity = 'stealthnet:subscription' AND new_id = {second}"
        ),
    )
    .await;
    run(
        &env,
        &format!("UPDATE orders SET subscription_id = NULL WHERE subscription_id = {second}"),
    )
    .await;
    run(
        &env,
        &format!("DELETE FROM subscriptions WHERE id = {second}"),
    )
    .await;
    rerun(&env, &old, admin).await;
    let report = issues(&env).await;
    assert_eq!(told(&report, "variant_unclear").len(), 2, "{report:?}");
    rerun(&env, &old, admin).await;
    assert_eq!(told(&issues(&env).await, "variant_unclear").len(), 2);
}

#[tokio::test]
async fn вторая_база_stealthnet_не_трогает_подписки_первой() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut first = plain();
    first.subs = vec![sub(1, "t1", "-|t")];
    first.payments = vec![format!(
        "a1|k1|150|rub|PAID|yookassa|t1|p30|-|u1|-|{}",
        at(25)
    )];
    import(&env, &first.bytes(), Some(admin)).await;
    let mut second = plain();
    second.clients = vec![
        client(1).replace("k1|", "z1|"),
        client(2).replace("k2|", "z2|"),
    ];
    second.subs = vec![sub(2, "t1", "-|f").replace("u2|k2", "w2|z2")];
    second.payments = vec![format!(
        "c1|z2|150|rub|PAID|yookassa|t1|p30|-|w2|-|{}",
        at(5)
    )];
    let (preview, _) = import(&env, &second.bytes(), Some(admin)).await;
    assert!(seen(&env, "u1").await.renews);
    assert!(told(&issues(&env).await, "subscription_gone").is_empty());
    assert!(preview.skipped.iter().all(|s| s.code != "copy_older"));
    second.subs = vec![sub(2, "t1", "-|t").replace("u2|k2", "w2|z2")];
    import(&env, &second.bytes(), Some(admin)).await;
    assert!(seen(&env, "w2").await.renews);
}

#[test]
fn обрезанная_копия_не_принимается() {
    use std::io::Write;
    let mut old = plain();
    old.subs = vec![sub(1, "t1", "-|t"), sub(2, "t1", "-|t")];
    let whole = String::from_utf8(old.bytes()).unwrap();
    let unended = whole.replace("-- PostgreSQL database dump complete\n", "");
    let torn = &whole[..whole.find("u2\tk2").unwrap()];
    let read = |bytes: &[u8]| {
        let path = std::env::temp_dir().join(format!("sn-cut-{}", uuid::Uuid::new_v4().simple()));
        std::fs::write(&path, bytes).unwrap();
        let read = super::read_file(&path, None);
        std::fs::remove_file(&path).unwrap();
        read
    };
    let packed = |text: &str| {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(text.as_bytes()).unwrap();
        gz.finish().unwrap()
    };
    for text in [torn, unended.as_str()] {
        for bytes in [text.as_bytes().to_vec(), packed(text)] {
            let Err(super::archive::OpenError::Unsupported(why)) = read(&bytes) else {
                panic!("обрезанный файл принят");
            };
            assert!(why.contains("обрывается на середине"), "{why}");
        }
    }
    for bytes in [whole.as_bytes().to_vec(), packed(&whole)] {
        assert_eq!(read(&bytes).unwrap().0.subscriptions.len(), 2);
    }
}

#[tokio::test]
async fn копия_без_таблицы_подписок_не_выключает_автопродление() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.client_columns = format!(
        "{CLIENT}|remnawave_uuid|current_tariff_id|auto_renew_enabled|auto_renew_tariff_id"
    );
    old.clients = vec![
        format!("{}|501|t1|f|-", client(1)),
        format!("{}|-|-|f|-", client(2)),
    ];
    old.subs = vec![sub(1, "t1", "-|t"), sub(2, "t1", "-|t")];
    import(&env, &old.bytes(), Some(admin)).await;
    let text = String::from_utf8(old.bytes()).unwrap();
    let start = text.find("COPY public.subscriptions").unwrap();
    let end = start + text[start..].find("\\.\n").unwrap() + 3;
    let bare = format!("{}{}", &text[..start], &text[end..]);
    let (preview, _) = import(&env, bare.as_bytes(), Some(admin)).await;
    assert!(seen(&env, "u1").await.renews);
    assert!(seen(&env, "u2").await.renews);
    let told = preview.skipped.iter().find(|s| s.code == "copy_partial");
    assert_eq!(told.map(|s| s.count), Some(1));
}

#[tokio::test]
async fn старая_копия_не_меняет_балансы() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut fresh = plain();
    let rich = |n: usize, sum: u32| client(n).replace("|CLIENT|0|", &format!("|CLIENT|{sum}|"));
    fresh.clients = vec![rich(1, 500), rich(2, 100)];
    fresh.subs = vec![sub(1, "t1", "-|t")];
    fresh.payments = vec![format!(
        "a1|k1|150|rub|PAID|yookassa|t1|p30|-|u1|-|{}",
        at(20)
    )];
    import(&env, &fresh.bytes(), Some(admin)).await;
    let balance = async |n: usize| {
        let id = new_id(&env, "client", &format!("k{n}")).await;
        scalar(
            &env.services,
            &format!("SELECT COALESCE(sum(amount_minor), 0)::bigint FROM client_balances WHERE client_id = {id}"),
        )
        .await
    };
    let mut stale = plain();
    stale.clients = vec![rich(1, 200), rich(2, 300)];
    stale.subs = vec![sub(1, "t1", "-|t")];
    stale.payments = vec![format!(
        "a0|k1|150|rub|PAID|yookassa|t1|p30|-|u1|-|{}",
        at(2)
    )];
    import(&env, &stale.bytes(), Some(admin)).await;
    assert_eq!((balance(1).await, balance(2).await), (50_000, 10_000));
    fresh.clients = vec![rich(1, 400), rich(2, 150)];
    import(&env, &fresh.bytes(), Some(admin)).await;
    assert_eq!((balance(1).await, balance(2).await), (40_000, 15_000));
}

#[tokio::test]
async fn срок_выбранный_здесь_остаётся() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.prices.push("q90|t2|90|800|1".into());
    old.subs = (1..=4).map(|n| sub(n, "t1", "-|t")).collect();
    import(&env, &old.bytes(), Some(admin)).await;
    run(
        &env,
        "UPDATE subscriptions s SET autorenew_period_id = p.id FROM tariff_periods p \
         WHERE p.tariff_id = s.tariff_id AND p.days = 90",
    )
    .await;
    old.subs = vec![
        sub(1, "t2", "-|t"),
        sub(2, "t1", "-|f"),
        sub(3, "t1", "-|t"),
        sub(4, "t1", "-|t").replace("|t|-|", "|t|p90|"),
    ];
    import(&env, &old.bytes(), Some(admin)).await;
    let report = issues(&env).await;
    assert_eq!(seen(&env, "u1").await, state("Премиум", true, 90, 0));
    let first = line(&report, "subscription_changed", "u1").unwrap();
    assert!(
        first.contains("«Премиум»") && first.contains("останется прежним"),
        "{first}"
    );
    assert!(!seen(&env, "u2").await.renews);
    let second = line(&report, "subscription_changed", "u2").unwrap();
    assert!(second.contains("автопродление выключили"), "{second}");
    assert_eq!(seen(&env, "u3").await, state("Стандарт", true, 90, 0));
    assert_eq!(seen(&env, "u4").await, state("Стандарт", true, 90, 0));
    assert_eq!(told(&report, "subscription_changed").len(), 2, "{report:?}");
}

#[tokio::test]
async fn подарок_здесь_не_считается_оплатой_а_одинаковый_итог_не_назван() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.subs = vec![sub(1, "t1", "-|t"), sub(2, "t1", "-|f")];
    import(&env, &old.bytes(), Some(admin)).await;
    let id = new_id(&env, "subscription", "u1").await;
    run(
        &env,
        &format!(
            "INSERT INTO orders (client_id, subscription_id, kind, status, intent, quote, currency, total_minor, paid_at) \
             SELECT client_id, id, 'module_grant', 'fulfilled', '{{\"type\":\"module_grant\"}}', '{{}}', 'RUB', 0, now() \
             FROM subscriptions WHERE id = {id}"
        ),
    )
    .await;
    run(
        &env,
        "UPDATE subscriptions SET autorenew_enabled = true WHERE remna_user_id = 502",
    )
    .await;
    old.subs = vec![sub(1, "t2", "-|f"), sub(2, "t1", "-|t")];
    import(&env, &old.bytes(), Some(admin)).await;
    let first = seen(&env, "u1").await;
    assert_eq!((first.tariff.as_str(), first.renews), ("Премиум", false));
    assert_eq!(seen(&env, "u2").await, state("Стандарт", true, 30, 0));
    let report = issues(&env).await;
    assert!(
        told(&report, "subscription_changed").is_empty(),
        "{report:?}"
    );
}

#[tokio::test]
async fn своя_оплата_главнее_поздней_без_ссылки() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = Old {
        clients: (1..=3).map(client).collect(),
        subs: (1..=3).map(|n| sub(n, "t1", "-|f")).collect(),
        ..Old::default()
    };
    let pay = |id: &str, n: usize, option: &str, sub: &str, day: u32| {
        format!(
            "{id}|k{n}|999|rub|PAID|yookassa|t1|p30|{option}|{sub}|-|{}",
            at(day)
        )
    };
    old.payments = vec![
        pay("a1", 1, "o100", "u1", 3),
        pay("b1", 1, "o300", "-", 9),
        pay("a2", 2, "o100", "u2", 3),
        pay("b2", 2, "o100", "-", 9),
        pay("a3", 3, "o100", "u3", 3),
        pay("b3", 3, "o300", "u3", 9),
    ];
    for n in 1..=3 {
        place(&env, n, 300);
    }
    import(&env, &old.bytes(), Some(admin)).await;
    let report = issues(&env).await;
    for (sub, tariff, marked) in [
        ("u1", "Стандарт · 100 ГБ", true),
        ("u2", "Стандарт · 100 ГБ", false),
        ("u3", "Стандарт · 300 ГБ", false),
    ] {
        assert_eq!(tariff_of(&env, sub).await, tariff, "{sub}");
        assert_eq!(
            line(&report, "variant_unclear", sub).is_some(),
            marked,
            "{sub}: {report:?}"
        );
    }
}

#[tokio::test]
async fn подписка_на_удалённом_тарифе_не_названа_изменённой_при_той_же_копии() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    import(&env, &old.bytes(), Some(admin)).await;
    let base = TariffId(new_id(&env, "tariff", "t1").await);
    env.services.tariffs().delete(base, admin).await.unwrap();
    old.subs = vec![sub(1, "t1", "-|t")];
    for _ in 0..3 {
        import(&env, &old.bytes(), Some(admin)).await;
        assert!(!seen(&env, "u1").await.renews);
        let report = issues(&env).await;
        assert!(
            told(&report, "subscription_changed").is_empty(),
            "{report:?}"
        );
    }
    let premium = new_id(&env, "tariff", "t2").await;
    run(
        &env,
        &format!("UPDATE subscriptions SET tariff_id = {premium}"),
    )
    .await;
    import(&env, &old.bytes(), Some(admin)).await;
    let report = issues(&env).await;
    assert_eq!(told(&report, "subscription_changed").len(), 1, "{report:?}");
}

#[tokio::test]
async fn прежний_владелец_назван_и_когда_в_копии_его_нет() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.clients = (1..=3).map(client).collect();
    old.subs = (1..=3).map(|n| sub(n, "t1", "-|t")).collect();
    import(&env, &old.bytes(), Some(admin)).await;
    run(
        &env,
        "UPDATE client_identities SET meta = '{\"username\": \"vera\"}' WHERE value = '1002'",
    )
    .await;
    run(&env, "DELETE FROM client_identities WHERE value = '1003'").await;
    let nameless = new_id(&env, "client", "k3").await;
    old.clients = vec![client(4)];
    old.subs = (1..=3)
        .map(|n| sub(n, "t1", "-|t").replace(&format!("|k{n}|"), "|k4|"))
        .collect();
    import(&env, &old.bytes(), Some(admin)).await;
    let report = issues(&env).await;
    for (sub, who) in [
        ("u1", "Telegram 1001".to_string()),
        ("u2", "@vera".to_string()),
        ("u3", format!("№ {nameless}")),
    ] {
        let text = line(&report, "subscription_owner", sub).unwrap();
        assert!(
            text.contains(&format!("осталась у клиента {who}.")),
            "{text}"
        );
        assert!(text.contains("у клиента Telegram 1004"), "{text}");
        assert!(!seen(&env, sub).await.renews);
    }
}
