use super::*;
use sn_domain::client::Locale;
use sn_domain::module::ModuleId;
use sn_domain::money::{Amount, Money, PayCurrency};
use sn_domain::order::OrderStatus;
use sn_domain::payment::PaymentStatus;
use sn_domain::pricing::Quote;
use sn_store::NewClient;

async fn with_modules() -> Option<Http> {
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
    Some(Http {
        db,
        state: AppState::new(ServerConfig::default(), services),
        clock,
        remna,
    })
}

async fn paid(h: &Http, method: Option<&str>, amount: i64) {
    let mut conn = h.services().store().conn().await.unwrap();
    let client = conn
        .clients()
        .create(&NewClient {
            locale: Locale::Ru,
            registration_source: RegistrationSource::Bot,
            note: None,
        })
        .await
        .unwrap();
    let total = Money::new(amount, Currency::Rub);
    let order = conn
        .orders()
        .create(&NewOrder {
            client_id: client.id,
            subscription_id: None,
            kind: OrderKind::New,
            intent: PurchaseIntent::Trial,
            quote: Quote {
                currency: Currency::Rub,
                lines: Vec::new(),
                subtotal: total,
                discount: Money::zero(Currency::Rub),
                total,
                stars: None,
                days: 30,
                extra_devices: 0,
            },
            snapshot: None,
        })
        .await
        .unwrap();
    conn.orders()
        .transition(order.id, OrderStatus::Paid)
        .await
        .unwrap();
    let payment = conn
        .payments()
        .create(&NewPayment {
            order_id: order.id,
            client_id: client.id,
            provider: ProviderId::from(providers::YOOKASSA),
            till: Default::default(),
            method: None,
            amount: Amount::new(amount, PayCurrency::Rub),
            expires_at: None,
        })
        .await
        .unwrap();
    if let Some(code) = method {
        conn.payments()
            .set_pay_method(payment.id, code)
            .await
            .unwrap();
    }
    conn.payments()
        .transition(
            payment.id,
            PaymentStatus::Paid,
            Some(&format!("yk-{}", payment.id)),
            None,
        )
        .await
        .unwrap();
}

async fn ready_tab(h: &Http, path: &str, admin: &str) -> serde_json::Value {
    for _ in 0..100 {
        let (status, body) = h.get(path, admin).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        if body["preparing"] == false {
            return body;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("аналитика так и не посчиталась");
}

fn metric<'a>(body: &'a serde_json::Value, key: &str) -> &'a serde_json::Value {
    body["groups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|g| g["metrics"].as_array().unwrap().iter())
        .find(|m| m["key"] == key)
        .unwrap_or_else(|| panic!("нет показателя {key}"))
}

#[tokio::test]
async fn аналитика_видна_с_правом_деньги_и_называет_способы_как_оператор() {
    let Some(h) = with_modules().await else {
        return;
    };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let (status, body) = h.get("/api/admin/m/analytics/tab/money", &owner).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "module.disabled");
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/settings/core",
            &owner,
            json!({ "currency": "RUB" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/payments/providers/yookassa",
            &owner,
            json!({ "methods": [{ "code": "sbp", "title": "СБП в приложении" }, { "code": "bank_card" }] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/analytics",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    paid(&h, Some("sbp"), 50_000).await;
    paid(&h, Some("bank_card"), 30_000).await;
    paid(&h, None, 20_000).await;

    let (status, _) = h.get("/api/admin/m/analytics/tab/money", &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let body = ready_tab(&h, "/api/admin/m/analytics/tab/money", &owner).await;
    assert_eq!(body["currency"], "RUB");
    let revenue = metric(&body, "revenue");
    assert_eq!(revenue["value"], 100_000.0);
    let methods: Vec<(&str, f64)> = revenue["detail"]["breakdowns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["key"] == "method")
        .unwrap()["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["label"].as_str().unwrap(), r["value"].as_f64().unwrap()))
        .collect();
    assert_eq!(
        methods,
        [
            ("ЮKassa · СБП в приложении", 50_000.0),
            ("ЮKassa · Карта", 30_000.0),
            ("ЮKassa · Кнопка «Банковская карта»", 20_000.0)
        ]
    );
    let from = body["range"]["from"].as_str().unwrap().to_string();
    let to = body["range"]["to"].as_str().unwrap().to_string();
    let (status, list) = h
        .get(
            &format!("/api/admin/m/analytics/list?set=revenue&slice=method:yookassa/sbp&from={from}&to={to}"),
            &owner,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["total"], 1);
    assert_eq!(list["items"][0]["amount"], 50_000);
    let (status, options) = h.get("/api/admin/m/analytics/options", &owner).await;
    assert_eq!(status, StatusCode::OK, "{options}");
    assert_eq!(options["providers"][0]["value"], "yookassa");
    for tab in [
        "clients",
        "retention",
        "payments",
        "sources",
        "bots",
        "tariffs",
        "economy",
        "infra",
        "support",
    ] {
        let body = ready_tab(&h, &format!("/api/admin/m/analytics/tab/{tab}"), &owner).await;
        assert!(!body["groups"].as_array().unwrap().is_empty(), "{tab}");
    }
    let (status, body) = h
        .get(
            "/api/admin/m/analytics/tab/money?from=2026-05-10&to=2026-02-01",
            &owner,
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "analytics.period");
    let (status, body) = h.get("/api/admin/m/analytics/tab/nope", &owner).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "analytics.tab");
    h.db.cleanup().await;
}

#[tokio::test]
async fn за_всё_время_отчёт_открывается_с_первого_дня_данных() {
    let Some(h) = with_modules().await else {
        return;
    };
    let owner = h.owner().await;
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/settings/core",
            &owner,
            json!({ "currency": "RUB" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/analytics",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    paid(&h, None, 70_000).await;
    {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::raw_sql(
            "UPDATE clients SET created_at = '2024-05-20 12:00+00'; \
             UPDATE payments SET paid_at = '2024-06-03 12:00+00'",
        )
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let body = ready_tab(&h, "/api/admin/m/analytics/tab/money", &owner).await;
    assert_eq!(body["range"]["first"], "2024-05-20");
    assert_eq!(metric(&body, "revenue")["value"], 0.0);
    let today = body["range"]["today"].as_str().unwrap().to_string();
    for tab in sn_modules::catalog::analytics::TABS {
        let body = ready_tab(
            &h,
            &format!("/api/admin/m/analytics/tab/{tab}?from=2024-05-20&to={today}&compare=none"),
            &owner,
        )
        .await;
        assert_eq!(body["range"]["from"], "2024-05-20", "{tab}");
        assert!(body["range"]["prev"].is_null(), "{tab}");
    }
    let all = ready_tab(
        &h,
        &format!("/api/admin/m/analytics/tab/money?from=2024-05-20&to={today}&compare=none"),
        &owner,
    )
    .await;
    assert_eq!(metric(&all, "revenue")["value"], 70_000.0);
    h.db.cleanup().await;
}

async fn custom_admin(
    h: &Http,
    owner: &str,
    email: &str,
    permissions: serde_json::Value,
) -> String {
    let token = h.admin(email, AdminRole::Custom).await;
    let (status, me) = h.get("/api/admin/me", &token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    let id = me["admin"]["admin_id"].as_i64().unwrap();
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/admins/{id}/access"),
            owner,
            json!({ "permissions": permissions }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    token
}

async fn menu(h: &Http, token: &str) -> Vec<String> {
    let (status, me) = h.get("/api/admin/me", token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    me["menu"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["module"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn вкладка_инфраструктура_открывается_правом_инфраструктура() {
    let Some(h) = with_modules().await else {
        return;
    };
    let owner = h.owner().await;
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/analytics",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let infra = custom_admin(&h, &owner, "infra@example.com", json!(["infrastructure"])).await;
    let money = custom_admin(&h, &owner, "money@example.com", json!(["money"])).await;
    let support = h.admin("support@example.com", AdminRole::Support).await;

    let (status, body) = h.get("/api/admin/m/analytics/tab/infra", &infra).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["preparing"], false, "{body}");
    assert_eq!(metric(&body, "uptime")["unit"], "percent");
    assert_eq!(metric(&body, "reach")["note"], "модуль выключен");
    for path in [
        "/api/admin/m/analytics/tab/money",
        "/api/admin/m/analytics/tab/economy",
        "/api/admin/m/analytics/options",
    ] {
        let (status, body) = h.get(path, &infra).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
    }
    let (status, body) = h.get("/api/admin/m/analytics/tab/infra", &money).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = h.get("/api/admin/m/analytics/tab/infra", &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    assert!(menu(&h, &infra).await.contains(&"analytics".to_string()));
    assert!(menu(&h, &money).await.contains(&"analytics".to_string()));
    assert!(!menu(&h, &support).await.contains(&"analytics".to_string()));
    h.db.cleanup().await;
}

#[tokio::test]
async fn ссылки_меток_создаются_и_не_повторяются() {
    let Some(h) = with_modules().await else {
        return;
    };
    let owner = h.owner().await;
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/utm",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let link = json!({ "title": "Осенние шортсы", "source": "tiktok", "medium": "video", "campaign": "osen-shorts" });
    let (status, body) = h
        .write(Method::POST, "/api/admin/m/utm/links", &owner, link.clone())
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["id"].as_i64().unwrap();
    let (status, body) = h
        .write(Method::POST, "/api/admin/m/utm/links", &owner, link)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "utm.exists");
    let (status, body) = h
        .write(
            Method::POST,
            "/api/admin/m/utm/links",
            &owner,
            json!({ "title": "Кириллица", "source": "тикток" }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "utm.value");
    let (status, body) = h.get("/api/admin/m/utm/links", &owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["links"][0]["param"],
        "s_tiktok__m_video__k_osen-shorts"
    );
    let (status, body) = h
        .write(
            Method::DELETE,
            &format!("/api/admin/m/utm/links/{id}"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, body) = h.get("/api/admin/m/utm/links", &owner).await;
    assert!(body["links"].as_array().unwrap().is_empty());
    h.db.cleanup().await;
}

#[tokio::test]
async fn кто_упёрся_в_лимит_устройств_видят_только_с_правом_смотреть_клиентов() {
    let Some(h) = with_modules().await else {
        return;
    };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/settings/core",
            &owner,
            json!({ "currency": "RUB" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/analytics",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let full = h.client(5_093_118_640).await;
    let free = h.client(5_093_118_641).await;
    {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query(
            "INSERT INTO subscriptions (client_id, kind, devices_count, hwid_limit) \
             VALUES ($1, 'manual', 3, 3), ($2, 'manual', 1, 3)",
        )
        .bind(full.0)
        .bind(free.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let mut keys = Vec::new();
    for permissions in [json!(["money"]), json!(["money", "clients_read"])] {
        let (status, created) = h
            .write(
                Method::POST,
                "/api/admin/api-keys",
                &owner,
                json!({ "name": "Отчёты", "permissions": permissions, "expires_in_days": 30, "password": PASSWORD }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        keys.push(created["token"].as_str().unwrap().to_string());
    }
    let (money, reader) = (&keys[0], &keys[1]);
    let path = "/api/admin/m/analytics/list?set=devices&slice=full";

    let body = ready_tab(&h, "/api/admin/m/analytics/tab/clients", money).await;
    let devices = metric(&body, "devices");
    assert_eq!(devices["value"], 1.0, "{devices}");
    assert!(devices["detail"].get("list").is_none(), "{devices}");
    assert!(
        devices["detail"]["bars"]
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b.get("list").is_none()),
        "{devices}"
    );
    assert_eq!(
        metric(&body, "active_subs")["detail"]["list"]["set"],
        "active"
    );
    let (status, body) = h.get(path, money).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _) = h.get(path, &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let body = ready_tab(&h, "/api/admin/m/analytics/tab/clients", reader).await;
    let devices = metric(&body, "devices");
    assert_eq!(devices["detail"]["list"]["slice"], "full", "{devices}");
    assert_eq!(
        devices["detail"]["bars"][1]["list"]["slice"], "1",
        "{devices}"
    );
    for who in [reader.as_str(), owner.as_str()] {
        let (status, list) = h.get(path, who).await;
        assert_eq!(status, StatusCode::OK, "{list}");
        assert_eq!(list["total"], 1, "{list}");
        assert_eq!(list["items"][0]["client_id"], full.0, "{list}");
        assert_eq!(
            list["items"][0]["devices"],
            json!({ "count": 3, "limit": 3 }),
            "{list}"
        );
    }
    h.db.cleanup().await;
}

async fn steps_left(h: &Http, wanted: usize) -> Vec<(String, i16, Option<i64>)> {
    let mut found = Vec::new();
    for _ in 0..100 {
        let mut conn = h.services().store().conn().await.unwrap();
        found = sqlx::query_as(
            "SELECT channel, step, tariff_id FROM purchase_steps ORDER BY client_id, channel, step",
        )
        .fetch_all(conn.conn())
        .await
        .unwrap();
        if found.len() >= wanted && wanted > 0 {
            break;
        }
        drop(conn);
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    found
}

#[tokio::test]
async fn шаги_покупки_записываются_только_со_включённой_аналитикой() {
    let Some(h) = with_modules().await else {
        return;
    };
    let tariff = h.tariff().await;
    let client = h.client(5_093_118_477).await;
    let token = h.client_token(client).await;
    let cart = json!({
        "tariff_id": tariff.id.0,
        "period_id": tariff.periods[0].id.0,
        "extra_devices": 0
    });
    let store = h.services().store().clone();
    let walk = async || {
        for path in [
            "/api/client/catalog",
            "/api/client/catalog?step=opened",
            "/api/client/catalog?step=unknown",
        ] {
            let (status, body) = h.get(path, &token).await;
            assert_eq!(status, StatusCode::OK, "{path}: {body}");
        }
        for path in [
            "/api/client/quote",
            "/api/client/quote?step=picked",
            "/api/client/quote?step=checkout",
        ] {
            let (status, body) = h.write(Method::POST, path, &token, cart.clone()).await;
            assert_eq!(status, StatusCode::OK, "{path}: {body}");
        }
    };

    h.services()
        .modules()
        .set_enabled(&store, ModuleId::Analytics, false, None)
        .await
        .unwrap();
    walk().await;
    assert_eq!(steps_left(&h, 0).await, Vec::new());

    h.services()
        .modules()
        .set_enabled(&store, ModuleId::Analytics, true, None)
        .await
        .unwrap();
    walk().await;
    assert_eq!(
        steps_left(&h, 3).await,
        vec![
            ("cabinet".to_string(), 1, None),
            ("cabinet".to_string(), 2, Some(tariff.id.0)),
            ("cabinet".to_string(), 3, Some(tariff.id.0)),
        ]
    );
    h.db.cleanup().await;
}
