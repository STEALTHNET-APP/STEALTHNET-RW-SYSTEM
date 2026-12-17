use super::*;
use sn_domain::module::ModuleId;
use sn_modules::ModuleConfig;
use sn_modules::catalog::server_finance::Endpoints;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const BASE: &str = "/api/admin/m/server_finance";

async fn finance_http() -> Option<Http> {
    let db = test_store().await?;
    let clock = Arc::new(FixedClock::new(start()));
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::new(sn_modules::catalog::all()).unwrap()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: clock.clone(),
        env: EnvFallbacks::default(),
    });
    services.reload().await.unwrap();
    let remna = Arc::new(FakeRemnawave::new());
    services.set_remna(Some(remna.clone()));
    services.set_finance_endpoints(Endpoints::local("http://127.0.0.1:9"));
    Some(Http {
        db,
        state: AppState::new(ServerConfig::default(), services),
        clock,
        remna,
    })
}

async fn switch(h: &Http, owner: &str, module: &str, enabled: bool) {
    let (status, body) = h
        .write(
            Method::PATCH,
            &format!("/api/admin/modules/{module}"),
            owner,
            json!({ "enabled": enabled }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn finance_on(h: &Http, owner: &str) {
    h.services()
        .modules()
        .set_config(
            h.services().store(),
            ModuleId::ServerFinance,
            ModuleConfig::from_value(&json!({ "rates": "manual" })),
            None,
        )
        .await
        .unwrap();
    switch(h, owner, "server_finance", true).await;
}

fn utc(y: i32, m: u32, d: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, 12, 0, 0).unwrap()
}

fn when(value: &Value) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value.as_str().unwrap())
        .unwrap()
        .with_timezone(&Utc)
}

async fn provider(h: &Http, owner: &str, name: &str) -> String {
    let (status, body) = h
        .write(
            Method::POST,
            "/api/admin/infra/providers",
            owner,
            json!({ "name": name, "login_url": "https://example.com/login" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["uuid"].as_str().unwrap().to_string()
}

async fn billed_node(h: &Http, owner: &str, name: &str, due: DateTime<Utc>) -> (String, String) {
    let profile = Uuid::from_u128(40);
    let inbound = Uuid::from_u128(41);
    h.remna
        .set_config_profiles(vec![sn_remnawave::ConfigProfile {
            uuid: profile,
            name: "Основной профиль".into(),
            view_position: 0,
            inbounds: vec![sn_remnawave::Inbound {
                uuid: inbound,
                profile_uuid: Some(profile),
                tag: "VLESS_REALITY".into(),
                kind: "vless".into(),
                network: Some("tcp".into()),
                security: Some("reality".into()),
                port: Some(443),
            }],
            nodes: Vec::new(),
        }]);
    let provider_uuid = provider(h, owner, "Hetzner").await;
    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/infra/nodes",
            owner,
            json!({ "name": name, "address": "203.0.113.30", "country_code": "DE", "profile_uuid": profile,
                    "inbounds": [inbound], "provider_uuid": provider_uuid, "next_billing_at": due.to_rfc3339() }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let node = created["node"]["uuid"].as_str().unwrap().to_string();
    let (status, view) = h.get("/api/admin/infra/billing/view", owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let billing = view["rows"][0]["uuid"].as_str().unwrap().to_string();
    (node, billing)
}

async fn next_billing(h: &Http, owner: &str) -> DateTime<Utc> {
    let (status, view) = h.get("/api/admin/infra/billing/view", owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    when(&view["rows"][0]["next_billing_at"])
}

async fn economy(h: &Http, owner: &str, period: &str) -> Value {
    let path = format!("/api/admin/m/analytics/tab/economy{period}");
    for _ in 0..100 {
        let (status, body) = h.get(&path, owner).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        if body["preparing"] == false {
            return body;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("экономика так и не посчиталась");
}

fn metric_keys(body: &Value) -> Vec<String> {
    body["groups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|g| g["metrics"].as_array().unwrap().iter())
        .map(|m| m["key"].as_str().unwrap().to_string())
        .collect()
}

fn metric<'a>(body: &'a Value, key: &str) -> &'a Value {
    body["groups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|g| g["metrics"].as_array().unwrap().iter())
        .find(|m| m["key"] == key)
        .unwrap_or_else(|| panic!("нет показателя {key}"))
}

fn margin_labels(body: &Value) -> Vec<String> {
    metric(body, "margin")["detail"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["label"].as_str().unwrap().to_string())
        .collect()
}

async fn alert_kinds(h: &Http, owner: &str) -> Vec<(String, bool, String)> {
    let (status, view) = h.get("/api/admin/alerts", owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    view["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| {
            (
                k["kind"].as_str().unwrap().to_string(),
                k["on"].as_bool().unwrap(),
                k["default_topic"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

#[tokio::test]
async fn оплату_задают_у_ноды_которую_добавили_без_неё() {
    let Some(h) = finance_http().await else {
        return;
    };
    let owner = h.owner().await;
    let provider_uuid = provider(&h, &owner, "Hetzner").await;
    let node = Uuid::from_u128(77);
    h.remna
        .set_node_details(vec![sn_remnawave::NodeDetails::from(
            sn_remnawave::fake::sample_node(node, "NL-1", "NL"),
        )]);
    let (status, view) = h.get("/api/admin/infra/billing/view", &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert!(view["rows"].as_array().unwrap().is_empty());
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/infra/nodes/{node}"),
            &owner,
            json!({ "name": "NL-1", "address": "198.51.100.7", "country_code": "NL", "city": null,
                    "billing": { "uuid": null, "provider_uuid": provider_uuid, "next_billing_at": utc(2027, 2, 3).to_rfc3339() } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["provider"]["name"], "Hetzner");
    assert_eq!(next_billing(&h, &owner).await, utc(2027, 2, 3));
    let (status, nodes) = h.get("/api/admin/infra/nodes", &owner).await;
    assert_eq!(status, StatusCode::OK, "{nodes}");
    assert_eq!(
        nodes["nodes"][0]["billing"]["provider_uuid"],
        provider_uuid.as_str()
    );
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/infra/nodes/{node}"),
            &owner,
            json!({ "name": "NL-1", "address": "198.51.100.7", "country_code": "NL", "city": null }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["provider"]["name"], "Hetzner");
    assert_eq!(next_billing(&h, &owner).await, utc(2027, 2, 3));
    h.db.cleanup().await;
}

#[tokio::test]
async fn без_модуля_оплата_серверов_уведомления_и_экономика_как_раньше() {
    let Some(h) = finance_http().await else {
        return;
    };
    let owner = h.owner().await;
    let (node, billing) = billed_node(&h, &owner, "DE-1", utc(2027, 1, 31)).await;
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/infra/prices/{node}"),
            &owner,
            json!({ "amount_minor": 3_900 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h.get(&format!("{BASE}/view"), &owner).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "module.disabled");
    let (status, body) = h
        .write(
            Method::POST,
            &format!("{BASE}/nodes/{billing}/paid"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(h.remna.billing_records().is_empty());

    let (status, body) = h
        .write(
            Method::POST,
            &format!("/api/admin/infra/billing/{billing}/paid"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(next_billing(&h, &owner).await, utc(2027, 2, 28));
    let records = h.remna.billing_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].amount.0, 3_900);

    let kinds_off = alert_kinds(&h, &owner).await;
    assert!(!kinds_off.iter().any(|k| k.0 == "server_payments"));

    switch(&h, &owner, "analytics", true).await;
    let before = economy(&h, &owner, "").await;
    assert_eq!(
        metric_keys(&before),
        [
            "hosting",
            "cost_client",
            "cost_tb",
            "margin",
            "profit_months",
            "online",
            "node_traffic",
            "node_clients",
            "downtime"
        ]
    );
    assert!(!margin_labels(&before).contains(&"Прочие расходы".to_string()));
    let mut conn = h.services().store().conn().await.unwrap();
    let tables: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM server_finance_terms) + (SELECT count(*) FROM server_finance_expenses) \
         + (SELECT count(*) FROM server_finance_accounts) + (SELECT count(*) FROM server_finance_rates) \
         + (SELECT count(*) FROM server_finance_notices)",
    )
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(tables, 0);
    drop(conn);

    finance_on(&h, &owner).await;
    let kinds = alert_kinds(&h, &owner).await;
    assert_eq!(kinds.len(), kinds_off.len() + 1);
    assert!(kinds.contains(&(
        "server_payments".to_string(),
        false,
        "Оплата серверов".to_string()
    )));
    let after = economy(&h, &owner, "").await;
    assert_eq!(
        metric_keys(&after),
        [
            "hosting",
            "other_costs",
            "cost_client",
            "cost_tb",
            "margin",
            "profit_months",
            "online",
            "node_traffic",
            "node_clients",
            "downtime",
            "node_costs"
        ]
    );
    assert_eq!(metric(&after, "other_costs")["value"], 0.0);
    assert!(margin_labels(&after).contains(&"Прочие расходы".to_string()));
    let rows = metric(&after, "node_costs")["detail"]["rows"].clone();
    assert_eq!(rows[0]["label"], "DE-1");
    assert_eq!(rows[0]["sub"], "Hetzner · $39 в месяц");
    h.db.cleanup().await;
}

#[tokio::test]
async fn оплачено_на_заглушке_remnawave_пишет_запись_и_сдвигает_дату_ровно_на_период() {
    let Some(h) = finance_http().await else {
        return;
    };
    let owner = h.owner().await;
    finance_on(&h, &owner).await;
    let (_, billing) = billed_node(&h, &owner, "DE-1", utc(2027, 1, 31)).await;
    for bad in [
        json!({ "months": 0, "amount_minor": 100 }),
        json!({ "months": 37, "amount_minor": 100 }),
        json!({ "months": 3, "amount_minor": -5 }),
    ] {
        let (status, body) = h
            .write(
                Method::PUT,
                &format!("{BASE}/nodes/{billing}/term"),
                &owner,
                bad,
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    let (status, term) = h
        .write(
            Method::PUT,
            &format!("{BASE}/nodes/{billing}/term"),
            &owner,
            json!({ "months": 3, "amount_minor": 11_700 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{term}");
    assert_eq!(term["months"], 3);
    assert_eq!(term["amount_minor"], 11_700);
    assert_eq!(term["monthly_minor"], 3_900);
    assert_eq!(when(&term["next_after"]), utc(2027, 4, 30));
    let (_, core) = h.get("/api/admin/infra/billing/view", &owner).await;
    assert_eq!(core["rows"][0]["price"]["minor"], 3_900);

    let (status, paid) = h
        .write(
            Method::POST,
            &format!("{BASE}/nodes/{billing}/paid"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{paid}");
    assert_eq!(when(&paid["next_billing_at"]), utc(2027, 4, 30));
    assert_eq!(next_billing(&h, &owner).await, utc(2027, 4, 30));
    let records = h.remna.billing_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].amount.0, 11_700);
    assert_eq!(records[0].billed_at, start());

    let (status, paid) = h
        .write(
            Method::POST,
            &format!("{BASE}/nodes/{billing}/paid"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{paid}");
    assert_eq!(next_billing(&h, &owner).await, utc(2027, 7, 31));

    let (status, skipped) = h
        .write(
            Method::POST,
            &format!("{BASE}/nodes/{billing}/skip"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{skipped}");
    assert_eq!(next_billing(&h, &owner).await, utc(2027, 10, 31));
    assert_eq!(h.remna.billing_records().len(), 2);

    let (status, paid) = h
        .write(
            Method::POST,
            &format!("{BASE}/nodes/{billing}/paid"),
            &owner,
            json!({ "amount_minor": 12_000 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{paid}");
    assert_eq!(next_billing(&h, &owner).await, utc(2028, 1, 31));
    let records = h.remna.billing_records();
    assert_eq!(records.len(), 3);
    assert!(records.iter().any(|r| r.amount.0 == 12_000));

    let (status, history) = h
        .get("/api/admin/infra/billing/history?start=0&size=10", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{history}");
    assert_eq!(history["total"], 3);
    assert_eq!(history["records"][0]["nodes"], json!(["DE-1"]));

    let missing = Uuid::from_u128(999);
    let (status, body) = h
        .write(
            Method::POST,
            &format!("{BASE}/nodes/{missing}/paid"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let (status, one) = h.get(&format!("{BASE}/nodes/{billing}"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{one}");
    assert_eq!(one["months"], 3);
    assert_eq!(one["amount_minor"], 11_700);
    assert_eq!(when(&one["next_after"]), utc(2028, 4, 30));
    let (status, view) = h.get(&format!("{BASE}/view"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["nodes"][0]["months"], 3);
    assert_eq!(view["nodes"][0]["amount_minor"], 11_700);
    assert_eq!(when(&view["nodes"][0]["next_after"]), utc(2028, 4, 30));

    let support = h.admin("support@example.com", AdminRole::Support).await;
    let (status, _) = h.get(&format!("{BASE}/view"), &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = h
        .write(
            Method::POST,
            &format!("{BASE}/nodes/{billing}/skip"),
            &support,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let mut conn = h.services().store().conn().await.unwrap();
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE action LIKE 'server_finance.%' OR action = 'infra.billing_paid' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(
        actions,
        [
            "server_finance.term_saved",
            "infra.billing_paid",
            "infra.billing_paid",
            "server_finance.node_skipped",
            "infra.billing_paid"
        ]
    );
    drop(conn);
    h.db.cleanup().await;
}

#[tokio::test]
async fn прочие_расходы_с_пересчётом_по_курсу_и_в_экономике() {
    let Some(h) = finance_http().await else {
        return;
    };
    let owner = h.owner().await;
    finance_on(&h, &owner).await;
    switch(&h, &owner, "analytics", true).await;
    let (status, rates) = h
        .write(
            Method::PUT,
            &format!("{BASE}/rates/usd"),
            &owner,
            json!({ "rub_micro": 82_800_000 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{rates}");
    assert_eq!(rates["rates"]["list"][0]["currency"], "USD");
    assert_eq!(rates["rates"]["list"][0]["manual"], true);
    assert_eq!(rates["rates"]["auto"], false);
    let (status, rates) = h
        .write(
            Method::PUT,
            &format!("{BASE}/rates/EUR"),
            &owner,
            json!({ "rub_micro": 89_800_000 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{rates}");
    assert_eq!(rates["rates"]["list"].as_array().unwrap().len(), 2);
    for bad in [
        json!({ "title": " ", "amount_minor": 100, "currency": "RUB" }),
        json!({ "title": "Домен", "amount_minor": 100, "currency": "RUB", "months": 0 }),
        json!({ "title": "Домен", "amount_minor": 100, "currency": "rub1" }),
        json!({ "title": "Домен", "amount_minor": 0, "currency": "RUB" }),
    ] {
        let (status, body) = h
            .write(Method::POST, &format!("{BASE}/expenses"), &owner, bad)
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    let (status, domain) = h
        .write(
            Method::POST,
            &format!("{BASE}/expenses"),
            &owner,
            json!({ "title": "Домен stealthnet.app", "payee": "Namecheap", "amount_minor": 1_290,
                    "currency": "eur", "months": 12, "due_on": "2026-11-20" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{domain}");
    assert_eq!(domain["currency"], "EUR");
    let domain_id = domain["id"].as_i64().unwrap();
    let (status, paid) = h
        .write(
            Method::POST,
            &format!("{BASE}/expenses/{domain_id}/paid"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{paid}");
    assert_eq!(paid["payment"]["panel_minor"], 1_399);
    assert_eq!(paid["payment"]["panel_currency"], "USD");
    assert_eq!(paid["payment"]["rate_micro"], 1_084_541);

    let (status, license) = h
        .write(
            Method::POST,
            &format!("{BASE}/expenses"),
            &owner,
            json!({ "title": "Лицензия", "amount_minor": 500_000, "currency": "RUB", "due_on": "2026-11-18" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{license}");
    let license_id = license["id"].as_i64().unwrap();
    let (status, body) = h
        .write(
            Method::POST,
            &format!("{BASE}/expenses/{license_id}/skip"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, paid) = h
        .write(
            Method::POST,
            &format!("{BASE}/expenses/{license_id}/paid"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{paid}");
    assert_eq!(paid["next_due_at"], Value::Null);

    let (status, spare) = h
        .write(
            Method::POST,
            &format!("{BASE}/expenses"),
            &owner,
            json!({ "title": "Резерв", "amount_minor": 1_000, "currency": "EUR", "months": 1 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{spare}");
    let spare_id = spare["id"].as_i64().unwrap();
    let (status, body) = h
        .write(
            Method::DELETE,
            &format!("{BASE}/expenses/{spare_id}"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, view) = h.get(&format!("{BASE}/view"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let expenses = view["expenses"].as_array().unwrap();
    assert_eq!(expenses.len(), 1);
    assert_eq!(expenses[0]["title"], "Домен stealthnet.app");
    assert_eq!(expenses[0]["due_on"], "2027-11-20");
    assert_eq!(expenses[0]["panel_minor"], 1_399);
    assert_eq!(view["payments_total"], 2);
    assert_eq!(view["spent_total_minor"], 1_399 + 6_039);
    assert_eq!(view["hosters"][0]["currency"], "EUR");
    assert_eq!(view["month"]["expenses_paid_minor"], 1_399 + 6_039);
    assert_eq!(view["month"]["expenses_paid_count"], 2);
    assert_eq!(view["month"]["expenses_minor"], 1_399 + 6_039);
    assert_eq!(view["month"]["expenses_count"], 2);
    assert_eq!(view["month"]["expenses_unconverted"], 0);
    assert_eq!(view["month"]["expenses_monthly_minor"], 1_399 / 12);
    assert_eq!(view["payments"][0]["title"], "Лицензия");
    assert_eq!(view["payments"][0]["panel_minor"], 6_039);

    let body = economy(&h, &owner, "?from=2026-11-01&to=2026-11-30").await;
    assert_eq!(metric(&body, "other_costs")["value"], 7_438.0);
    assert_eq!(
        metric(&body, "other_costs")["detail"]["rows"][0]["label"],
        "Лицензия"
    );
    let margin_rows = metric(&body, "margin")["detail"]["rows"]
        .as_array()
        .unwrap()
        .clone();
    let other = margin_rows
        .iter()
        .find(|r| r["label"] == "Прочие расходы")
        .unwrap();
    assert_eq!(other["cells"][0], -7_438.0);
    h.db.cleanup().await;
}

#[tokio::test]
async fn баланс_хостера_только_через_свою_заглушку_и_ключ_не_уходит_наружу() {
    let Some(h) = finance_http().await else {
        return;
    };
    let token = "tw-secret-token-31337";
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/timeweb/api/v1/account/finances"))
        .and(header("authorization", format!("Bearer {token}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"finances": {"balance": 812, "currency": "RUB", "hours_left": 10}}),
        ))
        .mount(&server)
        .await;
    h.services()
        .set_finance_endpoints(Endpoints::local(&server.uri()));
    let owner = h.owner().await;
    finance_on(&h, &owner).await;
    let provider_uuid = provider(&h, &owner, "Timeweb").await;
    let url = format!("{BASE}/accounts/{provider_uuid}");
    for bad in [
        json!({ "provider": "Timeweb", "hoster": "hetzner" }),
        json!({ "provider": "Timeweb", "hoster": "timeweb", "token": "two words" }),
        json!({ "provider": "Timeweb", "hoster": "timeweb", "threshold_minor": -1 }),
    ] {
        let (status, body) = h.write(Method::PUT, &url, &owner, bad).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    let (status, saved) = h
        .write(
            Method::PUT,
            &url,
            &owner,
            json!({ "provider": "Timeweb", "hoster": "timeweb", "token": token, "threshold_minor": 100_000 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(!saved.to_string().contains(token));
    assert_eq!(saved["has_key"], true);
    assert_eq!(saved["balance_minor"], 81_200);
    assert_eq!(saved["hours_left"], 10);
    assert_eq!(saved["low"], true);
    assert_eq!(saved["hoster_title"], "Timeweb Cloud");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);

    let (status, checked) = h
        .write(Method::POST, &format!("{url}/check"), &owner, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{checked}");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);

    let (status, view) = h.get(&format!("{BASE}/view"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert!(!view.to_string().contains(token));
    assert_eq!(view["accounts"][0]["has_key"], true);
    assert_eq!(view["accounts"][0]["provider"], "Timeweb");

    let key = format!("modules.server_finance.balance.{provider_uuid}");
    let mut conn = h.services().store().conn().await.unwrap();
    let sealed = conn.secrets().get(&key).await.unwrap().unwrap();
    assert!(!format!("{sealed:?}").contains(token));
    let journal: Vec<(String, String)> =
        sqlx::query_as("SELECT action, details::text FROM audit_log ORDER BY id")
            .fetch_all(conn.conn())
            .await
            .unwrap();
    assert!(journal.iter().all(|(_, d)| !d.contains(token)));
    let saved: Vec<&String> = journal
        .iter()
        .filter(|(a, _)| a.starts_with("server_finance."))
        .map(|(_, d)| d)
        .collect();
    assert_eq!(saved.len(), 1);
    assert!(saved[0].contains("\"key_changed\": true"));
    drop(conn);

    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/alerts",
            &owner,
            json!({ "routes": [{ "kind": "server_payments", "on": true, "topic": "Оплата серверов" }] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let alerts = h.services().alerts().collect().await.unwrap();
    let finance: Vec<&sn_services::alerts::Alert> = alerts
        .iter()
        .filter(|a| a.kind == sn_domain::alerts::AlertKind::ServerPayments)
        .collect();
    assert_eq!(finance.len(), 1, "{alerts:?}");
    assert!(finance[0].html.contains("Мало денег на счёте Timeweb"));
    assert!(finance[0].html.contains("Хватит примерно на 10 часов"));
    assert_eq!(finance[0].path, "/admin/infra/billing");
    assert!(!finance[0].html.contains(token));

    let (status, body) = h.write(Method::DELETE, &url, &owner, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut conn = h.services().store().conn().await.unwrap();
    assert!(conn.secrets().get(&key).await.unwrap().is_none());
    drop(conn);
    h.db.cleanup().await;
}

#[tokio::test]
async fn one_dash_сохраняется_и_напоминает_о_низком_балансе() {
    let Some(h) = finance_http().await else {
        return;
    };
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/onedash/api/balance"))
        .and(header("authorization", "Bearer od-test-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"type": true, "data": {"balance": 100, "currency": "RUB", "locale": "ru"}}),
        ))
        .mount(&server)
        .await;
    h.services()
        .set_finance_endpoints(Endpoints::local(&server.uri()));
    let owner = h.owner().await;
    finance_on(&h, &owner).await;
    let provider_uuid = provider(&h, &owner, "One Dash").await;
    let (status, saved) = h
        .write(
            Method::PUT,
            &format!("{BASE}/accounts/{provider_uuid}"),
            &owner,
            json!({ "provider": "One Dash", "hoster": "onedash", "token": "od-test-key", "threshold_minor": 50_000 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["balance_minor"], 10_000);
    assert_eq!(saved["hoster_title"], "One Dash");
    assert_eq!(saved["low"], true);
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/alerts",
            &owner,
            json!({ "routes": [{ "kind": "server_payments", "on": true, "topic": null }] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let alerts = h.services().alerts().collect().await.unwrap();
    let low: Vec<_> = alerts
        .iter()
        .filter(|a| a.html.contains("Мало денег на счёте One Dash"))
        .collect();
    assert_eq!(low.len(), 1, "{alerts:?}");
    h.db.cleanup().await;
}
