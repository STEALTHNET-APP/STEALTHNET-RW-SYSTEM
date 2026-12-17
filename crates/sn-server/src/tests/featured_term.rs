use super::*;

const LANDING: &str = "/api/admin/settings/landing";
const CATALOG: &str = "/api/client/catalog";
const GIFTS: &str = "/api/client/m/gifts/offers";

pub(super) async fn with_gifts() -> Option<Http> {
    let http = http().await?;
    let services = Services::new(ServiceDeps {
        store: http.db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::new(sn_modules::catalog::all()).unwrap()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: http.clock.clone(),
        env: EnvFallbacks::default(),
    });
    services.reload().await.unwrap();
    services.set_remna(Some(http.remna.clone()));
    Some(Http {
        state: AppState::new(ServerConfig::default(), services),
        ..http
    })
}

#[tokio::test]
async fn выделенный_срок_лендинга_приходит_в_кабинет_и_подарки() {
    let Some(h) = with_gifts().await else { return };
    let owner = h.owner().await;
    h.tariff().await;
    let client = h.client(5_094_207_311).await;
    let token = h.client_token(client).await;
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/gifts",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, catalog) = h.get(CATALOG, &token).await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    assert_eq!(catalog["featured"], Value::Null);
    assert_eq!(catalog["tariffs"].as_array().unwrap().len(), 1);
    let (status, gifts) = h.get(GIFTS, &token).await;
    assert_eq!(status, StatusCode::OK, "{gifts}");
    assert_eq!(gifts["featured"], Value::Null);
    assert_eq!(gifts["offers"].as_array().unwrap().len(), 1);

    for term in [json!({ "months": 3 }), json!({ "days": 7 })] {
        let (status, saved) = h
            .write(
                Method::PUT,
                LANDING,
                &owner,
                json!({ "blocks": [{ "kind": "plans", "on": false, "featured": term }] }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        let (_, catalog) = h.get(CATALOG, &token).await;
        assert_eq!(catalog["featured"], term, "{catalog}");
        let (_, gifts) = h.get(GIFTS, &token).await;
        assert_eq!(gifts["featured"], term, "{gifts}");
    }

    let (status, saved) = h
        .write(Method::PUT, LANDING, &owner, json!({ "blocks": [] }))
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (_, catalog) = h.get(CATALOG, &token).await;
    assert_eq!(catalog["featured"], Value::Null);
    let (_, gifts) = h.get(GIFTS, &token).await;
    assert_eq!(gifts["featured"], Value::Null);
    h.db.cleanup().await;
}
