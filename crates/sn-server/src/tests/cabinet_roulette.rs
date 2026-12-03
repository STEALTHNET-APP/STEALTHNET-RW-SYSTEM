use super::*;
use crate::extract::{CLIENT_COOKIE, CROSS_SITE};

const STATE: &str = "/api/client/m/roulette/state";
const SPIN: &str = "/api/client/m/roulette/spin";

async fn with_roulette() -> Option<Http> {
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

async fn from_cabinet(
    h: &Http,
    method: Method,
    path: &str,
    token: &str,
    site: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::COOKIE, format!("{CLIENT_COOKIE}={token}"))
        .header("sec-fetch-site", site);
    let request = match body {
        Some(body) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    (status, body_json(response).await)
}

async fn roulette_on(h: &Http, owner: &str, enabled: bool) {
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/roulette",
            owner,
            json!({ "enabled": enabled }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn рулетка_крутится_из_кабинета_по_тем_же_правилам() {
    let Some(h) = with_roulette().await else {
        return;
    };
    let owner = h.owner().await;
    roulette_on(&h, &owner, true).await;
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/m/roulette/settings",
            &owner,
            json!({
                "sectors": [
                    { "prize": { "kind": "balance", "amount": "1.25" }, "weight": 1 },
                    { "prize": { "kind": "empty" }, "weight": 0 }
                ],
                "free_every_days": 3,
                "free_for": "all",
                "per_purchase": false,
                "budget": { "period": "week", "balance": "10" }
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let client = h.client(5_093_118_969).await;
    let token = h.client_token(client).await;
    let (status, state) = from_cabinet(&h, Method::GET, STATE, &token, "same-origin", None).await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(state["ready"], true);
    assert_eq!(state["spins"]["total"], 1);
    let spin = || Some(json!({ "request_id": Uuid::new_v4() }));
    let (status, body) = from_cabinet(&h, Method::POST, SPIN, &token, "cross-site", spin()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], CROSS_SITE);
    let (status, won) = from_cabinet(&h, Method::POST, SPIN, &token, "same-origin", spin()).await;
    assert_eq!(status, StatusCode::OK, "{won}");
    assert_eq!(won["spin"]["sector"], 0);
    assert_eq!(won["spin"]["prize"]["kind"], "balance");
    assert_eq!(won["state"]["spins"]["total"], 0);
    let (status, body) = from_cabinet(&h, Method::POST, SPIN, &token, "same-origin", spin()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "roulette.no_spins");
    roulette_on(&h, &owner, false).await;
    let (status, body) = from_cabinet(&h, Method::GET, STATE, &token, "same-origin", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "module.disabled");
    h.db.cleanup().await;
}
