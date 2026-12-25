use super::*;
use sn_domain::money::Money;
use sn_domain::payment::PaymentStatus;
use sn_domain::pricing::{TopUpLimits, topup_quote};

async fn custom(h: &Http, owner: &str, email: &str, permissions: Value) -> String {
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

async fn balance(h: &Http, client: ClientId, minor: i64) {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query(
        "INSERT INTO client_balances (client_id, wallet, currency, amount_minor) VALUES ($1, 'main', 'USD', $2)",
    )
    .bind(client.0)
    .bind(minor)
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn paid(h: &Http, client: ClientId, minor: i64) {
    let amount = Money::new(minor, Currency::Usd);
    let quote = topup_quote(
        amount,
        TopUpLimits {
            min: Money::new(1, Currency::Usd),
            max: Money::new(100_000, Currency::Usd),
        },
    )
    .unwrap();
    let mut tx = h.services().store().begin().await.unwrap();
    let order = tx
        .orders()
        .create(&NewOrder {
            client_id: client,
            subscription_id: None,
            kind: OrderKind::TopUp,
            intent: PurchaseIntent::TopUp { amount },
            quote,
            snapshot: None,
        })
        .await
        .unwrap();
    let payment = tx
        .payments()
        .create(&NewPayment {
            order_id: order.id,
            client_id: client,
            provider: ProviderId::from(providers::CRYPTOPAY),
            till: Default::default(),
            method: None,
            amount: amount.into(),
            expires_at: None,
        })
        .await
        .unwrap();
    tx.payments()
        .transition(
            payment.id,
            PaymentStatus::Paid,
            Some(&format!("txid-sort-{}", client.0)),
            None,
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn walk(h: &Http, token: &str, sort: &str) -> Vec<i64> {
    let mut out = Vec::new();
    let mut cursor = String::new();
    loop {
        let (status, page) = h
            .get(
                &format!("/api/admin/clients?limit=2&sort={sort}{cursor}"),
                token,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{sort}: {page}");
        out.extend(
            page["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["client"]["id"].as_i64().unwrap()),
        );
        let Some(next) = page["next"].as_i64() else {
            break;
        };
        cursor = match page["next_key"].as_str() {
            Some(key) => format!("&after={next}&after_key={key}"),
            None => format!("&after={next}"),
        };
        assert!(out.len() < 50, "{sort} не заканчивается");
    }
    out
}

#[tokio::test]
async fn порядок_списка_клиентов_берётся_из_адреса_и_проверяет_права() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let reader = custom(&h, &owner, "reader@example.com", json!(["clients_read"])).await;

    let mut ids = Vec::new();
    for (n, (cash, spent)) in [(0, 0), (500, 300), (500, 0), (100, 900), (0, 300)]
        .into_iter()
        .enumerate()
    {
        let id = h.client(5_093_118_700 + n as i64).await;
        if cash > 0 {
            balance(&h, id, cash).await;
        }
        if spent > 0 {
            paid(&h, id, spent).await;
        }
        ids.push(id.0);
    }

    let (status, page) = h.get("/api/admin/clients?limit=2", &owner).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["next"], ids[3], "{page}");
    assert!(page["next_key"].is_null(), "{page}");
    let (status, same) = h
        .get("/api/admin/clients?limit=2&sort=created_desc", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{same}");
    assert_eq!(same, page);

    let newest: Vec<i64> = ids.iter().rev().copied().collect();
    assert_eq!(walk(&h, &owner, "created_desc").await, newest);
    assert_eq!(walk(&h, &reader, "created_asc").await, ids);
    assert_eq!(
        walk(&h, &owner, "paid_desc").await,
        [ids[3], ids[4], ids[1], ids[2], ids[0]]
    );
    assert_eq!(
        walk(&h, &owner, "paid_asc").await,
        [ids[2], ids[0], ids[4], ids[1], ids[3]]
    );
    assert_eq!(
        walk(&h, &support, "balance_desc").await,
        [ids[2], ids[1], ids[3], ids[4], ids[0]]
    );
    for sort in [
        "subscription_asc",
        "subscription_desc",
        "days_left_asc",
        "days_left_desc",
        "devices_asc",
        "devices_desc",
    ] {
        assert_eq!(walk(&h, &reader, sort).await, newest, "{sort}");
    }

    for (token, sort) in [
        (&support, "paid_desc"),
        (&support, "paid_asc"),
        (&reader, "paid_desc"),
        (&reader, "balance_desc"),
        (&reader, "balance_asc"),
    ] {
        let (status, body) = h
            .get(&format!("/api/admin/clients?sort={sort}"), token)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{sort}: {body}");
        assert_eq!(body["error"]["code"], "auth.forbidden", "{body}");
    }

    for sort in ["paid", "paid_up", "name_desc", "PAID_DESC"] {
        let (status, body) = h
            .get(&format!("/api/admin/clients?sort={sort}"), &owner)
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{sort}: {body}");
        assert_eq!(body["error"]["code"], "validation.sort", "{body}");
    }
    for cursor in ["", "&after_key=", "&after_key=abc"] {
        let (status, body) = h
            .get(
                &format!("/api/admin/clients?sort=paid_desc&after={}{cursor}", ids[3]),
                &owner,
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{cursor}: {body}");
        assert_eq!(body["error"]["code"], "validation.cursor", "{body}");
    }

    let (status, plain) = h.get("/api/admin/clients/segments", &reader).await;
    assert_eq!(status, StatusCode::OK, "{plain}");
    let (status, sorted) = h
        .get("/api/admin/clients/segments?sort=paid_desc", &reader)
        .await;
    assert_eq!(status, StatusCode::OK, "{sorted}");
    assert_eq!(sorted, plain);
}
