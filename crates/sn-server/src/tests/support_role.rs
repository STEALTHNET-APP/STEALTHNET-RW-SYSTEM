use super::*;
use sn_domain::access::Permission;
use sn_remnawave::Node;

async fn remna_event(h: &Http, scope: &str, event: &str, data: Value) {
    let payload = json!({ "scope": scope, "event": event, "data": data });
    sqlx::query(
        "INSERT INTO remna_events (body_sha256, scope, event, occurred_at, payload) \
         VALUES (sha256(convert_to($1, 'UTF8')), $2, $3, now(), $4)",
    )
    .bind(payload.to_string())
    .bind(scope)
    .bind(event)
    .bind(&payload)
    .execute(h.services().store().pool())
    .await
    .unwrap();
}

fn menu_modules(me: &Value) -> Vec<String> {
    me["menu"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["module"].as_str().unwrap().to_string())
        .collect()
}

fn feed_kinds(feed: &Value) -> Vec<String> {
    feed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["kind"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[tokio::test]
async fn поддержка_не_видит_utm_ноды_сервер_панели_и_деньги_на_главной() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let node: Node = serde_json::from_value(json!({
        "uuid": Uuid::from_u128(7), "name": "NL-7", "address": "198.51.100.27",
        "isConnected": true, "isDisabled": false, "isConnecting": false, "usersOnline": 3
    }))
    .unwrap();
    h.remna.set_nodes(vec![node]);
    h.client(5_093_118_422).await;
    remna_event(
        &h,
        "node",
        "node.connection_lost",
        json!({ "name": "NL-7" }),
    )
    .await;
    remna_event(
        &h,
        "user",
        "user.created",
        json!({ "username": "morozov_a" }),
    )
    .await;

    let (status, me) = h.get("/api/admin/me", &owner).await;
    assert_eq!(status, StatusCode::OK);
    let owner_menu = menu_modules(&me);
    assert!(owner_menu.contains(&"utm".to_string()), "{owner_menu:?}");
    assert!(owner_menu.contains(&"promo".to_string()), "{owner_menu:?}");
    let (status, me) = h.get("/api/admin/me", &support).await;
    assert_eq!(status, StatusCode::OK);
    let support_menu = menu_modules(&me);
    for hidden in [
        "utm",
        "promo",
        "broadcast",
        "referral",
        "analytics",
        "automations",
    ] {
        assert!(
            !support_menu.contains(&hidden.to_string()),
            "{hidden}: {support_menu:?}"
        );
    }

    let (status, dashboard) = h.get("/api/admin/dashboard", &owner).await;
    assert_eq!(status, StatusCode::OK, "{dashboard}");
    assert_eq!(dashboard["remna"]["nodes_total"], 1);
    assert_eq!(dashboard["remna"]["nodes"][0]["name"], "NL-7");
    assert!(dashboard["server"].is_object(), "{dashboard}");
    if dashboard["today"].is_object() {
        assert!(dashboard["today"]["payments"].is_number());
        assert!(dashboard["today"]["new_clients_paid"].is_number());
        let days = dashboard["days"].as_array().expect("ряд по дням");
        assert_eq!(days.len(), 14, "{dashboard}");
        let last = &days[13];
        assert_eq!(last["day"], dashboard["revenue"]["by_day"][13]["day"]);
        assert_eq!(last["revenue"], dashboard["revenue"]["today"]);
        assert_eq!(last["payments"], dashboard["today"]["payments"]);
        assert_eq!(last["new_clients"], dashboard["today"]["new_clients"]);
        assert_eq!(
            last["new_clients_paid"],
            dashboard["today"]["new_clients_paid"]
        );
        assert!(dashboard["revenue"]["week_before"]["minor"].is_number());
        assert!(
            dashboard["revenue"]["yesterday_same_time"]["minor"].is_number(),
            "{dashboard}"
        );
    }
    assert!(dashboard["orders_review"].is_number());

    let (status, dashboard) = h.get("/api/admin/dashboard", &support).await;
    assert_eq!(status, StatusCode::OK, "{dashboard}");
    assert!(dashboard["revenue"].is_null());
    assert!(dashboard["server"].is_null(), "{dashboard}");
    assert!(dashboard["remna_error"].is_null());
    assert_eq!(dashboard["remna"]["nodes"], json!([]));
    assert_eq!(dashboard["remna"]["nodes_total"], 0);
    assert!(dashboard["remna"]["online_now"].is_number());
    if dashboard["today"].is_object() {
        assert!(dashboard["today"]["payments"].is_null());
        assert!(dashboard["today"]["new_clients_paid"].is_null());
        assert!(dashboard["today"]["new_clients"].is_number());
        let days = dashboard["days"].as_array().expect("ряд по дням");
        assert_eq!(days.len(), 14, "{dashboard}");
        for day in days {
            assert!(day["new_clients"].is_number(), "{day}");
            for hidden in ["revenue", "payments", "new_clients_paid"] {
                assert!(day[hidden].is_null(), "{hidden}: {day}");
            }
        }
    }
    for field in [
        "orders_review",
        "stars_review",
        "refund_actions_failed",
        "charges_review",
        "webhooks",
    ] {
        assert!(dashboard[field].is_null(), "{field}: {dashboard}");
    }
    assert!(!dashboard.to_string().contains("NL-7"));

    let (_, feed) = h.get("/api/admin/feed?kind=all&limit=20", &owner).await;
    let kinds = feed_kinds(&feed);
    assert!(
        kinds.contains(&"node.connection_lost".to_string()),
        "{kinds:?}"
    );
    assert!(kinds.contains(&"user.created".to_string()), "{kinds:?}");
    let (_, feed) = h.get("/api/admin/feed?kind=all&limit=20", &support).await;
    let kinds = feed_kinds(&feed);
    assert!(!kinds.iter().any(|k| k.starts_with("node.")), "{kinds:?}");
    assert!(kinds.contains(&"user.created".to_string()), "{kinds:?}");
    for kind in ["nodes", "highlights"] {
        let (status, feed) = h
            .get(&format!("/api/admin/feed?kind={kind}&limit=20"), &support)
            .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            !feed_kinds(&feed).iter().any(|k| k.starts_with("node.")),
            "{kind}: {feed}"
        );
    }
    h.db.cleanup().await;
}

#[tokio::test]
async fn поддержке_закрыты_автоматизации_и_удаление_даже_с_правом_на_деньги() {
    let Some(h) = admin_access::access_http().await else {
        return;
    };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let richer = h.admin("richer@example.com", AdminRole::Support).await;
    {
        let mut conn = h.services().store().conn().await.unwrap();
        let admin = conn
            .admins()
            .by_email("richer@example.com")
            .await
            .unwrap()
            .unwrap();
        conn.admins()
            .set_role(admin.id, AdminRole::Support, &[Permission::Money])
            .await
            .unwrap();
    }
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/automations",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, me) = h.get("/api/admin/me", &owner).await;
    assert!(menu_modules(&me).contains(&"automations".to_string()));
    let client = h.client(5_093_118_500).await;
    let remove = format!("/api/admin/clients/{}/delete", client.0);

    for (who, token) in [("поддержка", &support), ("поддержка с деньгами", &richer)]
    {
        let (_, me) = h.get("/api/admin/me", token).await;
        assert!(
            !menu_modules(&me).contains(&"automations".to_string()),
            "{who}: {me}"
        );
        for path in [
            "summary",
            "options",
            "rules",
            "templates",
            "journal",
            "measures",
            "release",
        ] {
            let (status, body) = h
                .get(&format!("/api/admin/m/automations/{path}"), token)
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{who} → {path}: {body}");
        }
        for path in ["chains/1/cancel", "measures/1/lift", "release"] {
            let (status, body) = h
                .write(
                    Method::POST,
                    &format!("/api/admin/m/automations/{path}"),
                    token,
                    json!({}),
                )
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{who} → {path}: {body}");
        }
        for path in [
            remove.as_str(),
            "/api/admin/clients/bulk-delete/preview",
            "/api/admin/clients/bulk-delete",
            "/api/admin/subscriptions/1/actions/delete",
        ] {
            let (status, body) = h
                .write(Method::POST, path, token, json!({ "ids": [client.0] }))
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{who} → {path}: {body}");
        }
        let (status, body) = h
            .get(&format!("/api/admin/clients/{}", client.0), token)
            .await;
        assert_eq!(status, StatusCode::OK, "{who}: {body}");
    }

    let (status, body) = h.get("/api/admin/m/automations/summary", &owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h.write(Method::POST, &remove, &owner, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    h.db.cleanup().await;
}

async fn custom(h: &Http, email: &str, rights: &[Permission]) -> String {
    let token = h.admin(email, AdminRole::Custom).await;
    let mut conn = h.services().store().conn().await.unwrap();
    let admin = conn.admins().by_email(email).await.unwrap().unwrap();
    conn.admins()
        .set_role(admin.id, AdminRole::Custom, rights)
        .await
        .unwrap();
    token
}

#[tokio::test]
async fn антибот_лимиты_и_автоматизации_открыты_только_с_правами_клиенты_и_модули() {
    use Permission::{ClientsRead, ClientsWrite, Modules};

    let Some(h) = admin_access::access_http().await else {
        return;
    };
    let owner = h.owner().await;
    for module in ["antibot", "limits", "automations"] {
        let (status, body) = h
            .write(
                Method::PATCH,
                &format!("/api/admin/modules/{module}"),
                &owner,
                json!({ "enabled": true }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{module}: {body}");
    }
    let client = h.client(5_093_118_501).await;
    sqlx::query("INSERT INTO antibot_marks (client_id, reasons) VALUES ($1, $2)")
        .bind(client.0)
        .bind(json!(["burst"]))
        .execute(h.db.store.pool())
        .await
        .unwrap();
    let mark = format!("/api/admin/m/antibot/marks/{}", client.0);
    let exceeds = format!(
        "/api/admin/m/limits/exceeds?state=current&client={}",
        client.0
    );
    let views = [
        "antibot/summary",
        "antibot/journal",
        "antibot/marks",
        "limits/summary",
        "limits/options",
        "limits/rules",
        "limits/exceeds",
        "limits/exceeds?state=history",
        "automations/rules",
        "automations/journal",
        "automations/measures",
    ];
    let clear = format!("{mark}/clear");
    let actions = [
        clear.as_str(),
        "/api/admin/m/limits/exceeds/1/lift",
        "/api/admin/m/automations/measures/1/lift",
    ];

    let support = h.admin("support@example.com", AdminRole::Support).await;
    let viewer = h.admin("viewer@example.com", AdminRole::ReadOnly).await;
    let manager = custom(&h, "manager@example.com", &[ClientsRead, ClientsWrite]).await;
    let engineer = custom(&h, "engineer@example.com", &[Modules]).await;
    for (who, token, sees_clients) in [
        ("поддержка", &support, true),
        ("наблюдатель", &viewer, true),
        ("только клиенты", &manager, true),
        ("только модули", &engineer, false),
    ] {
        for path in views {
            let (status, body) = h.get(&format!("/api/admin/m/{path}"), token).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{who} → {path}: {body}");
        }
        for path in actions {
            let (status, body) = h.write(Method::POST, path, token, json!({})).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{who} → {path}: {body}");
        }
        let expected = if sees_clients {
            StatusCode::OK
        } else {
            StatusCode::FORBIDDEN
        };
        let (status, body) = h.get(&exceeds, token).await;
        assert_eq!(status, expected, "{who} → {exceeds}: {body}");
        let (status, body) = h.get(&mark, token).await;
        assert_eq!(status, expected, "{who} → {mark}: {body}");
        if sees_clients {
            assert_eq!(body["marked"], json!(true), "{who}: {body}");
            assert_eq!(body["reasons"][0]["code"], json!("burst"), "{who}: {body}");
        }
    }

    let lead = custom(
        &h,
        "lead@example.com",
        &[ClientsRead, ClientsWrite, Modules],
    )
    .await;
    for (who, token) in [("владелец", &owner), ("клиенты и модули", &lead)] {
        for path in views {
            let (status, body) = h.get(&format!("/api/admin/m/{path}"), token).await;
            assert_eq!(status, StatusCode::OK, "{who} → {path}: {body}");
        }
    }
    let (status, body) = h.write(Method::POST, &clear, &lead, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["cleared"], json!(true), "{body}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn перенос_подписок_закрыт_от_поддержки_а_решения_требуют_права_на_клиентов() {
    let Some(h) = admin_access::access_http().await else {
        return;
    };
    let owner = h.owner().await;
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/carryover",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let viewer = custom(
        &h,
        "viewer@example.com",
        &[Permission::ClientsRead, Permission::Modules],
    )
    .await;
    let (_, me) = h.get("/api/admin/me", &support).await;
    assert!(
        !menu_modules(&me).contains(&"carryover".to_string()),
        "{me}"
    );
    let (_, me) = h.get("/api/admin/me", &owner).await;
    assert!(menu_modules(&me).contains(&"carryover".to_string()), "{me}");
    let (status, body) = h.get("/api/admin/m/carryover/requests", &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = h.get("/api/admin/m/carryover/files/1", &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = h
        .write(
            Method::POST,
            "/api/admin/m/carryover/requests/1/reject",
            &support,
            json!({ "answer": "нет" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    let (status, body) = h.get("/api/admin/m/carryover/requests", &viewer).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h
        .write(
            Method::POST,
            "/api/admin/m/carryover/requests/1/reject",
            &viewer,
            json!({ "answer": "нет" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    h.db.cleanup().await;
}
