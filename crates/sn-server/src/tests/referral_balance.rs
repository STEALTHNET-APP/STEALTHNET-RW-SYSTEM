use super::*;
use sn_domain::format;
use sn_domain::money::Money;

const ADDRESS: &str = "TJRyWwFs9wTFGZg3JbrVriFbNfCug5tDeC";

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

async fn named(h: &Http, telegram_id: i64, name: &str) -> ClientId {
    h.services()
        .clients()
        .ensure_telegram(
            &TelegramProfile {
                id: telegram_id,
                username: Some(format!("u{telegram_id}")),
                first_name: Some(name.into()),
                last_name: None,
                language_code: Some("ru".into()),
                is_premium: false,
            },
            RegistrationSource::Bot,
            None,
        )
        .await
        .unwrap()
        .0
        .id
}

fn usd(minor: i64) -> Value {
    json!({ "minor": minor, "currency": "USD" })
}

fn shown(minor: i64) -> String {
    format::money(Money::new(minor, Currency::Usd))
}

async fn post(h: &Http, client: ClientId, token: &str, body: Value) -> (StatusCode, Value) {
    h.write(
        Method::POST,
        &format!("/api/admin/clients/{}/referrals/balance", client.0),
        token,
        body,
    )
    .await
}

async fn adjust(
    h: &Http,
    client: ClientId,
    token: &str,
    minor: i64,
    request: Uuid,
    notify: bool,
) -> (StatusCode, Value) {
    post(
        h,
        client,
        token,
        json!({
            "delta": usd(minor),
            "reason": "Бонус за обзор на канале",
            "request_id": request,
            "notify": notify,
        }),
    )
    .await
}

async fn referral_module(h: &Http, owner: &str, enabled: bool) {
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/referral",
            owner,
            json!({ "enabled": enabled }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn notices(h: &Http, client: ClientId) -> Vec<Value> {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT payload -> 'params' FROM jobs WHERE payload ->> 'template' = 'referral_admin_credit' \
         AND (payload ->> 'client_id')::bigint = $1 ORDER BY id",
    )
    .bind(client.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn money_of(h: &Http, client: ClientId, token: &str) -> Value {
    let (status, body) = h
        .get(&format!("/api/admin/clients/{}/referrals", client.0), token)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["money"].clone()
}

fn field(item: &Value, key: &str) -> Option<(String, String)> {
    item["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == key)
        .map(|f| {
            (
                f["label"].as_str().unwrap_or_default().to_string(),
                f["value"].as_str().unwrap().to_string(),
            )
        })
}

fn pair(label: &str, value: &str) -> Option<(String, String)> {
    Some((label.to_string(), value.to_string()))
}

#[tokio::test]
async fn реферальный_баланс_меняет_право_денег_и_повтор_не_удваивает() {
    let Some(h) = with_modules().await else {
        return;
    };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let viewer = h.admin("viewer@example.com", AdminRole::ReadOnly).await;
    referral_module(&h, &owner, true).await;
    let alice = named(&h, 8_300_001, "Алиса").await;

    let first = Uuid::new_v4();
    for token in [&support, &viewer] {
        let (status, _) = adjust(&h, alice, token, 30_000, first, true).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let (status, _, _) = h
        .send(
            Method::POST,
            &format!("/api/admin/clients/{}/referrals/balance", alice.0),
            None,
            Some(json!({ "delta": usd(100), "reason": "тест", "request_id": first })),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, body) = adjust(&h, alice, &owner, 30_000, first, true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "balance": usd(30_000), "repeated": false }));
    let (status, body) = adjust(&h, alice, &owner, 30_000, first, true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "balance": usd(30_000), "repeated": true }));
    assert_eq!(
        notices(&h, alice).await,
        vec![json!({ "amount": usd(30_000) })]
    );

    let (status, body) = adjust(&h, alice, &owner, 5_000, Uuid::new_v4(), false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["balance"], usd(35_000));
    assert_eq!(
        notices(&h, alice).await.len(),
        1,
        "без галочки клиенту не пишем"
    );

    let money = money_of(&h, alice, &owner).await;
    assert_eq!(money["manual"], usd(35_000), "{money}");
    assert_eq!(money["earned"], usd(0), "{money}");
    assert_eq!(money["balance"], usd(35_000), "{money}");
    assert_eq!(money["free"], usd(35_000), "{money}");
    assert!(money_of(&h, alice, &support).await.is_null());

    let (status, body) = adjust(&h, alice, &owner, -50_000, Uuid::new_v4(), true).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "referral.balance_not_enough");
    assert_eq!(
        body["error"]["message"],
        format!("Списать можно не больше {}", shown(35_000))
    );
    let (status, body) = adjust(&h, alice, &owner, -10_000, Uuid::new_v4(), true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "balance": usd(25_000), "repeated": false }));
    assert_eq!(
        notices(&h, alice).await.len(),
        1,
        "о списании клиенту не пишем"
    );

    let (status, summary) = h.get("/api/admin/m/referral/summary", &owner).await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(summary["manual"], usd(25_000), "{summary}");
    assert_eq!(summary["earned"], usd(0), "{summary}");
    assert_eq!(summary["balance"], usd(25_000), "{summary}");

    let (status, page) = h
        .get(
            &format!(
                "/api/admin/audit?client={}&action=client.referral_credited",
                alice.0
            ),
            &owner,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{page}");
    let bonus = items
        .iter()
        .find(|item| field(item, "amount") == pair("Начислено", &shown(30_000)))
        .unwrap_or_else(|| panic!("{page}"));
    assert_eq!(bonus["title"], "Начислено на реферальный баланс");
    assert_eq!(bonus["actor"]["email"], "owner@example.com");
    assert_eq!(
        field(bonus, "reason"),
        pair("Причина", "Бонус за обзор на канале")
    );
    assert_eq!(
        field(bonus, "balance"),
        pair("Стало на реферальном балансе", &shown(30_000))
    );
    assert_eq!(field(bonus, "notified"), pair("Клиенту сообщили", "да"));
    let quiet = items
        .iter()
        .find(|item| field(item, "amount") == pair("Начислено", &shown(5_000)))
        .unwrap_or_else(|| panic!("{page}"));
    assert_eq!(field(quiet, "notified"), pair("Клиенту сообщили", "нет"));

    let (status, page) = h
        .get(
            &format!(
                "/api/admin/audit?client={}&action=client.referral_debited",
                alice.0
            ),
            &owner,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let taken = &page["items"][0];
    assert_eq!(page["items"].as_array().unwrap().len(), 1, "{page}");
    assert_eq!(taken["title"], "Списано с реферального баланса");
    assert_eq!(field(taken, "amount"), pair("Списано", &shown(10_000)));
    assert_eq!(
        field(taken, "balance"),
        pair("Стало на реферальном балансе", &shown(25_000))
    );
    assert_eq!(field(taken, "notified"), None);

    let history = |token: &str| {
        let path = format!("/api/admin/clients/{}/history?limit=50", alice.0);
        let token = token.to_string();
        let h = &h;
        async move { h.get(&path, &token).await }
    };
    let (status, full) = history(&owner).await;
    assert_eq!(status, StatusCode::OK, "{full}");
    let items = full["items"].as_array().unwrap();
    let count = |action: &str| items.iter().filter(|i| i["action"] == action).count();
    assert_eq!(count("client.referral_credited"), 2, "{full}");
    assert_eq!(count("client.referral_debited"), 1, "{full}");
    assert!(
        !items
            .iter()
            .any(|i| i["kind"] == "balance_changed" && i["event"]["wallet"] == "referral"),
        "строка из журнала уже говорит о сумме: {full}"
    );
    assert_eq!(full["total"], items.len(), "{full}");

    let (status, cut) = history(&support).await;
    assert_eq!(status, StatusCode::OK, "{cut}");
    let items = cut["items"].as_array().unwrap();
    assert!(
        !items.iter().any(|i| i["action"]
            .as_str()
            .is_some_and(|a| a.starts_with("client.referral_"))),
        "{cut}"
    );
    assert_eq!(cut["total"], items.len(), "{cut}");
}

#[tokio::test]
async fn неверные_суммы_причины_и_выключенный_модуль_отклоняются() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    referral_module(&h, &owner, true).await;
    let boris = named(&h, 8_300_101, "Борис").await;

    let refused = |body: Value| {
        let h = &h;
        let owner = owner.clone();
        async move {
            let (status, body) = post(h, boris, &owner, body).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
            body["error"]["code"].as_str().unwrap().to_string()
        }
    };
    let request = |delta: Value, reason: &str| json!({ "delta": delta, "reason": reason, "request_id": Uuid::new_v4() });
    assert_eq!(
        refused(request(
            json!({ "minor": 1000, "currency": "RUB" }),
            "бонус"
        ))
        .await,
        "balance.currency"
    );
    assert_eq!(
        refused(request(usd(0), "бонус")).await,
        "referral.balance_amount"
    );
    assert_eq!(
        refused(request(usd(100_000_001), "бонус")).await,
        "referral.balance_amount"
    );
    assert_eq!(
        refused(request(usd(-100_000_001), "бонус")).await,
        "referral.balance_amount"
    );
    assert_eq!(
        refused(request(usd(1000), "   ")).await,
        "referral.balance_reason"
    );
    assert_eq!(
        refused(request(usd(1000), &"а".repeat(301))).await,
        "referral.balance_reason"
    );
    assert_eq!(
        refused(request(usd(-1000), "списать с пустого")).await,
        "referral.balance_not_enough"
    );

    let (status, body) = post(&h, boris, &owner, request(usd(1000), &"а".repeat(300))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = post(
        &h,
        ClientId(987_654_321),
        &owner,
        request(usd(1000), "бонус"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    referral_module(&h, &owner, false).await;
    assert_eq!(
        refused(request(usd(1000), "бонус")).await,
        "referral.disabled"
    );
    let (status, section) = h
        .get(&format!("/api/admin/clients/{}/referrals", boris.0), &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{section}");
    assert_eq!(section["module_enabled"], false);
    assert_eq!(section["money"]["balance"], usd(1000));
}

#[tokio::test]
async fn начисленное_вручную_переводится_и_выводится_как_бонусы() {
    let Some(h) = with_modules().await else {
        return;
    };
    let owner = h.owner().await;
    referral_module(&h, &owner, true).await;
    let vera = named(&h, 8_300_201, "Вера").await;
    let (status, body) = adjust(&h, vera, &owner, 30_000, Uuid::new_v4(), false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let token = h.client_token(vera).await;

    let (status, moved) = h
        .write(
            Method::POST,
            "/api/client/m/referral/transfers",
            &token,
            json!({ "amount": "50", "request_id": Uuid::new_v4() }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(moved["referral_balance"], usd(25_000), "{moved}");
    assert_eq!(moved["balance"], usd(5_000), "{moved}");

    let (status, asked) = h
        .write(
            Method::POST,
            "/api/client/m/referral/withdrawals",
            &token,
            json!({ "amount": "100", "method": "usdt_trc20", "details": ADDRESS }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{asked}");
    assert_eq!(asked["status"], "pending", "{asked}");
    let (status, paid) = h
        .write(
            Method::POST,
            &format!(
                "/api/admin/m/referral/withdrawals/{}/decision",
                asked["id"].as_i64().unwrap()
            ),
            &owner,
            json!({ "decision": "paid" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{paid}");
    assert_eq!(paid["status"], "paid", "{paid}");

    let money = money_of(&h, vera, &owner).await;
    assert_eq!(money["balance"], usd(15_000), "{money}");
    assert_eq!(money["manual"], usd(30_000), "{money}");
    assert_eq!(money["withdrawn"], usd(10_000), "{money}");
    assert_eq!(money["transferred"], usd(5_000), "{money}");
    assert_eq!(money["earned"], usd(0), "{money}");

    {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query(
            "INSERT INTO referral_withdrawals (client_id, amount_minor, currency, method, method_title, details) \
             VALUES ($1, 12000, 'USD', 'usdt_trc20', 'USDT TRC20', $2)",
        )
        .bind(vera.0)
        .bind(ADDRESS)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let money = money_of(&h, vera, &owner).await;
    assert_eq!(money["balance"], usd(15_000), "{money}");
    assert_eq!(money["free"], usd(3_000), "{money}");
    let (status, body) = adjust(&h, vera, &owner, -5_000, Uuid::new_v4(), false).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        body["error"]["message"],
        format!("Списать можно не больше {}", shown(3_000)),
        "деньги заявки, которая ещё удерживается, не списываются"
    );
    let (status, body) = adjust(&h, vera, &owner, -3_000, Uuid::new_v4(), false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["balance"], usd(12_000));
}
