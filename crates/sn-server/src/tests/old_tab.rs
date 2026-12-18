use super::*;

async fn put(h: &Http, owner: &str, section: &str, body: Value) -> Value {
    let (status, saved) = h
        .write(
            Method::PUT,
            &format!("/api/admin/settings/{section}"),
            owner,
            body,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{section}: {saved}");
    let (status, now) = h
        .get(&format!("/api/admin/settings/{section}"), owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{section}: {now}");
    now
}

#[tokio::test]
async fn вкладка_открытая_до_обновления_не_выключает_новые_настройки() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;

    let access =
        json!({ "miniapp": true, "site_login": true, "self_devices": true, "self_reissue": true });
    let mut new = access.clone();
    new["site_link"] = json!(true);
    new["buy_ask"] = json!(true);
    put(&h, &owner, "client_access", new.clone()).await;
    let kept = put(&h, &owner, "client_access", access).await;
    assert_eq!(kept["site_link"], true, "{kept}");
    assert_eq!(kept["buy_ask"], true, "{kept}");
    new["site_link"] = json!(false);
    new["buy_ask"] = json!(false);
    let off = put(&h, &owner, "client_access", new).await;
    assert_eq!(off["site_link"], false, "{off}");
    assert_eq!(off["buy_ask"], false, "{off}");

    let trial = json!({ "enabled": false, "variants": [{ "id": 1, "name": "", "enabled": true, "days": 3, "devices": 1, "squads": [], "traffic": { "limit_bytes": null, "reset": "no_reset" } }] });
    let mut new = trial.clone();
    new["after"] = json!("connect");
    new["each_variant"] = json!(true);
    new["with_subscription"] = json!(true);
    put(&h, &owner, "trial", new.clone()).await;
    let kept = put(&h, &owner, "trial", trial).await;
    assert_eq!(kept["after"], "connect", "{kept}");
    assert_eq!(kept["each_variant"], true, "{kept}");
    assert_eq!(kept["with_subscription"], true, "{kept}");
    new["after"] = json!("home");
    assert_eq!(put(&h, &owner, "trial", new).await.get("after"), None);

    let renew = json!({ "charge_days_before": 2, "retry_days": 3, "grace_days": 2, "grace_squad": null, "enable_for_new": true, "use_saved_card": true });
    let mut new = renew.clone();
    new["grace_traffic_bytes"] = json!(1_073_741_824_i64);
    new["grace_traffic_notify"] = json!(true);
    new["notice_hours_before"] = json!(24);
    put(&h, &owner, "autorenew", new.clone()).await;
    let kept = put(&h, &owner, "autorenew", renew).await;
    assert_eq!(kept["grace_traffic_bytes"], 1_073_741_824_i64, "{kept}");
    assert_eq!(kept["grace_traffic_notify"], true, "{kept}");
    assert_eq!(kept["notice_hours_before"], 24);
    new["notice_hours_before"] = json!(0);
    new["grace_traffic_bytes"] = json!(null);
    let cleared = put(&h, &owner, "autorenew", new).await;
    assert_eq!(cleared["notice_hours_before"], 0);
    assert_eq!(cleared["grace_traffic_bytes"], Value::Null, "{cleared}");

    let block = |view: &Value, list: &str, kind: &str| {
        view[list]
            .as_array()
            .unwrap()
            .iter()
            .find(|block| block["kind"] == kind)
            .cloned()
            .unwrap()
    };
    put(&h, &owner, "landing", json!({ "blocks": [{ "kind": "plans", "flags": true }, { "kind": "servers", "flags": true }] })).await;
    let kept = put(
        &h,
        &owner,
        "landing",
        json!({ "blocks": [{ "kind": "plans", "title": "Цены" }, { "kind": "servers" }] }),
    )
    .await;
    assert_eq!(block(&kept, "blocks", "plans")["title"], "Цены", "{kept}");
    for kind in ["plans", "servers"] {
        assert_eq!(block(&kept, "blocks", kind)["flags"], true, "{kept}");
    }
    let off = put(&h, &owner, "landing", json!({ "blocks": [{ "kind": "plans", "flags": false }, { "kind": "servers", "flags": false }] })).await;
    for kind in ["plans", "servers"] {
        assert!(block(&off, "blocks", kind).get("flags").is_none(), "{off}");
    }

    put(&h, &owner, "miniapp", json!({ "home": [{ "kind": "subscription", "autorenew": true }], "profile": [{ "kind": "friends", "qr": true }] })).await;
    let kept = put(&h, &owner, "miniapp", json!({ "home": [{ "kind": "subscription", "look": "compact" }], "profile": [{ "kind": "friends" }] })).await;
    assert_eq!(
        block(&kept, "home", "subscription")["autorenew"],
        true,
        "{kept}"
    );
    assert_eq!(
        block(&kept, "home", "subscription")["look"],
        "compact",
        "{kept}"
    );
    assert_eq!(block(&kept, "profile", "friends")["qr"], true, "{kept}");
    let off = put(&h, &owner, "miniapp", json!({ "home": [{ "kind": "subscription", "autorenew": false }], "profile": [{ "kind": "friends", "qr": false }] })).await;
    assert!(
        block(&off, "home", "subscription")
            .get("autorenew")
            .is_none(),
        "{off}"
    );
    assert!(
        block(&off, "profile", "friends").get("qr").is_none(),
        "{off}"
    );
    h.db.cleanup().await;
}
