use super::mini_account::{Letters, local_smtp, mini_http};
use super::*;
use sn_domain::module::ModuleId;
use sn_payments::{
    ClientLabel, Invoice, InvoiceRequest, PayMethod, PaymentError, PaymentProvider, PaymentResult,
    ProviderConfig, WebhookOutcome, WebhookRequest,
};
use sn_services::settings::ModuleConfigUpdate;

pub(super) async fn mail(h: &Http) -> Letters {
    let (port, letters) = local_smtp().await;
    let admin = h
        .services()
        .auth()
        .upsert_owner("owner@example.com", PASSWORD)
        .await
        .unwrap()
        .0;
    let config = json!({
        "transport": "smtp",
        "smtp_host": "127.0.0.1",
        "smtp_port": port,
        "security": "none",
        "from_email": "robot@example.com",
        "login": "password",
    });
    let ops = h.services().settings_ops();
    ops.update_module_config(
        ModuleId::Mail,
        &ModuleConfigUpdate {
            config: config.as_object().unwrap().clone(),
            clear: Vec::new(),
        },
        admin,
    )
    .await
    .unwrap();
    ops.toggle_module(ModuleId::Mail, true, admin)
        .await
        .unwrap();
    letters
}

#[tokio::test]
async fn по_умолчанию_покупка_без_регистрации_закрыта_и_её_условия_проверяются() {
    let Some(h) = mini_http().await else { return };
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(site["client_access"]["guest_buy"], false);
    let cart = json!({
        "tariff_id": 1,
        "period_id": 1,
        "email": "new@example.com",
        "provider": "cryptopay",
    });
    for path in ["/api/public/buy", "/api/public/buy/quote"] {
        let (status, _, body) = h.send(Method::POST, path, None, Some(cart.clone())).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"]["code"], "guest_buy.off");
    }
    mail(&h).await;
    let token = h.owner().await;
    let (_, mut access) = h.get("/api/admin/settings/client_access", &token).await;
    assert_eq!(access["guest_buy"], false);
    access["guest_buy"] = json!(true);
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/settings/client_access",
            &token,
            access.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "settings.guest_buy");
    access.as_object_mut().unwrap().remove("guest_buy");
    let (status, _) = h
        .write(
            Method::PUT,
            "/api/admin/settings/client_access",
            &token,
            access,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn чужой_и_несуществующий_заказ_отвечают_одинаково() {
    let Some(h) = mini_http().await else { return };
    let mut answers = Vec::new();
    for order in [Uuid::new_v4(), Uuid::from_u128(1)] {
        for (method, tail, body) in [
            (Method::GET, "", None),
            (Method::POST, "/resend", None),
            (
                Method::PUT,
                "/email",
                Some(json!({ "email": "thief@example.com" })),
            ),
        ] {
            let path = format!("/api/public/buy/orders/{order}{tail}");
            let (status, headers, body) = h.send(method, &path, None, body).await;
            assert!(headers.get(header::SET_COOKIE).is_none());
            answers.push((status, body["error"].clone()));
        }
    }
    assert!(answers.iter().all(|answer| *answer == answers[0]));
    assert_eq!(answers[0].1["code"], "guest_buy.not_found");
}

#[tokio::test]
async fn повтор_по_почте_и_вход_не_раскрывают_почту() {
    let Some(h) = mini_http().await else { return };
    mail(&h).await;
    let mut answers = Vec::new();
    for email in ["owner@example.com", "nobody@example.com"] {
        let (status, headers, body) = h
            .send(
                Method::POST,
                "/api/public/buy/resend",
                None,
                Some(json!({ "email": email })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(headers.get(header::SET_COOKIE).is_none());
        answers.push(body);
    }
    assert_eq!(answers[0], answers[1]);
    let (status, headers, body) = h
        .send(
            Method::POST,
            "/api/public/buy/enter",
            None,
            Some(json!({ "token": "0".repeat(64) })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "guest_buy.link");
    assert!(headers.get(header::SET_COOKIE).is_none());
    let (status, _, _) = h
        .send(Method::GET, "/api/client/guest-purchases", None, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

pub(super) const KASSA: &str = "kassa";

pub(super) struct Kassa;

#[async_trait::async_trait]
impl PaymentProvider for Kassa {
    fn id(&self) -> &'static str {
        KASSA
    }

    fn title(&self) -> &'static str {
        "Касса"
    }

    fn client_label(&self, _currency: Currency, _config: &ProviderConfig) -> ClientLabel {
        ClientLabel {
            title: "Банковская карта",
            hint: "Тестовая касса",
        }
    }

    fn currencies(&self) -> &'static [Currency] {
        &Currency::ALL
    }

    fn methods(&self, _currency: Currency) -> Vec<PayMethod> {
        vec![
            PayMethod::new("sbp", "СБП", "Через приложение банка"),
            PayMethod::new("card", "Банковская карта", "Visa, Mastercard, МИР"),
        ]
    }

    fn enabled_by_default(&self) -> bool {
        true
    }

    async fn create_invoice(
        &self,
        _config: &ProviderConfig,
        request: &InvoiceRequest,
    ) -> PaymentResult<Invoice> {
        Ok(Invoice {
            pay_url: format!("https://pay.example.com/{}", request.payment_public_id),
            external_id: Some(format!("k-{}", request.payment_id)),
            expires_at: None,
            payload: json!({}),
        })
    }

    async fn parse_webhook(
        &self,
        _config: &ProviderConfig,
        _request: &WebhookRequest,
    ) -> PaymentResult<WebhookOutcome> {
        Err(PaymentError::BadSignature)
    }
}

async fn shop() -> Option<(Http, (i64, i64))> {
    shop_with(
        start(),
        vec![Arc::new(sn_modules::catalog::mail::MailModule)],
        ServerConfig {
            public_url: Some("https://panel.example.com".into()),
            ..ServerConfig::default()
        },
    )
    .await
}

pub(super) async fn shop_with(
    now: DateTime<Utc>,
    modules: Vec<Arc<dyn sn_modules::Module>>,
    config: ServerConfig,
) -> Option<(Http, (i64, i64))> {
    let db = test_store().await?;
    let clock = Arc::new(FixedClock::new(now));
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::new(vec![Arc::new(Kassa)])),
        modules: Arc::new(ModuleRegistry::new(modules).unwrap()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: clock.clone(),
        env: EnvFallbacks::default(),
    });
    let remna = Arc::new(FakeRemnawave::new());
    remna.set_squads(vec![InternalSquad {
        uuid: Uuid::from_u128(1),
        name: "Основной".into(),
        view_position: 0,
        info: SquadInfo::default(),
        inbounds: Vec::new(),
    }]);
    let h = Http {
        db,
        state: AppState::new(config, services),
        clock,
        remna,
    };
    h.services().reload().await.unwrap();
    mail(&h).await;
    let pick = {
        let mut conn = h.services().store().conn().await.unwrap();
        let access = sn_domain::settings::ClientAccess {
            guest_buy: true,
            ..Default::default()
        };
        conn.settings()
            .set_as(keys::CLIENT_ACCESS, &access, None)
            .await
            .unwrap();
        conn.settings()
            .set(keys::PUBLIC_URL, &json!("https://panel.example.com"), None)
            .await
            .unwrap();
        let category = conn
            .tariffs()
            .create_category(&NewCategory {
                name: "Тарифы".into(),
                sort: 0,
                visible: true,
            })
            .await
            .unwrap();
        let period = |days, usd, sort| NewPeriod {
            id: None,
            traffic_limit_bytes: None,
            days,
            prices: CurrencyPrices {
                usd: Some(usd),
                rub: Some(usd * 80),
            },
            stars: None,
            sort,
            active: true,
        };
        let periods = vec![
            period(30, 299, 0),
            period(90, 799, 1),
            period(365, 2_499, 2),
        ];
        let tariff = conn
            .tariffs()
            .create(&NewTariff {
                traffic_addon: None,
                category_id: category.id,
                name: "Стандарт".into(),
                description: None,
                on_sale: true,
                sort: 0,
                devices: DevicePolicy {
                    included: 5,
                    extra: None,
                },
                traffic: TrafficPolicy::UNLIMITED,
                squads: vec![SquadId(Uuid::from_u128(1))],
                external_squad: None,
                periods,
            })
            .await
            .unwrap();
        (tariff.id.0, tariff.periods[1].id.0)
    };
    h.services().reload().await.unwrap();
    h.services().set_remna(Some(h.remna.clone()));
    Some((h, pick))
}

#[tokio::test]
async fn заказ_открывает_только_кука_браузера_и_её_не_видно_в_ответе() {
    let Some((h, (tariff, period))) = shop().await else {
        return;
    };
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(site["client_access"]["guest_buy"], true);
    let (status, _, quote) = h
        .send(
            Method::POST,
            "/api/public/buy/quote",
            None,
            Some(json!({ "tariff_id": tariff, "period_id": period })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{quote}");
    assert_eq!(quote["methods"][0]["provider"], KASSA);
    let (status, headers, body) = h
        .send(
            Method::POST,
            "/api/public/buy",
            None,
            Some(json!({
                "tariff_id": tariff,
                "period_id": period,
                "email": "new@example.com",
                "provider": KASSA,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let cookie = headers[header::SET_COOKIE].to_str().unwrap().to_string();
    for part in ["HttpOnly", "Secure", "SameSite=Lax", "Path=/api/public/buy"] {
        assert!(cookie.contains(part), "{cookie}");
    }
    let pair = cookie.split(';').next().unwrap().to_string();
    let secret = pair.split_once('=').unwrap().1;
    assert!(!body.to_string().contains(secret));
    let path = format!(
        "/api/public/buy/orders/{}",
        body["order_id"].as_str().unwrap()
    );
    let (status, _, _) = h.send(Method::GET, &path, None, None).await;
    assert_ne!(status, StatusCode::OK);
    let request = Request::builder()
        .uri(&path)
        .header(header::COOKIE, pair)
        .body(Body::empty())
        .unwrap();
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    let view = body_json(response).await;
    assert_eq!(view["state"], "waiting");
    assert!(view["key"].is_null());
}
