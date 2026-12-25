use super::carry_tests::{CLIENT, Old, forget, gb, issues, new_id, ready, tariff_of, told};
use super::follow::{REFRESHED, RefreshPlan};
use super::follow_tests::{
    END, at, client, line, mode_options, place, plain, run, seen, state, sub,
};
use super::runs::{IssueRow, Outcome, Preview, RunState, StartOptions};
use super::tests::{Env, import, import_with, scalar, wait};
use sn_domain::ids::{AdminId, TariffId};
use sn_store::Db;

const TICKED: StartOptions = StartOptions {
    replace_mail: false,
    replace_multi: false,
    refresh_subscriptions: true,
};

async fn ticked(env: &Env, old: &Old, admin: AdminId) -> (Preview, Outcome) {
    import_with(env, &old.bytes(), Some(admin), TICKED).await
}

fn plan(preview: &Preview) -> &RefreshPlan {
    preview.refresh.as_ref().expect("галочки нет")
}

fn count(skips: &[super::model::Skip], code: &str) -> u64 {
    skips.iter().find(|s| s.code == code).map_or(0, |s| s.count)
}

async fn renewing(env: &Env) -> i64 {
    let sql = "SELECT count(*) FROM subscriptions WHERE autorenew_enabled";
    scalar(&env.services, sql).await
}

async fn marked(env: &Env) -> i64 {
    let sql =
        "SELECT count(*) FROM legacy_ids WHERE entity = 'stealthnet:subscription' AND data ? 'put'";
    scalar(&env.services, sql).await
}

async fn rerun(env: &Env, old: &Old, admin: AdminId, refresh: bool) {
    run(
        env,
        &format!(
            "UPDATE import_runs SET options = '{{\"refresh_subscriptions\": {refresh}}}' \
             WHERE id = (SELECT max(id) FROM import_runs)"
        ),
    )
    .await;
    let dump = super::archive::open_bytes(&old.bytes(), &super::wanted).unwrap();
    let mut legacy = super::map_dump(&dump).unwrap();
    let mut conn = env.services.store().conn().await.unwrap();
    let (id, key): (i64, uuid::Uuid) =
        sqlx::query_as("SELECT id, public_id FROM import_runs ORDER BY id DESC LIMIT 1")
            .fetch_one(conn.conn())
            .await
            .unwrap();
    drop(conn);
    super::apply_legacy(&env.services, &mut legacy, id, key, Some(admin), None)
        .await
        .unwrap();
    env.services.set_remna(Some(env.remna.clone()));
}

async fn pay(env: &Env, old: &str) {
    let id = new_id(env, "subscription", old).await;
    run(
        env,
        &format!(
            "INSERT INTO orders (client_id, subscription_id, kind, status, intent, quote, currency, total_minor, paid_at) \
             SELECT client_id, id, 'renewal', 'fulfilled', '{{\"type\":\"renewal\"}}', '{{}}', 'RUB', 15000, now() \
             FROM subscriptions WHERE id = {id}"
        ),
    )
    .await;
}

fn refreshed<'a>(report: &'a [IssueRow], old: &str) -> &'a str {
    report
        .iter()
        .find(|i| i.code == REFRESHED && i.old_id.as_deref() == Some(old))
        .map(|i| i.details.as_str())
        .unwrap_or_default()
}

#[tokio::test]
async fn с_галочкой_подписки_становятся_как_в_копии() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.subs = vec![
        sub(1, "t1", "-|f"),
        format!("u2|k2|502|0|t1|tr1|0|0|-|f|-|-|-|{END}"),
        sub(3, "t1", "-|t"),
        sub(4, "t1", "-|t"),
        sub(5, "t1", "-|f"),
        sub(6, "t1", "-|t"),
    ];
    let (first, _) = import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(first.refresh, None);
    forget(&env).await;
    old.subs = vec![
        sub(1, "t2", "-|t"),
        format!("u2|k2|502|0|t1|-|2|60|-|f|-|-|-|{END}"),
        sub(3, "t1", "-|f"),
        sub(4, "t1", "-|t").replace("|t|-|", "|t|p90|"),
        format!("u5|k5|505|0|t1|-|2|0|-|f|-|-|-|{END}"),
        sub(6, "t1", "-|t"),
    ];
    let (preview, _) = import(&env, &old.bytes(), Some(admin)).await;
    let first = plan(&preview).clone();
    assert_eq!(
        (first.count, first.starts, first.stops, first.unsold),
        (5, 1, 1, 0)
    );
    assert_eq!(count(&preview.skipped, "subscription_differs"), 3);
    assert_eq!(count(&first.kept, "subscription_differs"), 0);
    assert_eq!(count(&first.taken, "subscription_differs"), 0);
    assert_eq!(seen(&env, "u1").await, state("Стандарт", false, 30, 0));
    assert_eq!(told(&issues(&env).await, REFRESHED), Vec::<&str>::new());

    let (preview, outcome) = ticked(&env, &old, admin).await;
    let report = issues(&env).await;
    let planned = plan(&preview).count;
    assert_eq!(told(&report, REFRESHED).len() as u64, planned, "{report:?}");
    assert_eq!(outcome.refreshed, planned);
    assert_eq!(outcome.issues, 1, "{report:?}");
    assert!(told(&report, "subscription_differs").is_empty());
    assert_eq!(seen(&env, "u1").await, state("Премиум", true, 30, 0));
    let bought = seen(&env, "u2").await;
    assert_eq!((bought.kind.as_str(), bought.extra), ("paid", 2));
    assert_eq!(bought.price, Some(3_000));
    assert!(!seen(&env, "u3").await.renews);
    assert_eq!(seen(&env, "u4").await, state("Стандарт", true, 90, 0));
    assert_eq!(seen(&env, "u5").await.device_limit, Some(5));
    assert_eq!(seen(&env, "u6").await, state("Стандарт", true, 30, 0));
    assert_eq!(marked(&env).await, 6);
    for (sub, part) in [
        (
            "u1",
            "тариф «Стандарт» → «Премиум»; автопродление: выключено → на 30 дней",
        ),
        (
            "u2",
            "вид: пробная → платная; устройства: доп. 0 по цене тарифа → доп. 2 по 30 ₽",
        ),
        ("u3", "автопродление: на 30 дней → выключено"),
        ("u4", "автопродление: на 30 дней → на 90 дней"),
        ("u5", "→ всего 5"),
    ] {
        let text = refreshed(&report, sub).replace('\u{a0}', " ");
        assert!(text.contains(part), "{sub}: {text}");
    }
    old.subs[0] = sub(1, "t1", "-|f");
    let (preview, _) = import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(preview.refresh, None);
    let next = seen(&env, "u1").await;
    assert_eq!((next.tariff.as_str(), next.renews), ("Стандарт", false));
}

#[tokio::test]
async fn свой_объём_держится_пока_тариф_тот_же() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.subs = vec![sub(1, "t1", "-|f"), sub(2, "t1", "-|f")];
    import(&env, &old.bytes(), Some(admin)).await;
    forget(&env).await;
    run(&env, "UPDATE subscriptions SET own_traffic = true").await;
    old.subs = vec![sub(1, "t1", "-|t"), sub(2, "t2", "-|f")];
    ticked(&env, &old, admin).await;
    assert_eq!(seen(&env, "u1").await, state("Стандарт", true, 30, 0));
    assert_eq!(seen(&env, "u2").await.tariff, "Премиум");
    for (sub, own) in [("u1", 1), ("u2", 0)] {
        let id = new_id(&env, "subscription", sub).await;
        let sql = format!("SELECT count(*) FROM subscriptions WHERE id = {id} AND own_traffic");
        assert_eq!(scalar(&env.services, &sql).await, own, "{sub}");
    }
}

#[tokio::test]
async fn ручное_изменение_заменяется_и_названо() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.subs = vec![sub(1, "t1", "-|t"), sub(2, "t1", "-|f")];
    import(&env, &old.bytes(), Some(admin)).await;
    forget(&env).await;
    let premium = new_id(&env, "tariff", "t2").await;
    run(
        &env,
        &format!(
            "UPDATE subscriptions SET tariff_id = {premium}, device_limit = 9, autorenew_enabled = NOT autorenew_enabled"
        ),
    )
    .await;
    let before = renewing(&env).await;
    let (preview, _) = ticked(&env, &old, admin).await;
    let plan = plan(&preview);
    assert_eq!((plan.count, plan.starts, plan.stops), (2, 1, 1));
    let after = before + plan.starts as i64 - plan.stops as i64;
    assert_eq!(renewing(&env).await, after);
    let first = seen(&env, "u1").await;
    assert_eq!(first, state("Стандарт", true, 30, 0));
    assert!(!seen(&env, "u2").await.renews);
    let text = refreshed(&issues(&env).await, "u1").to_string();
    for part in [
        "«Премиум» → «Стандарт»",
        "всего 9 → доп. 0",
        "выключено → на",
    ] {
        assert!(text.contains(part), "{text}");
    }
}

#[tokio::test]
async fn оплаченные_чужие_и_найденные_впервые_не_меняются() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.subs = (1..=4).map(|n| sub(n, "t1", "-|t")).collect();
    import(&env, &old.bytes(), Some(admin)).await;
    forget(&env).await;
    run(
        &env,
        "DELETE FROM legacy_ids WHERE entity = 'stealthnet:subscription' AND old_id = 'u3'",
    )
    .await;
    pay(&env, "u1").await;
    old.subs = (1..=4).map(|n| sub(n, "t2", "-|f")).collect();
    old.subs[1] = sub(2, "t2", "-|f").replace("|k2|", "|k5|");
    let (preview, _) = ticked(&env, &old, admin).await;
    let first = plan(&preview);
    assert_eq!((first.count, first.starts, first.stops), (1, 0, 1));
    assert_eq!(count(&preview.skipped, "subscription_differs"), 2);
    assert_eq!(count(&first.kept, "subscription_differs"), 1);
    assert_eq!(count(&first.taken, "subscription_differs"), 1);
    assert_eq!(count(&first.taken, "subscription_owner"), 1);
    for sub in ["u1", "u2", "u3"] {
        assert_eq!(
            seen(&env, sub).await,
            state("Стандарт", true, 30, 0),
            "{sub}"
        );
    }
    assert_eq!(seen(&env, "u4").await.tariff, "Премиум");
    let report = issues(&env).await;
    assert_eq!(told(&report, REFRESHED).len(), 1);
    assert!(line(&report, "subscription_owner", "u2").is_some());
    assert!(line(&report, "subscription_differs", "u3").is_some());
    rerun(&env, &old, admin, true).await;
    assert_eq!(
        seen(&env, "u3").await.tariff,
        "Стандарт",
        "найденная в этом же переносе"
    );
    let (preview, _) = ticked(&env, &old, admin).await;
    assert_eq!(plan(&preview).count, 1);
    assert_eq!(seen(&env, "u3").await.tariff, "Премиум");
    assert_eq!(seen(&env, "u1").await.tariff, "Стандарт");
}

#[tokio::test]
async fn вариант_под_вопросом_и_удалённый_тариф_идут_по_обычным_правилам() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = Old {
        clients: (1..=3).map(client).collect(),
        subs: vec![
            sub(1, "t1", "-|f"),
            sub(2, "t2", "-|f"),
            sub(3, "t1", "-|t"),
        ],
        ..Old::default()
    };
    old.tariffs.push(
        old.tariffs[1]
            .replace("t2|", "t3|")
            .replace("Премиум", "Старый"),
    );
    old.prices.push("r30|t3|30|200|0".into());
    import(&env, &old.bytes(), Some(admin)).await;
    forget(&env).await;
    let third = TariffId(new_id(&env, "tariff", "t3").await);
    env.services.tariffs().delete(third, admin).await.unwrap();
    old.payments = (1..=2)
        .map(|n| format!("b{n}|k{n}|400|rub|PAID|yookassa|t1|p30|-|u{n}|-|{}", at(9)))
        .collect();
    old.subs[1] = sub(2, "t1", "-|f");
    old.subs[2] = sub(3, "t3", "-|t");
    place(&env, 1, 130);
    place(&env, 2, 130);
    let was = tariff_of(&env, "u1").await;
    let (preview, _) = ticked(&env, &old, admin).await;
    let plan = plan(&preview);
    assert_eq!((plan.count, plan.starts, plan.stops), (2, 0, 1));
    assert_eq!(count(&plan.taken, "variant_unclear"), 2);
    assert_eq!(count(&plan.taken, "tariff_deleted"), 1);
    assert_eq!(count(&plan.kept, "tariff_deleted"), 0);
    let report = issues(&env).await;
    assert_eq!(tariff_of(&env, "u1").await, was);
    assert!(line(&report, "variant_unclear", "u1").is_some());
    assert_eq!(tariff_of(&env, "u2").await, "Стандарт · 300 ГБ");
    assert!(refreshed(&report, "u2").contains("Тариф «Стандарт · 300 ГБ»"));
    assert_eq!(tariff_of(&env, "u3").await, "Старый");
    assert!(!seen(&env, "u3").await.renews);
    let third = refreshed(&report, "u3");
    assert!(third.contains("вы здесь удалили"), "{third}");
}

#[tokio::test]
async fn старая_и_неполная_копии_галочки_не_показывают_и_не_слушают() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.client_columns = format!(
        "{CLIENT}|remnawave_uuid|current_tariff_id|auto_renew_enabled|auto_renew_tariff_id"
    );
    old.clients = vec![format!("{}|501|t2|f|-", client(1))];
    old.subs = vec![sub(1, "t1", "-|t")];
    import(&env, &old.bytes(), Some(admin)).await;
    run(
        &env,
        "UPDATE legacy_ids SET data = data - 'put' WHERE entity = 'stealthnet:subscription'",
    )
    .await;
    let text = String::from_utf8(old.bytes()).unwrap();
    let start = text.find("COPY public.subscriptions").unwrap();
    let end = start + text[start..].find("\\.\n").unwrap() + 3;
    let bare = format!("{}{}", &text[..start], &text[end..]);
    let (preview, _) = import_with(&env, bare.as_bytes(), Some(admin), TICKED).await;
    assert_eq!(preview.refresh, None);
    assert_eq!(seen(&env, "u1").await, state("Стандарт", true, 30, 0));

    run(
        &env,
        "UPDATE legacy_ids SET data = (data - 'put') || '{\"copy\": \"2027-01-01T00:00:00Z\"}' \
         WHERE entity = 'stealthnet:subscription'",
    )
    .await;
    old.subs = vec![sub(1, "t2", "-|f")];
    old.payments = vec![format!(
        "a1|k1|300|rub|PAID|yookassa|t2|q30|-|u1|-|{}",
        at(5)
    )];
    let (preview, _) = ticked(&env, &old, admin).await;
    assert_eq!(count(&preview.skipped, "copy_older"), 1);
    assert_eq!(preview.refresh, None);
    assert_eq!(seen(&env, "u1").await, state("Стандарт", true, 30, 0));
}

#[tokio::test]
async fn прерванный_перенос_продолжается_с_галочкой_и_без_неё() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.subs = (1..=4).map(|n| sub(n, "t1", "-|f")).collect();
    import(&env, &old.bytes(), Some(admin)).await;
    forget(&env).await;
    old.subs = (1..=4).map(|n| sub(n, "t2", "-|t")).collect();
    let (preview, _) = ticked(&env, &old, admin).await;
    assert_eq!(plan(&preview).count, 4);
    let standard = new_id(&env, "tariff", "t1").await;
    let undo = |n: usize| {
        [
            format!(
                "UPDATE subscriptions SET tariff_id = {standard}, autorenew_enabled = false WHERE remna_user_id = 50{n}"
            ),
            format!(
                "UPDATE legacy_ids SET data = data - 'put' WHERE entity = 'stealthnet:subscription' AND old_id = 'u{n}'"
            ),
            format!("DELETE FROM import_issues WHERE old_id = 'u{n}' AND stage = 'apply'"),
        ]
    };
    for n in [3, 4] {
        for sql in undo(n) {
            run(&env, &sql).await;
        }
    }
    rerun(&env, &old, admin, false).await;
    let report = issues(&env).await;
    assert_eq!(told(&report, REFRESHED).len(), 2, "{report:?}");
    assert_eq!(told(&report, "subscription_differs").len(), 2, "{report:?}");
    assert_eq!(seen(&env, "u1").await.tariff, "Премиум");
    assert_eq!(seen(&env, "u3").await.tariff, "Стандарт");
    for _ in 0..2 {
        rerun(&env, &old, admin, true).await;
        let report = issues(&env).await;
        assert_eq!(told(&report, REFRESHED).len(), 4, "{report:?}");
        assert!(told(&report, "subscription_differs").is_empty());
        assert_eq!(seen(&env, "u3").await.tariff, "Премиум");
    }
}

#[tokio::test]
async fn запрет_тарифа_назван_в_строке_обновлённой_подписки() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    let closed = "k1|CLIENT|0|1001|f|-|f|[\"t2\"]|-";
    old.clients = vec![closed.into(), client(2).replace("|-|-", "|[\"t1\"]|-")];
    old.subs = vec![sub(1, "t1", "-|t"), sub(2, "t1", "-|t")];
    import(&env, &old.bytes(), Some(admin)).await;
    forget(&env).await;
    old.subs = vec![
        sub(1, "t2", "-|t"),
        format!("u2|k2|502|0|t1|-|1|50|-|t|-|-|-|{END}"),
    ];
    let (preview, _) = import(&env, &old.bytes(), Some(admin)).await;
    let first = plan(&preview);
    assert_eq!(count(&first.kept, "autorenew_blocked"), 1);
    assert_eq!(count(&first.taken, "autorenew_blocked"), 2);
    assert!(line(&issues(&env).await, "autorenew_blocked", "u2").is_some());
    ticked(&env, &old, admin).await;
    let report = issues(&env).await;
    for sub in ["u1", "u2"] {
        assert!(refreshed(&report, sub).contains("тариф клиенту запрещён"));
    }
    assert!(told(&report, "autorenew_blocked").is_empty(), "{report:?}");
}

#[tokio::test]
async fn снятые_с_продажи_варианты_с_подписками_названы_пока_их_не_включат() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = Old {
        options: vec![format!("o50|t1|50 ГБ|{}|0", gb(50))],
        clients: (1..=3).map(client).collect(),
        subs: (1..=3).map(|n| sub(n, "t1", "-|f")).collect(),
        ..Old::default()
    };
    import(&env, &old.bytes(), Some(admin)).await;
    let view = || async { env.services.legacy().view().await.unwrap().off_sale };
    assert!(view().await.is_empty());
    forget(&env).await;
    old.options = mode_options("t1");
    old.payments = (1..=2)
        .map(|n| {
            format!(
                "a{n}|k{n}|220|rub|PAID|yookassa|t1|p30|t1o100|u{n}|-|{}",
                at(9)
            )
        })
        .collect();
    old.options.remove(2);
    let (preview, _) = import(&env, &old.bytes(), Some(admin)).await;
    let first = plan(&preview);
    assert_eq!((first.count, first.unsold), (2, 2));
    assert!(view().await.is_empty(), "на варианте пока никого");
    let (preview, _) = ticked(&env, &old, admin).await;
    assert_eq!(plan(&preview).unsold, 2);
    let off = view().await;
    assert_eq!(off.len(), 1);
    assert_eq!(off[0].name, "Стандарт · 100 ГБ");
    assert_eq!(off[0].subscriptions, 2);
    old.clients.push(client(4));
    old.subs.push(sub(4, "t1", "-|f"));
    old.payments.push(format!(
        "a4|k4|220|rub|PAID|yookassa|t1|p30|t1o100|u4|-|{}",
        at(9)
    ));
    run(&env, "DELETE FROM import_issues").await;
    import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(view().await[0].subscriptions, 3);
    run(&env, "UPDATE tariffs SET on_sale = true").await;
    assert!(view().await.is_empty());
}

#[tokio::test]
async fn мастер_слушает_галочку_только_когда_она_показана() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = plain();
    old.subs = vec![sub(1, "t1", "-|t")];
    let legacy = || env.services.legacy();
    let dir =
        std::env::temp_dir().join(format!("sn-import-test-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    for (n, want) in [(0, false), (1, true)] {
        if n == 1 {
            forget(&env).await;
            old.subs = vec![sub(1, "t2", "-|f")];
            env.services.set_remna(Some(env.remna.clone()));
        }
        let path = dir.join(format!("{n}.upload"));
        std::fs::write(&path, old.bytes()).unwrap();
        let run = legacy()
            .uploaded(
                super::model::Source::Stealthnet,
                "копия",
                1,
                &path,
                Some(admin),
            )
            .await
            .unwrap();
        assert!(!run.options.refresh_subscriptions);
        let ready = wait(&env.services, run.id, &[RunState::Ready, RunState::Failed]).await;
        assert_eq!(ready.preview.unwrap().refresh.is_some(), want);
        legacy()
            .start_with(run.id, Some(admin), TICKED)
            .await
            .unwrap();
        let done = wait(&env.services, run.id, &[RunState::Done, RunState::Failed]).await;
        assert_eq!(done.state, RunState::Done, "{:?}", done.error);
        assert_eq!(done.options.refresh_subscriptions, want);
        let report = issues(&env).await;
        let worth = report.iter().filter(|i| i.code != REFRESHED).count();
        assert_eq!(done.issues, worth as i64);
        assert_eq!(told(&report, REFRESHED).len(), usize::from(want));
    }
    assert_eq!(seen(&env, "u1").await.tariff, "Премиум");
    std::fs::remove_dir_all(&dir).unwrap();
}
