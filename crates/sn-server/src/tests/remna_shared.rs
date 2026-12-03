use super::*;
use sn_domain::ids::RemnaUserId;
use sn_domain::subscription::{AutoRenewState, RemnaLink, SubscriptionKind};
use sn_remnawave::fake::sample_user;
use sn_remnawave::{ExternalSquad, ExternalSquadInfo};
use sn_store::NewSubscription;

const SHARED: &str = "/api/admin/settings/remnawave/shared";
const MOVE: &str = "/api/admin/settings/remnawave/shared/move";

fn squad(n: u128, name: &str) -> ExternalSquad {
    ExternalSquad {
        uuid: Uuid::from_u128(0xe000_0000_0000_4000_8000_0000_0000_0000 + n),
        name: name.into(),
        view_position: 0,
        info: ExternalSquadInfo::default(),
        subscription_settings: None,
        hwid_settings: None,
        custom_remarks: None,
        subpage_config_uuid: None,
    }
}

async fn linked(h: &Http, client: ClientId, remna: i64) {
    let user = sample_user(remna, &format!("a_{remna}"));
    h.remna.insert_user(user.clone());
    let mut conn = h.services().store().conn().await.unwrap();
    let subscription = conn
        .subscriptions()
        .create(&NewSubscription {
            client_id: client,
            tariff_id: None,
            kind: SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap();
    conn.subscriptions()
        .link_remna(
            subscription.id,
            &RemnaLink {
                user_id: RemnaUserId(remna),
                username: user.username,
                short_uuid: Some(user.short_uuid),
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn общую_remnawave_настраивает_только_админ_с_правом_настроек() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let panel = squad(1, "Панель А");
    let mut theirs = sample_user(902, "b_902");
    theirs.external_squad_uuid = Some(squad(2, "Панель Б").uuid);
    h.remna
        .set_external_squads(vec![panel.clone(), squad(2, "Панель Б")]);
    h.remna.insert_user(theirs);
    let client = h.client(5_093_118_901).await;
    linked(&h, client, 901).await;
    let body = json!({ "external_squad": panel.uuid, "link_domain": "sub-a.example.com/sub" });

    assert_eq!(h.get(SHARED, &support).await.0, StatusCode::FORBIDDEN);
    assert_eq!(
        h.write(Method::PUT, SHARED, &support, body.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(h.get(MOVE, &support).await.0, StatusCode::FORBIDDEN);
    assert_eq!(
        h.write(Method::POST, MOVE, &support, json!({})).await.0,
        StatusCode::FORBIDDEN
    );

    let (status, view) = h.get(SHARED, &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert!(view["external_squad"].is_null());
    assert_eq!(view["squads"].as_array().map(Vec::len), Some(2));
    assert_eq!(view["linked"], 1);

    let (status, off) = h.write(Method::POST, MOVE, &owner, json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{off}");
    assert_eq!(off["error"]["code"], "remna_shared.move_off");

    let (status, bad) = h
        .write(
            Method::PUT,
            SHARED,
            &owner,
            json!({ "external_squad": panel.uuid, "link_domain": "http://sub-a.example.com" }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    assert_eq!(bad["error"]["code"], "remna_shared.link_domain");

    let (status, saved) = h.write(Method::PUT, SHARED, &owner, body).await;
    h.services().set_remna(Some(h.remna.clone()));
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["external_squad"], json!(panel.uuid));
    assert_eq!(saved["link_domain"], "sub-a.example.com/sub");
    let (status, tariffs) = h.get("/api/admin/tariffs/external-squads", &owner).await;
    assert_eq!(status, StatusCode::OK, "{tariffs}");
    assert_eq!(tariffs["panel"], json!(panel.uuid));

    let (status, started) = h.write(Method::POST, MOVE, &owner, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let mut finished = Value::Null;
    for _ in 0..200 {
        let (status, state) = h.get(MOVE, &owner).await;
        assert_eq!(status, StatusCode::OK, "{state}");
        if state["stage"] != "running" {
            finished = state;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(finished["stage"], "done", "{finished}");
    assert_eq!(finished["moved"], 1);
    assert_eq!(
        h.remna.user(RemnaUserId(901)).unwrap().external_squad_uuid,
        Some(panel.uuid)
    );
    assert_eq!(
        h.remna.user(RemnaUserId(902)).unwrap().external_squad_uuid,
        Some(squad(2, "Панель Б").uuid)
    );

    let (status, journal) = h.get("/api/admin/audit", &owner).await;
    assert_eq!(status, StatusCode::OK, "{journal}");
    let actions: Vec<String> = journal["items"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i["action"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    for action in [
        "settings.remnawave_shared",
        "remna.squad_move.started",
        "remna.squad_move.finished",
    ] {
        assert!(actions.iter().any(|a| a == action), "{action}: {actions:?}");
    }
    h.db.cleanup().await;
}
