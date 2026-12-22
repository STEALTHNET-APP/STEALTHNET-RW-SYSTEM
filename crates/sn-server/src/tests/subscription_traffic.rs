use super::*;
use sn_domain::access::Permission;

const LIST: &str = "/api/admin/traffic";

#[tokio::test]
async fn трафик_клиентов_права_период_и_страницы() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let reader =
        super::subscription_list::staff(&h, "reader@example.com", &[Permission::ClientsRead]).await;
    let stranger =
        super::subscription_list::staff(&h, "money@example.com", &[Permission::Money]).await;
    assert_eq!(h.get(LIST, &stranger).await.0, StatusCode::FORBIDDEN);
    let (status, empty) = h.get(LIST, &reader).await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(
        (&empty["period"], &empty["clients"]),
        (&json!("all"), &json!(0))
    );
    assert!(empty["since"].is_null() && empty["next"].is_null());

    for n in 0..3_i64 {
        let client = h.client(5_300_000_001 + n).await;
        sqlx::query(
            "WITH s AS (INSERT INTO subscriptions (client_id, kind, remna_user_id, status) \
               VALUES ($1, 'paid', $2, 'active') RETURNING id) \
             INSERT INTO subscription_traffic (subscription_id, remna_user_id, lifetime, counted, since, read_at, day) \
             SELECT id, $2, 1000, $2 * 100, $3 - interval '3 days', $3, ($3 AT TIME ZONE 'UTC')::date FROM s",
        )
        .bind(client.0)
        .bind(n + 1)
        .bind(h.services().now())
        .execute(h.services().store().pool())
        .await
        .unwrap();
    }
    let (_, page) = h.get(&format!("{LIST}?limit=2"), &owner).await;
    assert_eq!(page["period"], "30");
    assert_eq!((&page["clients"], &page["bytes"]), (&json!(3), &json!(600)));
    assert_eq!(page["items"][0]["period_bytes"], 300);
    assert_eq!(page["next"], 2);
    let (_, rest) = h.get(&format!("{LIST}?limit=2&after=2"), &owner).await;
    assert_eq!(rest["items"].as_array().unwrap().len(), 1);
    assert!(rest["next"].is_null());
    let (_, up) = h.get(&format!("{LIST}?period=7&sort=period"), &owner).await;
    assert_eq!(up["items"][0]["period_bytes"], 100);
    for bad in ["period=5", "sort=name", "limit=x"] {
        let (status, body) = h.get(&format!("{LIST}?{bad}"), &owner).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
    }
}
