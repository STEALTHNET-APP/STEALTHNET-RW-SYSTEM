use super::runs::{self, Counts, IssueRow};
use super::tests::{Env, S1, S2, env_with, import, owner, scalar, squad, user};
use sn_domain::ids::{AdminId, ClientId, RemnaUserId, SubscriptionId, TariffId};
use sn_domain::renewal::{RenewalTraffic, TrafficAfterEnd};
use sn_domain::traffic::GIB;
use sn_modules::ModuleRegistry;
use sn_store::Db;

const START: &str =
    "--\n-- PostgreSQL database dump\n--\n-- Created at: 2026-11-17T09:00:00.000Z\n\n";
const TARIFF: &str = "id|category_id|name|price|duration_days|currency|internal_squad_uuids|traffic_limit_bytes|traffic_reset_mode|included_devices|max_extra_devices|price_per_extra_device|carry_over_when_expired|purchase_cooldown_days|locations|menu_emoji";
pub(super) const SUB: &str = "id|owner_id|remnawave_uuid|subscription_index|tariff_id|trial_id|extra_devices|extra_devices_monthly_price|custom_price|auto_renew_enabled|auto_renew_price_option_id|auto_renew_promo_code|banned_until|expire_at";
pub(super) const PAY: &str = "id|client_id|amount|currency|status|provider|tariff_id|tariff_price_option_id|tariff_traffic_option_id|subscription_id|metadata|created_at|paid_at";
pub(super) const CLIENT: &str = "id|role|balance|telegram_id|trial_used|personal_discount_percent|personal_discount_is_one_time|restricted_tariff_ids|tariff_restriction_reason";

pub(super) fn gb(n: u64) -> String {
    (n * GIB).to_string()
}

pub(super) fn table(name: &str, columns: &str, rows: &[String]) -> String {
    let mut out = format!(
        "COPY public.{name} ({}) FROM stdin;\n",
        columns.replace('|', ", ")
    );
    for row in rows {
        assert_eq!(
            row.split('|').count(),
            columns.split('|').count(),
            "{name}: {row}"
        );
        let cells: Vec<String> = row
            .split('|')
            .map(|cell| match cell {
                "-" => "\\N".into(),
                cell => cell.replace('\\', "\\\\").replace('\n', "\\n"),
            })
            .collect();
        out.push_str(&cells.join("\t"));
        out.push('\n');
    }
    out.push_str("\\.\n\n");
    out
}

pub(super) fn rows<const N: usize>(rows: [&str; N]) -> Vec<String> {
    rows.map(str::to_string).to_vec()
}

fn tariffs() -> Vec<String> {
    vec![
        format!(
            "t1|cat1|Стандарт|150|30|rub|{{{S1}}}|{}|carry_over|3|5|50|f|10|<b>Европа</b>: Нидерланды|🚀",
            gb(50)
        ),
        format!("t2|cat1|Премиум|300|30|rub|{{{S1}}}|-|no_reset|5|0|-|f|-|-|-"),
    ]
}

pub(super) struct Old {
    pub settings: Vec<String>,
    pub categories: Vec<String>,
    pub tariffs: Vec<String>,
    pub prices: Vec<String>,
    pub options: Vec<String>,
    pub client_columns: String,
    pub clients: Vec<String>,
    pub sub_columns: String,
    pub subs: Vec<String>,
    pub payments: Vec<String>,
    pub rest: String,
}

impl Default for Old {
    fn default() -> Self {
        Old {
            settings: rows(["s1|default_currency|rub"]),
            categories: rows(["cat1|VPN|0"]),
            tariffs: tariffs(),
            prices: rows(["p30|t1|30|150|0", "p90|t1|90|400|1", "q30|t2|30|300|0"]),
            client_columns: CLIENT.into(),
            sub_columns: SUB.into(),
            options: vec![
                format!("o50|t1|50 ГБ|{}|0", gb(50)),
                format!("o100|t1|100 ГБ|{}|70", gb(100)),
                format!("o300|t1|300 ГБ|{}|250", gb(300)),
            ],
            clients: rows(["k1|CLIENT|0|1001|f|-|f|-|-", "k2|CLIENT|0|1002|f|-|f|-|-"]),
            subs: Vec::new(),
            payments: Vec::new(),
            rest: String::new(),
        }
    }
}

impl Old {
    pub fn bytes(&self) -> Vec<u8> {
        let mut sql = START.to_string();
        sql += &table("system_settings", "id|key|value", &self.settings);
        sql += &table("tariff_categories", "id|name|sort_order", &self.categories);
        sql += &table("tariffs", TARIFF, &self.tariffs);
        sql += &table(
            "tariff_price_options",
            "id|tariff_id|duration_days|price|sort_order",
            &self.prices,
        );
        if !self.options.is_empty() {
            sql += &table(
                "tariff_traffic_options",
                "id|tariff_id|label|traffic_limit_bytes|price_delta",
                &self.options,
            );
        }
        sql += &table("clients", &self.client_columns, &self.clients);
        sql += &table("subscriptions", &self.sub_columns, &self.subs);
        sql += &table("payments", PAY, &self.payments);
        sql += &self.rest;
        sql += "--\n-- PostgreSQL database dump complete\n--\n";
        sql.into_bytes()
    }
}

pub(super) async fn ready() -> Option<(Env, AdminId)> {
    ready_with(ModuleRegistry::catalog_only()).await
}

pub(super) async fn ready_with(modules: ModuleRegistry) -> Option<(Env, AdminId)> {
    let env = env_with(modules).await?;
    env.remna.set_squads(vec![squad(S1, "NL"), squad(S2, "DE")]);
    for id in 1..=6 {
        env.remna.insert_user(user(
            500 + id,
            &format!("short{id}"),
            &format!("user_{id}"),
            Some(1000 + id),
            None,
        ));
    }
    let admin = owner(&env.services).await;
    Some((env, admin))
}

pub(super) fn held(env: &Env, id: i64, size: u64) {
    let mut user = env.remna.user(RemnaUserId(500 + id)).unwrap();
    user.traffic_limit_bytes = (size * GIB) as i64;
    env.remna.insert_user(user);
}

pub(super) async fn forget(env: &Env) {
    let mut conn = env.services.store().conn().await.unwrap();
    sqlx::query(
        "UPDATE legacy_ids SET data = data - 'put' - 'copy' - 'made' \
         WHERE entity = 'stealthnet:subscription'",
    )
    .execute(conn.conn())
    .await
    .unwrap();
}

pub(super) async fn new_id(env: &Env, kind: &str, old: &str) -> i64 {
    scalar(
        &env.services,
        &format!(
            "SELECT new_id FROM legacy_ids WHERE entity = 'stealthnet:{kind}' AND old_id = '{old}'"
        ),
    )
    .await
}

pub(super) async fn issues(env: &Env) -> Vec<IssueRow> {
    let run = scalar(&env.services, "SELECT max(id) FROM import_runs").await;
    let mut conn = env.services.store().conn().await.unwrap();
    runs::issues(&mut conn, run).await.unwrap()
}

pub(super) fn told<'a>(issues: &'a [IssueRow], code: &str) -> Vec<&'a str> {
    issues
        .iter()
        .filter(|i| i.code == code)
        .map(|i| i.details.as_str())
        .collect()
}

pub(super) async fn tariff_of(env: &Env, sub: &str) -> String {
    let id = new_id(env, "subscription", sub).await;
    let mut conn = env.services.store().conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT t.name FROM subscriptions s JOIN tariffs t ON t.id = s.tariff_id WHERE s.id = $1",
    )
    .bind(id)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

#[tokio::test]
async fn варианты_объёма_становятся_тарифами_а_подписки_попадают_на_свой() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    for (id, size) in [(1, 100), (2, 300), (4, 70), (5, 70)] {
        held(&env, id, size);
    }
    let old = Old {
        clients: (1..=6)
            .map(|n| format!("k{n}|CLIENT|0|{}|f|-|f|-|-", 1000 + n))
            .collect(),
        subs: rows([
            "u1|k1|501|0|t1|-|0|0|-|t|p30|-|-|2026-12-10 00:00:00",
            "u2|k2|502|0|t1|-|0|0|-|f|-|-|-|2026-12-10 00:00:00",
            "u3|k3|503|0|t1|-|0|0|-|f|-|-|-|2026-12-10 00:00:00",
            "u4|k4|504|0|t1|-|0|0|-|f|-|-|-|2026-12-10 00:00:00",
            "u5|k5|505|0|t1|-|0|0|-|f|-|-|-|2026-12-10 00:00:00",
        ]),
        payments: rows([
            "a1|k1|220|rub|PAID|yookassa|t1|p30|o100|u1|-|2026-10-01 10:00:00|2026-10-01 10:00:00",
            "a2|k1|220|rub|PAID|yookassa|t1|p30|-|-|{\"targetSubscriptionId\":\"u1\"}|2026-11-01 10:00:00|2026-11-01 10:00:00",
            "a3|k2|360|rub|PAID|yookassa|t1|p30|-|u2|{\"originalAmount\":400}|2026-11-01 10:00:00|2026-11-01 10:00:00",
            "a4|k3|150|rub|PAID|yookassa|t1|p30|-|-|-|2026-11-01 10:00:00|2026-11-01 10:00:00",
            "a5|k4|999|rub|PAID|yookassa|t1|p30|-|u4|-|2026-11-01 10:00:00|2026-11-01 10:00:00",
            "a6|k6|220|rub|PENDING|yookassa|t1|p30|o100|-|-|2026-11-17 09:50:00|-",
        ]),
        ..Old::default()
    };
    let (preview, outcome) = import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(preview.counts.tariffs, 4);
    assert_eq!(outcome.counts.tariffs, 4);
    let s = &env.services;
    let mut conn = s.store().conn().await.unwrap();
    let sold: Vec<(String, Option<i64>, i32, i64, bool)> = sqlx::query_as(
        "SELECT t.name, t.traffic_limit_bytes, p.days, p.price_rub_minor, t.on_sale FROM tariffs t \
         JOIN tariff_periods p ON p.tariff_id = t.id ORDER BY t.id, p.days",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    let want = |name: &str, limit: Option<u64>, days, price| {
        (
            name.to_string(),
            limit.map(|l| (l * GIB) as i64),
            days,
            price,
            true,
        )
    };
    assert_eq!(
        sold,
        [
            want("Стандарт · 50 ГБ", Some(50), 30, 15_000),
            want("Стандарт · 50 ГБ", Some(50), 90, 40_000),
            want("Стандарт · 100 ГБ", Some(100), 30, 22_000),
            want("Стандарт · 100 ГБ", Some(100), 90, 47_000),
            want("Стандарт · 300 ГБ", Some(300), 30, 40_000),
            want("Стандарт · 300 ГБ", Some(300), 90, 65_000),
            want("Премиум", None, 30, 30_000),
        ]
    );
    for (sub, tariff) in [
        ("u1", "Стандарт · 100 ГБ"),
        ("u2", "Стандарт · 300 ГБ"),
        ("u3", "Стандарт · 50 ГБ"),
        ("u4", "Стандарт · 50 ГБ"),
        ("u5", "Стандарт · 50 ГБ"),
    ] {
        assert_eq!(tariff_of(&env, sub).await, tariff, "{sub}");
    }
    let renew: i64 = sqlx::query_scalar(
        "SELECT p.tariff_id FROM subscriptions s JOIN tariff_periods p ON p.id = s.autorenew_period_id \
         WHERE s.id = $1 AND s.autorenew_enabled AND p.days = 30",
    )
    .bind(new_id(&env, "subscription", "u1").await)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(renew, new_id(&env, "tariff", "t1:o100").await);
    drop(conn);
    let report = issues(&env).await;
    let unclear: Vec<_> = report
        .iter()
        .filter(|i| i.code == "variant_unclear")
        .map(|i| i.old_id.clone().unwrap())
        .collect();
    assert_eq!(unclear, ["u4", "u5"], "{report:?}");
    assert!(
        told(&report, "tariff_note")[0].contains("«Стандарт · 100 ГБ», «Стандарт · 300 ГБ»"),
        "{report:?}"
    );

    let mut conn = s.store().conn().await.unwrap();
    sqlx::query("UPDATE subscriptions SET tariff_id = $1 WHERE id = $2")
        .bind(new_id(&env, "tariff", "t2").await)
        .bind(new_id(&env, "subscription", "u1").await)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    let (_, again) = import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(again.counts.tariffs, 0);
    assert_eq!(scalar(s, "SELECT count(*) FROM tariffs").await, 4);
    assert_eq!(scalar(s, "SELECT count(*) FROM subscriptions").await, 5);
    assert_eq!(tariff_of(&env, "u1").await, "Премиум");
    assert!(told(&issues(&env).await, "subscription_changed").is_empty());
}

#[tokio::test]
async fn к_перенесённому_раньше_тарифу_варианты_добавляются_снятыми_с_продажи() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = Old {
        options: Vec::new(),
        subs: rows(["u1|k1|501|0|t1|-|0|0|-|f|-|-|-|2026-12-10 00:00:00"]),
        payments: rows([
            "a1|k1|220|rub|PAID|yookassa|t1|p30|o100|u1|-|2026-10-01 10:00:00|2026-10-01 10:00:00",
        ]),
        ..Old::default()
    };
    import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(tariff_of(&env, "u1").await, "Стандарт");
    old.options = Old::default().options;
    forget(&env).await;
    import(&env, &old.bytes(), Some(admin)).await;
    let s = &env.services;
    assert_eq!(scalar(s, "SELECT count(*) FROM tariffs").await, 4);
    assert_eq!(
        scalar(s, "SELECT count(*) FROM tariffs WHERE on_sale").await,
        2
    );
    assert_eq!(tariff_of(&env, "u1").await, "Стандарт");
    let report = issues(&env).await;
    assert_eq!(told(&report, "variant_late").len(), 2, "{report:?}");
    assert!(
        told(&report, "subscription_differs")[0].contains("«Стандарт · 100 ГБ»"),
        "{report:?}"
    );
}

#[tokio::test]
async fn правила_продления_и_локации_переносятся_один_раз() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = Old {
        payments: rows([
            "a1|k1|300|rub|PAID|yookassa|t2|q30|-|-|-|2026-09-01 10:00:00|2026-09-01 10:00:00",
            "a2|k1|150|rub|PAID|yookassa|t1|p30|-|u1|-|2026-11-10 10:00:00|2026-11-10 10:00:00",
            "a3|k2|150|rub|PAID|yookassa|t1|p30|-|u2|-|2026-10-10 10:00:00|2026-10-10 10:00:00",
            "a4|k2|150|rub|PAID|yookassa|t1|p30|-|u2|-|2026-11-10 10:00:00|2026-11-10 10:00:00",
        ]),
        subs: rows([
            "u1|k1|501|0|t1|-|0|0|-|f|-|-|-|2026-12-10 00:00:00",
            "u2|k2|502|0|t1|-|0|0|-|f|-|-|-|2026-12-10 00:00:00",
        ]),
        ..Old::default()
    };
    old.tariffs.push(format!(
        "t3|cat1|Долгий|100|30|rub|{{{S1}}}|{}|carry_over|1|0|-|t|30|-|-",
        gb(10)
    ));
    import(&env, &old.bytes(), Some(admin)).await;
    let s = &env.services;
    let mut conn = s.store().conn().await.unwrap();
    for (old, after_end, pause) in [
        ("t1", TrafficAfterEnd::Burn, Some(10)),
        ("t1:o300", TrafficAfterEnd::Burn, Some(10)),
        ("t3", TrafficAfterEnd::Keep, None),
    ] {
        let id = TariffId(new_id(&env, "tariff", old).await);
        let rules = conn.tariffs().get(id).await.unwrap().renewal;
        assert_eq!(rules.traffic, RenewalTraffic::Transfer, "{old}");
        assert!(rules.from_other, "{old}");
        assert_eq!(
            (rules.after_end, rules.min_days),
            (after_end, pause),
            "{old}"
        );
    }
    let plain = TariffId(new_id(&env, "tariff", "t2").await);
    assert!(
        conn.tariffs()
            .get(plain)
            .await
            .unwrap()
            .renewal
            .is_default()
    );
    let base = TariffId(new_id(&env, "tariff", "t1").await);
    let texts = conn.settings().tariff_texts_of(base).await.unwrap();
    assert_eq!(texts.locations.ru, "<b>Европа</b>: Нидерланды");
    assert!(texts.bot.is_empty() && texts.site.is_empty());
    let kinds: Vec<String> = sqlx::query_scalar("SELECT kind FROM orders ORDER BY id")
        .fetch_all(conn.conn())
        .await
        .unwrap();
    assert_eq!(kinds, ["new", "new", "new", "renewal"]);
    conn.tariffs()
        .set_renewal(base, &Default::default())
        .await
        .unwrap();
    conn.settings()
        .set_tariff_texts(base, &Default::default(), None)
        .await
        .unwrap();
    drop(conn);
    let report = issues(&env).await;
    let notes = told(&report, "tariff_note").join("\n");
    assert!(
        notes.contains("«Долгий»: пауза между покупками") && notes.contains("значок тарифа"),
        "{notes}"
    );
    import(&env, &old.bytes(), Some(admin)).await;
    let mut conn = s.store().conn().await.unwrap();
    assert!(conn.tariffs().get(base).await.unwrap().renewal.is_default());
    assert!(
        conn.settings()
            .tariff_texts_of(base)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn копия_без_признака_сгорания_переносит_остаток_после_срока() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let old = String::from_utf8(Old::default().bytes())
        .unwrap()
        .replace("carry_over_when_expired", "carry_note");
    import(&env, old.as_bytes(), Some(admin)).await;
    let id = TariffId(new_id(&env, "tariff", "t1").await);
    let mut conn = env.services.store().conn().await.unwrap();
    let rules = conn.tariffs().get(id).await.unwrap().renewal;
    assert_eq!(rules.after_end, TrafficAfterEnd::Keep);
    assert_eq!(rules.traffic, RenewalTraffic::Transfer);
}

pub(super) fn trials() -> String {
    table(
        "trials",
        "id|name|tariff_id|duration_days|traffic_limit_bytes|enabled|sort_order|description",
        &[
            format!("r1|Знакомство|t1|3|{}|t|0|-", gb(5)),
            "r2|Без границ|t2|2|-|t|1|Подробности".into(),
            "r3|Старый|t2|5|-|f|2|-".into(),
        ],
    ) + &table(
        "client_trial_usages",
        "id|client_id|trial_id|activated_at",
        &rows(["w1|k1|r1|2026-10-05 10:00:00"]),
    )
}

#[tokio::test]
async fn варианты_пробного_и_взятые_переносятся_по_клиентам() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let old = Old {
        settings: rows([
            "s1|default_currency|rub",
            "s2|trial_days|7",
            "s3|trial_squad_uuid|11111111-1111-4111-8111-111111111111",
            "s4|multi_subscriptions_enabled|true",
        ]),
        clients: rows([
            "k1|CLIENT|0|1001|t|-|f|-|-",
            "k2|CLIENT|0|1002|t|-|f|-|-",
            "k3|CLIENT|0|1003|f|-|f|-|-",
        ]),
        subs: rows([
            "u1|k1|501|0|t1|r1|0|0|-|f|-|-|-|2026-12-10 00:00:00",
            "u3|k3|503|0|t2|-|0|0|-|f|-|-|-|2026-12-10 00:00:00",
        ]),
        rest: trials(),
        ..Old::default()
    };
    let (preview, outcome) = import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!((preview.counts.trials, outcome.counts.trials), (3, 3));
    let s = &env.services;
    let trial = s.settings_ops().trial();
    assert!(trial.enabled && trial.each_variant && trial.with_subscription);
    let shown: Vec<_> = trial
        .variants
        .iter()
        .map(|v| {
            (
                v.name.as_str(),
                v.enabled,
                v.days,
                v.traffic.limit_bytes,
                v.devices,
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("Знакомство", true, 3, Some(5 * GIB), 3),
            ("Без границ", true, 2, None, 5),
            ("Старый", false, 5, None, 5),
        ]
    );
    let claims = "SELECT count(*) FROM trial_variant_claims";
    assert_eq!(scalar(s, claims).await, 1);
    assert_eq!(
        scalar(
            s,
            &format!("{claims} WHERE kind = 'telegram' AND value = '1001' AND variant = 1 AND claimed_at = '2026-10-05 10:00:00+00'")
        )
        .await,
        1
    );
    assert_eq!(scalar(s, "SELECT count(*) FROM trial_claims").await, 1);
    assert_eq!(
        scalar(s, "SELECT count(*) FROM trial_claims WHERE value = '1002'").await,
        1
    );
    let report = issues(&env).await;
    assert!(told(&report, "trial_unknown")[0].contains("не записано какой: 1"));
    assert!(told(&report, "trial_note")[0].contains("описание"));
    assert!(told(&report, "trial_multi").is_empty(), "{report:?}");

    let mut changed = trial.clone();
    changed.variants[0].days = 9;
    s.settings_ops()
        .update_trial(&changed, admin)
        .await
        .unwrap();
    s.set_remna(Some(env.remna.clone()));
    import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(s.settings_ops().trial(), changed);
    assert_eq!(scalar(s, claims).await, 1);
    assert_eq!(scalar(s, "SELECT count(*) FROM trial_claims").await, 1);
}

#[tokio::test]
async fn настроенный_пробный_перенос_не_меняет_и_говорит_об_этом() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let s = &env.services;
    let own = sn_domain::settings::TrialSettings::single(
        true,
        4,
        vec![sn_domain::ids::SquadId(S2.parse().unwrap())],
        sn_domain::traffic::TrafficPolicy::UNLIMITED,
        2,
    );
    let own = s.settings_ops().update_trial(&own, admin).await.unwrap();
    s.set_remna(Some(env.remna.clone()));
    let old = Old {
        clients: rows(["k1|CLIENT|0|1001|t|-|f|-|-"]),
        rest: trials(),
        ..Old::default()
    };
    import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(s.settings_ops().trial(), own);
    assert_eq!(scalar(s, "SELECT count(*) FROM trial_claims").await, 1);
    let report = issues(&env).await;
    let kept = told(&report, "trial_kept");
    assert_eq!(kept.len(), 1, "{report:?}");
    assert!(kept[0].contains("«Знакомство», «Без границ», «Старый»"));
    assert_eq!(told(&report, "trial_multi").len(), 1);
}

#[tokio::test]
async fn скидки_и_запреты_клиентов_переносятся_и_не_возвращаются() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let mut old = Old {
        settings: rows([
            "s1|default_currency|rub",
            "s2|tariff_restriction_message|Тариф вам <b>недоступен</b>",
        ]),
        clients: rows([
            "k1|CLIENT|0|1001|f|25|f|[\"t1\",\"gone\"]|-",
            "k2|CLIENT|0|1002|f|95|t|[\"t2\"]|Своя причина",
            "k3|CLIENT|0|1003|f|0|f|-|-",
        ]),
        ..Old::default()
    };
    let (preview, outcome) = import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!((preview.counts.discounts, preview.counts.blocks), (2, 4));
    assert_eq!((outcome.counts.discounts, outcome.counts.blocks), (2, 4));
    let s = &env.services;
    let first = ClientId(new_id(&env, "client", "k1").await);
    let second = ClientId(new_id(&env, "client", "k2").await);
    let mut conn = s.store().conn().await.unwrap();
    let found: Vec<(i64, i16, bool, String)> = sqlx::query_as(
        "SELECT client_id, percent, once, source FROM client_discounts ORDER BY client_id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(
        found,
        [
            (first.0, 25, false, "import".to_string()),
            (second.0, 90, true, "import".to_string()),
        ]
    );
    let blocks = conn.client_tariff_blocks().list(first).await.unwrap();
    assert_eq!(blocks.len(), 3);
    assert!(
        blocks
            .iter()
            .all(|b| b.reason.as_deref() == Some("Тариф вам недоступен"))
    );
    let blocks = conn.client_tariff_blocks().list(second).await.unwrap();
    assert_eq!(blocks[0].reason.as_deref(), Some("Своя причина"));
    let premium = TariffId(new_id(&env, "tariff", "t2").await);
    conn.client_tariff_blocks()
        .remove(second, premium)
        .await
        .unwrap();
    sqlx::query("UPDATE client_discounts SET revoked_at = now() WHERE client_id = $1")
        .bind(first.0)
        .execute(conn.conn())
        .await
        .unwrap();
    let third = new_id(&env, "client", "k3").await;
    sqlx::query(
        "INSERT INTO client_discounts (client_id, percent, once, source) VALUES ($1, 5, false, 'admin')",
    )
    .bind(third)
    .execute(conn.conn())
    .await
    .unwrap();
    drop(conn);
    let report = issues(&env).await;
    assert!(told(&report, "client_discount")[0].contains("95 %"));
    assert!(told(&report, "tariff_block")[0].contains("gone"));

    old.clients = rows([
        "k1|CLIENT|0|1001|f|30|f|[\"t1\"]|-",
        "k2|CLIENT|0|1002|f|-|t|[\"t2\"]|Своя причина",
        "k3|CLIENT|0|1003|f|10|t|[\"t2\"]|-",
    ]);
    let (_, again) = import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(again.counts.discounts, 2);
    assert_eq!(scalar(s, "SELECT count(*) FROM client_discounts").await, 3);
    assert_eq!(
        scalar(
            s,
            "SELECT count(*) FROM client_discounts WHERE revoked_at IS NOT NULL"
        )
        .await,
        1
    );
    let mut conn = s.store().conn().await.unwrap();
    assert!(
        conn.client_tariff_blocks()
            .list(second)
            .await
            .unwrap()
            .is_empty()
    );
    drop(conn);
    assert_eq!(
        scalar(s, "SELECT count(*) FROM client_tariff_blocks").await,
        4
    );
    let report = issues(&env).await;
    let changed = told(&report, "discount_changed");
    assert_eq!(changed.len(), 2, "{report:?}");
    assert!(told(&report, "discount_kept")[0].contains("10 %"));
}

#[tokio::test]
async fn цена_устройств_переносится_за_одно_или_попадает_в_отчёт() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let old = Old {
        options: Vec::new(),
        clients: (1..=5)
            .map(|n| format!("k{n}|CLIENT|0|{}|f|-|f|-|-", 1000 + n))
            .collect(),
        subs: rows([
            "u1|k1|501|0|t1|-|2|60|-|f|-|-|-|2026-12-10 00:00:00",
            "u2|k2|502|0|t1|-|3|100|-|f|-|-|-|2026-12-10 00:00:00",
            "u3|k3|503|0|t1|-|2|100|-|f|-|-|-|2026-12-10 00:00:00",
            "u4|k4|504|0|t1|-|1|0|-|f|-|-|-|2026-12-10 00:00:00",
            "u5|k5|505|0|t1|-|0|0|111|t|p30|SKIDKA|2026-11-18 00:00:00|2026-12-10 00:00:00",
        ]),
        ..Old::default()
    };
    import(&env, &old.bytes(), Some(admin)).await;
    let s = &env.services;
    for (sub, price) in [
        ("u1", 3_000),
        ("u2", -1),
        ("u3", -1),
        ("u4", -1),
        ("u5", -1),
    ] {
        let id = new_id(&env, "subscription", sub).await;
        assert_eq!(
            scalar(
                s,
                &format!(
                    "SELECT COALESCE(device_price_minor, -1) FROM subscriptions WHERE id = {id}"
                )
            )
            .await,
            price,
            "{sub}"
        );
    }
    let report = issues(&env).await;
    assert_eq!(told(&report, "device_price").len(), 1, "{report:?}");
    assert!(told(&report, "device_price")[0].contains("за 3 шт."));
    for code in ["autorenew_promo", "abuse_ban"] {
        assert_eq!(told(&report, code).len(), 1, "{code}: {report:?}");
    }
    assert!(told(&report, "custom_price").is_empty(), "{report:?}");
    assert!(
        !report.iter().any(|i| i.details.contains("SKIDKA")),
        "значение промокода в отчёт не попадает"
    );
    let own = SubscriptionId(new_id(&env, "subscription", "u1").await);
    let tariff = TariffId(new_id(&env, "tariff", "t1").await);
    let mut conn = s.store().conn().await.unwrap();
    conn.subscriptions()
        .set_device_price(own, Some(tariff), None)
        .await
        .unwrap();
    drop(conn);
    import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(
        scalar(
            s,
            "SELECT count(*) FROM subscriptions WHERE device_price_minor IS NOT NULL"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn правила_лимитов_переносятся_выключенными_а_чужие_окна_попадают_в_отчёт() {
    let Some((env, admin)) =
        ready_with(ModuleRegistry::new(sn_modules::catalog::all()).unwrap()).await
    else {
        return;
    };
    let columns = "id|name|enabled|window_kind|window_value_hours|limit_bytes|action|ban_duration_kind|ban_duration_hours|message_text|scope_kind|scope_values|exclude_subscription_ids";
    let old = Old {
        subs: rows(["u1|k1|501|0|t1|-|0|0|-|f|-|-|-|2026-12-10 00:00:00"]),
        rest: table(
            "traffic_abuse_rules",
            columns,
            &[
                format!(
                    "l1|Сутки|t|day|24|{}|BAN|fixed|900|Прошло {{used}} из {{limit}} {{period}}|tariff|[\"t1\"]|[\"u1\"]",
                    gb(20)
                ),
                format!(
                    "l2|Неделя|f|custom|168|{}|WARN|until_window_end|-|{{tariff}} №{{sub_index}}: {{used}} {{period}}|all|-|-",
                    gb(200)
                ),
                format!("l3|Час|t|hour|1|{}|WARN|-|-|-|all|-|-", gb(5)),
                format!(
                    "l4|Сквад|t|day|24|{}|BAN|until_window_end|-|-|squad|[\"{S1}\"]|-",
                    gb(30)
                ),
            ],
        ),
        ..Old::default()
    };
    let (preview, outcome) = import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(
        (preview.counts.limit_rules, outcome.counts.limit_rules),
        (3, 3)
    );
    let s = &env.services;
    let mut conn = s.store().conn().await.unwrap();
    let found = sn_modules::catalog::limits::store::rules(&mut conn, false)
        .await
        .unwrap();
    assert!(found.iter().all(|r| !r.enabled && r.warn && !r.alert));
    let day = found
        .iter()
        .find(|r| r.note.as_deref() == Some("Из старой панели: Сутки"))
        .unwrap();
    assert_eq!(day.tariff_ids.len(), 3);
    assert_eq!(day.limit_bytes, 20 * GIB);
    assert_eq!(day.hold_hours, Some(720));
    assert_eq!(
        day.restriction,
        sn_modules::catalog::limits::Restriction::Disable
    );
    assert_eq!(
        day.message.as_deref(),
        Some("Прошло {used} из {limit} {per}")
    );
    let week = found
        .iter()
        .find(|r| r.note.as_deref() == Some("Из старой панели: Неделя"))
        .unwrap();
    assert_eq!(
        week.message.as_deref(),
        Some("{tariff} №{sub_index}: {used} {per}")
    );
    let skip = sn_modules::catalog::limits::skip::stored(&mut conn)
        .await
        .unwrap();
    let first = new_id(&env, "client", "k1").await;
    assert_eq!(
        skip.into_iter().collect::<Vec<_>>(),
        [first],
        "{:?}",
        issues(&env).await
    );
    sqlx::query("DELETE FROM traffic_limit_rules WHERE id = $1")
        .bind(day.id)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    let report = issues(&env).await;
    assert_eq!(told(&report, "limit_rule").len(), 3, "{report:?}");
    assert!(told(&report, "limit_rule_skipped")[0].contains("за час"));
    let (_, again) = import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(again.counts.limit_rules, 0);
}

#[tokio::test]
async fn рассылки_со_скидкой_и_минутами_переносятся_как_были() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let old = Old {
        rest: table(
            "promo_codes",
            "id|code|type|discount_percent|is_active|tariff_id",
            &rows(["c1|OSEN20|DISCOUNT|20|t|t1"]),
        ) + &table(
            "auto_broadcast_rules",
            "id|name|trigger_type|delay_days|channel|message|promo_code_id|personal_discount_percent|personal_discount_is_one_time|max_recipients|enabled",
            &rows([
                "b1|Минуты|subscription_ending_minutes|15|telegram|Скоро конец|-|-|t|-|t",
                "b2|Мало|subscription_ending_minutes|5|telegram|Скоро конец|-|-|t|-|t",
                "b3|Скидка|subscription_expired|3|telegram|Скидка {{DISCOUNT}} ждёт|-|15|f|-|t",
                "b4|Код|subscription_expired|3|telegram|Код {{PROMOCODE}}: {{DISCOUNT}} на {{TARIFF}}|c1|-|t|100|t",
                "b5|Новички|trial_not_connected|2|telegram|Попробуйте {{TARIFF}}|-|-|t|-|t",
                "b6|Тихие|inactive_with_subscription|2|telegram|Привет|-|-|t|-|t",
            ]),
        ) + &table(
            "broadcast_history",
            "id|status|cancel_requested|message|total_telegram|sent_telegram|failed_telegram|started_at",
            &rows([
                "h1|cancelled|t|<b>Новости</b> недели|100|40|1|2026-11-01 10:00:00",
                "h2|completed|f|Готово|10|10|0|2026-11-02 10:00:00",
            ]),
        ),
        ..Old::default()
    };
    let (preview, outcome) = import(&env, &old.bytes(), Some(admin)).await;
    assert_eq!(preview.counts.auto_rules, 5);
    assert_eq!(outcome.counts.auto_rules, 5, "{:?}", issues(&env).await);
    let s = &env.services;
    let mut conn = s.store().conn().await.unwrap();
    let found: Vec<(String, i32, String, String, bool)> = sqlx::query_as(
        "SELECT trigger, amount::int, unit, text, enabled FROM auto_broadcasts ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(
        found,
        [
            ("expiring", 15, "minutes", "Скоро конец"),
            ("expiring", 10, "minutes", "Скоро конец"),
            ("expired", 3, "days", "Скидка {discount} ждёт"),
            ("expired", 3, "days", "Код OSEN20: 20% на {tariff}"),
            ("no_subscription", 2, "days", "Попробуйте"),
        ]
        .map(|(trigger, amount, unit, text)| (
            trigger.to_string(),
            amount,
            unit.to_string(),
            text.to_string(),
            false
        ))
    );
    let ctx = s.module_context();
    let rules = sn_modules::catalog::broadcast::rules(&ctx).await.unwrap();
    let offers: Vec<_> = rules.iter().filter_map(|item| item.promo).collect();
    assert_eq!(offers.len(), 1);
    assert_eq!((offers[0].percent, offers[0].days), (15, 0));
    assert_eq!(offers[0].personal.map(|p| p.once), Some(false));
    let allowed: i32 =
        sqlx::query_scalar("SELECT cardinality(tariff_ids) FROM promo_codes WHERE code = 'OSEN20'")
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert_eq!(allowed, 3);
    drop(conn);
    let report = issues(&env).await;
    assert!(told(&report, "rule_skipped")[0].contains("«Тихие»"));
    assert_eq!(told(&report, "rule_skipped").len(), 1);
    assert!(
        told(&report, "rule_changed")
            .iter()
            .any(|t| t.contains("5 минут") && t.contains("за 10 минут"))
    );
    let stopped = told(&report, "broadcast_stopped");
    assert_eq!(stopped.len(), 1);
    assert!(stopped[0].contains("«Новости недели»") && stopped[0].contains("40 из 100"));
}

#[tokio::test]
async fn копия_без_новых_возможностей_переносится_как_раньше() {
    let Some((env, admin)) = ready().await else {
        return;
    };
    let old = Old {
        tariffs: vec![format!(
            "t1|cat1|Стандарт|150|30|rub|{{{S1}}}|{}|no_reset|3|5|50|f|-|-|-",
            gb(50)
        )],
        options: Vec::new(),
        subs: rows(["u1|k1|501|0|t1|-|2|100|-|f|-|-|-|2026-12-10 00:00:00"]),
        payments: rows([
            "a1|k1|150|rub|PAID|yookassa|t1|p30|-|u1|-|2026-10-01 10:00:00|2026-10-01 10:00:00",
        ]),
        ..Old::default()
    };
    let (preview, outcome) = import(&env, &old.bytes(), Some(admin)).await;
    let none = |c: &Counts| (c.trials, c.discounts, c.blocks, c.limit_rules);
    assert_eq!(none(&preview.counts), (0, 0, 0, 0));
    assert_eq!(none(&outcome.counts), (0, 0, 0, 0));
    let s = &env.services;
    for (sql, count) in [
        ("SELECT count(*) FROM tariffs", 1),
        ("SELECT count(*) FROM tariffs WHERE renewal IS NOT NULL", 0),
        ("SELECT count(*) FROM client_discounts", 0),
        ("SELECT count(*) FROM client_tariff_blocks", 0),
        ("SELECT count(*) FROM trial_variant_claims", 0),
        ("SELECT count(*) FROM trial_claims", 1),
        ("SELECT count(*) FROM traffic_limit_rules", 0),
        (
            "SELECT count(*) FROM subscriptions WHERE device_price_minor IS NOT NULL",
            0,
        ),
        (
            "SELECT count(*) FROM settings WHERE key = 'billing.trial' OR key LIKE 'tariff.texts%'",
            0,
        ),
    ] {
        assert_eq!(scalar(s, sql).await, count, "{sql}");
    }
    assert!(issues(&env).await.is_empty(), "{:?}", issues(&env).await);
}
