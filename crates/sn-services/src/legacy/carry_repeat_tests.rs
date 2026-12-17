use super::carry_tests::{
    CLIENT, Old, SUB, gb, held, issues, new_id, ready, ready_with, rows, table, tariff_of, told,
    trials,
};
use super::runs::IssueRow;
use super::tests::{Env, S1, import, scalar};
use sn_domain::devices::{CurrentDevices, DeviceChoice};
use sn_domain::ids::{CategoryId, ClientId, SubscriptionId, TariffId};
use sn_modules::ModuleRegistry;
use sn_store::Db;

const END: &str = "2026-12-10 00:00:00";
const PAID: &str = "2026-10-01 10:00:00|2026-10-01 10:00:00";

fn clients(count: u32) -> Vec<String> {
    (1..=count)
        .map(|n| format!("k{n}|CLIENT|0|{}|f|-|f|-|-", 1000 + n))
        .collect()
}

fn renewed(id: u32, tariff: &str, price: &str, option: &str) -> String {
    format!(
        "u{id}|k{id}|{}|0|{tariff}|-|0|0|{price}|t|{option}|-|-|{END}",
        500 + id
    )
}

fn of_sub<'a>(report: &'a [IssueRow], code: &str, sub: &str) -> Option<&'a str> {
    report
        .iter()
        .find(|i| i.code == code && i.old_id.as_deref() == Some(sub))
        .map(|i| i.details.as_str())
}

async fn renewal_days(env: &Env, sub: &str) -> i64 {
    let id = new_id(env, "subscription", sub).await;
    scalar(
        &env.services,
        &format!(
            "SELECT COALESCE((SELECT p.days::bigint FROM subscriptions s JOIN tariff_periods p \
             ON p.id = s.autorenew_period_id AND p.tariff_id = s.tariff_id \
             WHERE s.id = {id} AND s.autorenew_enabled), 0)"
        ),
    )
    .await
}

#[tokio::test]
async fn вариант_берётся_по_объёму_в_remnawave_а_не_по_сумме() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = Old {
        clients: clients(6),
        subs: (1..=6)
            .map(|id| format!("u{id}|k{id}|{}|0|t1|-|0|0|-|f|-|-|-|{END}", 500 + id))
            .collect(),
        payments: vec![
            format!("a1|k1|220|rub|PAID|yookassa|t1|p30|-|u1|-|{PAID}"),
            format!("a2|k2|240|rub|PAID|yookassa|t1|p30|-|u2|-|{PAID}"),
            format!("a3|k3|220|rub|PAID|yookassa|t1|p30|-|u3|-|{PAID}"),
            format!("a4|k4|400|rub|PAID|yookassa|t1|p30|o300|u4|-|{PAID}"),
            format!("a5|k5|999|rub|PAID|yookassa|t1|p30|-|u5|-|{PAID}"),
            "a6|k1|777|rub|PENDING|yookassa|t1|p30|-|u1|-|2026-11-17 08:00:00|-".into(),
        ],
        ..Old::default()
    };
    old.options
        .push(format!("o100n|t1|100 ГБ ночью|{}|90", gb(100)));
    for (id, size) in [(1, 300), (2, 100), (3, 130), (4, 50), (5, 100), (6, 130)] {
        held(&env, id, size);
    }
    let (preview, _) = import(&env, &old.bytes(), Some(admin)).await;
    for (sub, tariff) in [
        ("u1", "Стандарт · 300 ГБ"),
        ("u2", "Стандарт · 100 ГБ ночью"),
        ("u3", "Стандарт · 100 ГБ"),
        ("u4", "Стандарт · 300 ГБ"),
        ("u5", "Стандарт · 100 ГБ"),
        ("u6", "Стандарт · 50 ГБ"),
    ] {
        assert_eq!(tariff_of(&env, sub).await, tariff, "{sub}");
    }
    let report = issues(&env).await;
    let unclear = |sub| of_sub(&report, "variant_unclear", sub);
    for sub in ["u2", "u4"] {
        assert_eq!(unclear(sub), None, "{sub}");
    }
    let both = unclear("u1").unwrap();
    assert!(
        both.contains("по оплате это «Стандарт · 100 ГБ»") && both.contains("«Стандарт · 300 ГБ»")
    );
    assert!(unclear("u3").unwrap().contains("взят по оплате"));
    assert!(unclear("u5").unwrap().contains("такой же объём"));
    assert!(unclear("u6").unwrap().contains("оплат этой подписки"));
    let told = preview
        .skipped
        .iter()
        .find(|s| s.code == "variant_unclear")
        .unwrap();
    assert_eq!(told.count, 4);
    assert_eq!(
        scalar(
            &env.services,
            "SELECT (intent ->> 'tariff_id')::bigint FROM legacy_invoices WHERE old_id = 'a6'"
        )
        .await,
        new_id(&env, "tariff", "t1:o300").await
    );
}

#[tokio::test]
async fn срок_автопродления_берётся_по_правилам_старой_панели() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = Old {
        clients: clients(6),
        subs: vec![
            renewed(1, "t1", "400", "-"),
            renewed(2, "t1", "650", "-"),
            renewed(3, "t1", "111", "gone"),
            renewed(4, "t1", "150", "p90"),
            renewed(5, "t1", "-", "q30"),
        ],
        ..Old::default()
    };
    old.prices.push("p7|t1|7|50|2".into());
    held(&env, 2, 300);
    held(&env, 6, 300);
    import(&env, &old.bytes(), Some(admin)).await;
    for (sub, days) in [("u1", 90), ("u2", 90), ("u3", 30), ("u4", 90), ("u5", 30)] {
        assert_eq!(renewal_days(&env, sub).await, days, "{sub}");
    }
    assert_eq!(tariff_of(&env, "u2").await, "Стандарт · 300 ГБ");
    let report = issues(&env).await;
    assert!(told(&report, "autorenew_period").is_empty(), "{report:?}");

    let variant = new_id(&env, "tariff", "t1:o300").await;
    let mut conn = env.services.store().conn().await.unwrap();
    sqlx::query("UPDATE tariff_periods SET active = false WHERE tariff_id = $1 AND days = 90")
        .bind(variant)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    old.subs.push(renewed(6, "t1", "-", "p90"));
    import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(renewal_days(&env, "u6").await, 30);
    let report = issues(&env).await;
    let line = told(&report, "autorenew_period");
    assert_eq!(line.len(), 1, "{report:?}");
    assert!(
        line[0].contains("90\u{a0}дней") && line[0].contains("30\u{a0}дней"),
        "{line:?}"
    );
}

#[tokio::test]
async fn сохранённый_в_старой_панели_тариф_не_плодит_варианты_и_не_снимает_запреты() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let restricted = |id: u32| format!("k{id}|CLIENT|0|{}|f|-|f|[\"t1\"]|-", 1000 + id);
    let mut old = Old {
        clients: vec![restricted(1), restricted(2)],
        subs: vec![renewed(1, "t1", "-", "p90")],
        ..Old::default()
    };
    held(&env, 1, 100);
    held(&env, 3, 300);
    held(&env, 4, 100);
    import(&env, &old.bytes(), Some(admin)).await;
    let s = &env.services;
    let blocks = "SELECT count(*) FROM client_tariff_blocks";
    assert_eq!(scalar(s, blocks).await, 6);
    let hundred = new_id(&env, "tariff", "t1:o100").await;

    old.prices = rows(["n30|t1|30|170|0", "n90|t1|90|450|1", "q30|t2|30|300|0"]);
    old.options = vec![
        format!("m50|t1|50 ГБ|{}|0", gb(50)),
        format!("m100|t1|Сто|{}|90", gb(100)),
        format!("m300|t1|300 ГБ|{}|260", gb(350)),
    ];
    old.clients.extend([restricted(3), restricted(4)]);
    old.subs = vec![
        renewed(1, "t1", "-", "n90"),
        renewed(3, "t1", "-", "n90"),
        renewed(4, "t1", "540", "p90"),
    ];
    held(&env, 3, 350);
    import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(scalar(s, "SELECT count(*) FROM tariffs").await, 4);
    assert_eq!(
        scalar(s, "SELECT count(*) FROM tariffs WHERE on_sale").await,
        4
    );
    assert_eq!(new_id(&env, "tariff", "t1:m100").await, hundred);
    assert_eq!(
        new_id(&env, "tariff", "t1:m300").await,
        new_id(&env, "tariff", "t1:o300").await
    );
    assert_eq!(tariff_of(&env, "u3").await, "Стандарт · 300 ГБ");
    assert_eq!(tariff_of(&env, "u4").await, "Стандарт · 100 ГБ");
    for sub in ["u1", "u3", "u4"] {
        assert_eq!(renewal_days(&env, sub).await, 90, "{sub}");
    }
    assert_eq!(scalar(s, blocks).await, 12);
    let report = issues(&env).await;
    for code in [
        "block_changed",
        "variant_late",
        "variant_matched",
        "autorenew_period",
    ] {
        assert!(told(&report, code).is_empty(), "{code}: {report:?}");
    }

    let mut conn = s.store().conn().await.unwrap();
    conn.client_tariff_blocks()
        .remove(
            ClientId(new_id(&env, "client", "k2").await),
            TariffId(hundred),
        )
        .await
        .unwrap();
    drop(conn);
    old.options = vec![
        format!("x50|t1|50 ГБ|{}|0", gb(50)),
        format!("x100|t1|Сто|{}|90", gb(100)),
        format!("x300|t1|300 ГБ|{}|260", gb(350)),
    ];
    old.clients[0] = "k1|CLIENT|0|1001|f|-|f|-|-".into();
    let (_, again) = import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(again.counts.tariffs, 0);
    assert_eq!(new_id(&env, "tariff", "t1:x100").await, hundred);
    assert_eq!(scalar(s, blocks).await, 11);
    assert_eq!(told(&issues(&env).await, "block_changed").len(), 1);
}

#[tokio::test]
async fn запрет_который_остановит_автопродление_назван_с_датой() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let old = Old {
        options: Vec::new(),
        clients: rows([
            "k1|CLIENT|0|1001|f|-|f|[\"t1\"]|-",
            "k2|CLIENT|0|1002|f|-|f|[\"t1\"]|-",
            "k3|CLIENT|0|1003|f|-|f|[\"t2\"]|-",
        ]),
        subs: vec![
            renewed(1, "t1", "-", "p30"),
            format!("u2|k2|502|0|t1|-|0|0|-|f|-|-|-|{END}"),
            renewed(3, "t1", "-", "p30"),
        ],
        ..Old::default()
    };
    let (preview, _) = import(&env, &old.bytes(), Some(admin)).await;
    let report = issues(&env).await;
    let line = told(&report, "autorenew_blocked");
    assert_eq!(line.len(), 1, "{report:?}");
    let user = env.remna.user(sn_domain::ids::RemnaUserId(501)).unwrap();
    let ends = format!("закончится {}", user.expire_at.format("%d.%m.%Y"));
    assert!(
        line[0].contains(&ends) && line[0].contains("«Стандарт»"),
        "{line:?}"
    );
    assert!(
        preview
            .skipped
            .iter()
            .any(|s| s.code == "autorenew_blocked" && s.count == 1)
    );
    assert_eq!(
        scalar(
            &env.services,
            "SELECT count(*) FROM client_tariff_blocks b JOIN subscriptions s \
             ON s.client_id = b.client_id AND s.tariff_id = b.tariff_id WHERE s.autorenew_enabled"
        )
        .await,
        1
    );
    let client = ClientId(new_id(&env, "client", "k1").await);
    let tariff = TariffId(new_id(&env, "tariff", "t1").await);
    let mut conn = env.services.store().conn().await.unwrap();
    conn.client_tariff_blocks()
        .remove(client, tariff)
        .await
        .unwrap();
    drop(conn);
    import(&env, &old.bytes(), Some(admin)).await;
    assert!(told(&issues(&env).await, "autorenew_blocked").is_empty());
}

#[tokio::test]
async fn порог_на_каждое_устройство_переносится() {
    let Some((env, admin)) =
        ready_with(ModuleRegistry::new(sn_modules::catalog::all()).unwrap()).await
    else {
        return;
    };
    let old = Old {
        rest: table(
            "traffic_abuse_rules",
            "id|name|enabled|window_kind|limit_bytes|action|scope_kind|scale_with_devices",
            &[
                format!("l1|На устройство|t|day|{}|WARN|all|t", gb(20)),
                format!("l2|Общий|t|day|{}|WARN|all|f", gb(90)),
            ],
        ),
        ..Old::default()
    };
    import(&env, &old.bytes(), Some(admin)).await;
    let mut conn = env.services.store().conn().await.unwrap();
    let found: Vec<(Option<String>, bool)> =
        sqlx::query_as("SELECT note, per_device FROM traffic_limit_rules ORDER BY id")
            .fetch_all(conn.conn())
            .await
            .unwrap();
    assert_eq!(
        found,
        [
            (Some("Из старой панели: На устройство".into()), true),
            (Some("Из старой панели: Общий".into()), false),
        ]
    );
    drop(conn);
    let report = issues(&env).await;
    assert!(told(&report, "limit_rule")[0].contains("умножается на число устройств"));
}

#[tokio::test]
async fn подаренные_устройства_остаются_лимитом_и_не_открывают_бесплатную_докупку() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let old = Old {
        options: Vec::new(),
        subs: vec![format!("u1|k1|501|0|t1|-|2|0|-|f|-|-|-|{END}")],
        ..Old::default()
    };
    import(&env, &old.bytes(), Some(admin)).await;
    let id = SubscriptionId(new_id(&env, "subscription", "u1").await);
    let tariff = TariffId(new_id(&env, "tariff", "t1").await);
    let check = async || {
        let mut conn = env.services.store().conn().await.unwrap();
        let sub = conn.subscriptions().get(id).await.unwrap();
        assert_eq!((sub.device_limit, sub.extra_devices), (Some(5), 0));
        assert_eq!(sub.device_price, None);
        let choice = DeviceChoice::new(3, 5, CurrentDevices::of(&sub, tariff, None));
        assert_eq!(
            (choice.suggested, choice.total(0), choice.total(1)),
            (0, 5, 6)
        );
    };
    check().await;

    let mut conn = env.services.store().conn().await.unwrap();
    sqlx::query(
        "UPDATE subscriptions SET device_limit = NULL, extra_devices = 2, device_price_minor = 0, \
         device_price_currency = 'RUB' WHERE id = $1",
    )
    .bind(id.0)
    .execute(conn.conn())
    .await
    .unwrap();
    sqlx::query(
        "UPDATE legacy_ids SET data = data - 'device_limit' - 'put' || '{\"device_price\": true}' \
         WHERE entity = 'stealthnet:subscription'",
    )
    .execute(conn.conn())
    .await
    .unwrap();
    drop(conn);
    import(&env, &old.bytes(), Some(admin)).await;
    check().await;

    let mut conn = env.services.store().conn().await.unwrap();
    conn.subscriptions()
        .set_device_limit(id, None)
        .await
        .unwrap();
    drop(conn);
    import(&env, &old.bytes(), Some(admin)).await;
    let mut conn = env.services.store().conn().await.unwrap();
    assert_eq!(
        conn.subscriptions().get(id).await.unwrap().device_limit,
        None
    );
}

#[tokio::test]
async fn удалённый_здесь_тариф_повторный_перенос_не_создаёт() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = Old {
        categories: rows(["cat1|VPN|0", "cat2|Семейные|1"]),
        options: Vec::new(),
        clients: clients(2),
        subs: vec![format!("u1|k1|501|0|t1|-|0|0|-|f|-|-|-|{END}")],
        ..Old::default()
    };
    old.tariffs[1] = old.tariffs[1].replace("t2|cat1", "t2|cat2");
    import(&env, &old.bytes(), Some(admin)).await;
    let s = &env.services;
    let gone = new_id(&env, "tariff", "t2").await;
    let category = new_id(&env, "category", "cat2").await;
    s.tariffs().delete(TariffId(gone), admin).await.unwrap();
    s.tariffs()
        .delete_category(CategoryId(category), None, admin)
        .await
        .unwrap();

    old.clients[1] = "k2|CLIENT|0|1002|f|-|f|[\"t2\"]|-".into();
    old.subs.push(renewed(2, "t2", "-", "q30"));
    let (preview, again) = import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(again.counts.tariffs, 0);
    let tariffs = "SELECT count(*) FROM tariffs WHERE deleted_at IS NULL";
    let categories = "SELECT count(*) FROM tariff_categories WHERE deleted_at IS NULL";
    assert_eq!(
        (scalar(s, tariffs).await, scalar(s, categories).await),
        (1, 1)
    );
    let sub = new_id(&env, "subscription", "u2").await;
    assert_eq!(
        scalar(
            s,
            &format!(
                "SELECT tariff_id FROM subscriptions WHERE id = {sub} AND NOT autorenew_enabled"
            )
        )
        .await,
        gone
    );
    assert_eq!(
        scalar(s, "SELECT count(*) FROM client_tariff_blocks").await,
        0
    );
    let report = issues(&env).await;
    let line = told(&report, "tariff_deleted");
    assert_eq!(line.len(), 1, "{report:?}");
    assert!(line[0].contains("«Премиум»"), "{line:?}");
    assert!(preview.skipped.iter().any(|s| s.code == "tariff_deleted"));
    let view = s
        .subscriptions()
        .list_for_client(ClientId(new_id(&env, "client", "k2").await))
        .await
        .unwrap();
    assert!(view.len() == 1 && view[0].tariff.is_none());

    old.tariffs.push(format!(
        "t3|cat2|Новый|100|30|rub|{{{S1}}}|-|no_reset|1|0|-|f|-|-|-"
    ));
    import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(
        (scalar(s, tariffs).await, scalar(s, categories).await),
        (2, 2)
    );
    assert!(told(&issues(&env).await, "tariff_deleted").is_empty());
}

#[tokio::test]
async fn выключенные_в_старой_панели_пробные_не_отменяют_взятых_вариантов() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = Old {
        settings: rows([
            "s1|default_currency|rub",
            "s2|multi_subscriptions_enabled|true",
        ]),
        clients: clients(1),
        rest: trials(),
        ..Old::default()
    };
    import(&env, &old.bytes(), Some(admin)).await;
    let s = &env.services;
    assert!(s.settings_ops().trial().each_variant);
    old.clients = clients(4);
    old.clients[2] = "k3|CLIENT|0|1003|t|-|f|-|-".into();
    old.subs = vec![
        format!("u1|k1|501|0|t2|-|0|0|-|f|-|-|-|{END}"),
        format!("u2|k2|502|0|t2|-|0|0|-|f|-|-|-|{END}"),
    ];
    old.rest = trials()
        .replace("\tt\t0\t", "\tf\t0\t")
        .replace("\tt\t1\t", "\tf\t1\t")
        .replace("w1\tk1\tr1", "w1\tk2\tr2");
    assert!(!old.rest.contains("\tt\t"));
    import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(scalar(s, "SELECT count(*) FROM trial_claims").await, 1);
    assert_eq!(
        scalar(s, "SELECT count(*) FROM trial_claims WHERE value = '1003'").await,
        1
    );
    assert_eq!(
        scalar(
            s,
            "SELECT count(*) FROM trial_variant_claims WHERE value = '1002' AND variant = 2"
        )
        .await,
        1
    );
    assert_eq!(
        scalar(s, "SELECT count(*) FROM trial_variant_claims").await,
        2
    );
    assert!(told(&issues(&env).await, "trial_unknown")[0].contains("какой: 1"));
}

#[tokio::test]
async fn отчёт_называет_только_то_что_старая_панель_применяла() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = Old {
        options: Vec::new(),
        client_columns: format!("{CLIENT}|remnawave_uuid|auto_renew_enabled|auto_renew_tariff_id"),
        clients: (1..=6)
            .map(|n| {
                let own = if n == 6 { "506|t|t1" } else { "-|f|-" };
                format!("k{n}|CLIENT|0|{}|f|-|f|-|-|{own}", 1000 + n)
            })
            .collect(),
        sub_columns: format!("{SUB}|auto_renew_tariff_id"),
        subs: vec![
            renewed(1, "t1", "111", "p30") + "|t2",
            renewed(2, "t3", "111", "-") + "|t3",
            format!("u3|k3|503|0|t3|-|1|40|111|t|-|-|-|{END}|t3"),
            renewed(4, "-", "400", "-") + "|t1",
            renewed(5, "t3", "100", "-") + "|-",
            format!("u6|k6|506|0|t1|-|0|0|-|f|-|-|-|{END}|-"),
        ],
        ..Old::default()
    };
    old.tariffs.push(format!(
        "t3|cat1|Без сроков|100|30|rub|{{{S1}}}|-|no_reset|1|5|40|f|-|-|-"
    ));
    import(&env, &old.bytes(), Some(admin)).await;
    let report = issues(&env).await;
    let own: Vec<&str> = report
        .iter()
        .filter(|i| i.code == "custom_price")
        .filter_map(|i| i.old_id.as_deref())
        .collect();
    assert_eq!(own, ["u2"], "{report:?}");
    assert!(told(&report, "autorenew_tariff").is_empty(), "{report:?}");
    assert_eq!(tariff_of(&env, "u1").await, "Стандарт");
    assert_eq!(tariff_of(&env, "u4").await, "Стандарт");
    assert_eq!(renewal_days(&env, "u4").await, 90);
    let client = told(&report, "autorenew_client");
    assert_eq!(client.len(), 1, "{report:?}");
    assert!(client[0].contains("в профиле клиента"), "{client:?}");
    import(&env, &old.bytes(), Some(admin)).await;
    assert!(told(&issues(&env).await, "autorenew_client").is_empty());
}
