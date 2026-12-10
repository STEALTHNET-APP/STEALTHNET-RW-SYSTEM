use super::*;
use crate::catalog::testing::{TestCore, context};
use crate::catalog::utm::UtmModule;
use crate::registry::ModuleRegistry;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_store::testing::test_store;
use std::sync::Arc;
use tower::ServiceExt;

async fn call(
    router: &Router,
    method: &str,
    path: &str,
    who: &AdminPrincipal,
    body: Value,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .extension(who.clone())
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn admin(store: &Store) -> AdminId {
    let mut conn = store.conn().await.unwrap();
    conn.admins()
        .create(&sn_store::NewAdmin {
            email: "spend@example.com".into(),
            password_hash: "x".into(),
            role: AdminRole::Admin,
            must_change_password: false,
        })
        .await
        .unwrap()
        .id
}

async fn journal(store: &Store) -> Vec<(String, Value)> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_as("SELECT action, details FROM audit_log WHERE action LIKE 'utm.%' ORDER BY id")
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn расходы_ссылки_добавляются_меняются_удаляются_и_попадают_в_журнал() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    seed.exec(
        "INSERT INTO settings (key, value) VALUES ('core.currency', '\"RUB\"') \
           ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
    )
    .await;
    let core = TestCore::new(&db.store);
    let registry = ModuleRegistry::new(vec![Arc::new(UtmModule)]).unwrap();
    let router = Arc::new(registry).admin_router(context(&db.store, &core, Currency::Rub));
    let id = admin(&db.store).await;
    let with = |permissions: &[Permission]| AdminPrincipal {
        admin_id: id,
        ..principal(AdminRole::Custom, None, permissions)
    };
    let money = with(&[Permission::Utm, Permission::Money, Permission::ClientsRead]);
    let plain = with(&[Permission::Utm]);
    let mut scoped = money.clone();
    let (_, made) = call(
        &router,
        "POST",
        "/utm/links",
        &money,
        json!({ "title": "Радио", "source": "radio", "campaign": "nov", "budget": 900_000 }),
    )
    .await;
    let link = made["id"].as_i64().unwrap();
    scoped.utm_links = Some(vec![link]);
    let list = format!("/utm/links/{link}/spends");
    let good =
        json!({ "spent_on": "2026-03-01", "amount_minor": 150_000, "note": "  Первый выпуск " });
    for who in [&plain, &scoped] {
        for (method, body) in [("GET", Value::Null), ("POST", good.clone())] {
            let (status, _) = call(&router, method, &list, who, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method}");
        }
    }
    for wrong in [
        json!({ "spent_on": "2026-03-01", "amount_minor": 0 }),
        json!({ "spent_on": "2026-03-01", "amount_minor": 100_000_000_001_i64 }),
        json!({ "spent_on": "2014-12-31", "amount_minor": 1 }),
        json!({ "spent_on": "2099-01-01", "amount_minor": 1 }),
        json!({ "spent_on": "2026-03-01", "amount_minor": 1, "note": "я".repeat(201) }),
        json!({ "spent_on": "март", "amount_minor": 1 }),
    ] {
        let (status, body) = call(&router, "POST", &list, &money, wrong).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    let (status, _) = call(
        &router,
        "POST",
        "/utm/links/999999/spends",
        &money,
        good.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, first) = call(&router, "POST", &list, &money, good).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(
        first["amount"],
        json!({ "minor": 150_000, "currency": "RUB" })
    );
    assert_eq!(first["note"], "Первый выпуск");
    let (_, second) = call(
        &router,
        "POST",
        &list,
        &money,
        json!({ "spent_on": "2026-03-20", "amount_minor": 50_000, "note": " " }),
    )
    .await;
    let (_, all) = call(&router, "GET", &list, &money, Value::Null).await;
    assert_eq!(all, json!([second, first]));

    let one = format!("{list}/{}", first["id"]);
    let same =
        json!({ "spent_on": "2026-03-01", "amount_minor": 150_000, "note": "Первый выпуск" });
    let (status, _) = call(&router, "PUT", &one, &money, same).await;
    assert_eq!(status, StatusCode::OK);
    let (status, changed) = call(
        &router,
        "PUT",
        &one,
        &money,
        json!({ "spent_on": "2026-03-02", "amount_minor": 160_000 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["spent_on"], "2026-03-02");
    for (method, body) in [
        (
            "PUT",
            json!({ "spent_on": "2026-03-02", "amount_minor": 1 }),
        ),
        ("DELETE", Value::Null),
    ] {
        for who in [&plain, &scoped] {
            let (status, _) = call(&router, method, &one, who, body.clone()).await;
            assert_eq!(status, StatusCode::FORBIDDEN);
        }
        let other = format!("/utm/links/{}/spends/{}", link + 1, first["id"]);
        let (status, _) = call(&router, method, &other, &money, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    let _ = call(&router, "GET", "/utm/links", &money, Value::Null).await;
    spans::refresh(&db.store, Currency::Rub, Some(chrono::Duration::zero()))
        .await
        .unwrap();
    let (_, page) = call(&router, "GET", "/utm/links", &money, Value::Null).await;
    assert_eq!(
        page["links"][0]["spent"],
        json!({ "amount": { "minor": 210_000, "currency": "RUB" }, "count": 2 }),
        "{page}"
    );
    assert!(page["links"][0]["launch"].is_object());
    let (_, page) = call(&router, "GET", "/utm/links", &plain, Value::Null).await;
    assert!(page["links"][0].get("spent").is_none(), "{page}");

    let (status, _) = call(&router, "DELETE", &one, &money, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(&router, "DELETE", &one, &money, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let log = journal(&db.store).await;
    let actions: Vec<&str> = log.iter().map(|(a, _)| a.as_str()).collect();
    assert_eq!(
        actions,
        [
            "utm.spend_added",
            "utm.spend_added",
            "utm.spend_changed",
            "utm.spend_removed"
        ]
    );
    assert_eq!(
        log[2].1,
        json!({
            "from": { "title": "Радио", "spent_on": "2026-03-01", "amount": { "minor": 150_000, "currency": "RUB" }, "note": "Первый выпуск" },
            "to": { "title": "Радио", "spent_on": "2026-03-02", "amount": { "minor": 160_000, "currency": "RUB" } },
        })
    );
    for path in ["archive", "purge"] {
        let (status, body) = call(
            &router,
            "POST",
            &format!("/utm/links/{link}/{path}"),
            &money,
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    assert_eq!(seed.scalar("SELECT count(*) FROM utm_spends").await, 0);
    db.cleanup().await;
}
