use super::*;
use sn_domain::format;
use sn_domain::money::Money;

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

async fn fund(h: &Http, owner: &str, client: ClientId, minor: i64) {
    let (status, body) = h
        .write(
            Method::POST,
            &format!("/api/admin/clients/{}/balance", client.0),
            owner,
            json!({ "delta": usd(minor), "comment": "остаток из старой панели", "idempotency_key": Uuid::new_v4().to_string() }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn send(
    h: &Http,
    client: ClientId,
    token: &str,
    amount: Value,
    reason: &str,
    request: Uuid,
) -> (StatusCode, Value) {
    h.write(
        Method::POST,
        &format!("/api/admin/clients/{}/referrals/from-main", client.0),
        token,
        json!({ "amount": amount, "reason": reason, "request_id": request }),
    )
    .await
}

async fn money_of(h: &Http, client: ClientId, token: &str) -> Value {
    let (status, body) = h
        .get(&format!("/api/admin/clients/{}/referrals", client.0), token)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["money"].clone()
}

async fn count(h: &Http, sql: &str, client: ClientId) -> i64 {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query_scalar(sql)
        .bind(client.0)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn moves(h: &Http, client: ClientId) -> i64 {
    count(
        h,
        "SELECT count(*) FROM balance_entries WHERE client_id = $1 \
         AND kind IN ('main_to_referral_out', 'main_to_referral_in')",
        client,
    )
    .await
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
async fn перевод_с_основного_на_реферальный_одной_операцией_и_один_раз() {
    let Some(h) = with_modules().await else {
        return;
    };
    let owner = h.owner().await;
    let cashier = custom(
        &h,
        &owner,
        "cashier@example.com",
        json!(["clients_read", "clients_write", "support", "money"]),
    )
    .await;
    let support = custom(
        &h,
        &owner,
        "helper@example.com",
        json!(["clients_read", "clients_write", "support"]),
    )
    .await;
    let viewer = h.admin("viewer@example.com", AdminRole::ReadOnly).await;
    referral_module(&h, &owner, true).await;
    let alice = named(&h, 8_310_001, "Алиса").await;
    let boris = named(&h, 8_310_002, "Борис").await;
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/clients/{}/referrer", alice.0),
            &owner,
            json!({ "referrer_id": boris.0 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    fund(&h, &owner, alice, 120_000).await;

    let money = money_of(&h, alice, &cashier).await;
    assert_eq!(money["main_balance"], usd(120_000), "{money}");
    assert_eq!(money["balance"], usd(0), "{money}");
    assert!(money_of(&h, alice, &support).await.is_null());

    let first = Uuid::new_v4();
    for token in [&support, &viewer] {
        let (status, _) = send(
            &h,
            alice,
            token,
            usd(80_000),
            "Бонусы из старой панели",
            first,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let (status, _, _) = h
        .send(
            Method::POST,
            &format!("/api/admin/clients/{}/referrals/from-main", alice.0),
            None,
            Some(json!({ "amount": usd(100), "reason": "тест", "request_id": first })),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(moves(&h, alice).await, 0);

    let (status, body) = send(
        &h,
        alice,
        &cashier,
        usd(80_000),
        "Бонусы из старой панели",
        first,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "balance": usd(40_000), "referral_balance": usd(80_000), "repeated": false })
    );
    let (status, body) = send(
        &h,
        alice,
        &cashier,
        usd(80_000),
        "Бонусы из старой панели",
        first,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "balance": usd(40_000), "referral_balance": usd(80_000), "repeated": true })
    );
    assert_eq!(moves(&h, alice).await, 2);

    let twice = Uuid::new_v4();
    let (one, two) = tokio::join!(
        send(&h, alice, &cashier, usd(1_000), "Двойное нажатие", twice),
        send(&h, alice, &cashier, usd(1_000), "Двойное нажатие", twice),
    );
    assert_eq!(one.0, StatusCode::OK, "{}", one.1);
    assert_eq!(two.0, StatusCode::OK, "{}", two.1);
    let fresh: Vec<bool> = [&one.1, &two.1]
        .iter()
        .map(|b| b["repeated"] == false)
        .collect();
    assert_eq!(
        fresh.iter().filter(|f| **f).count(),
        1,
        "{} {}",
        one.1,
        two.1
    );
    assert_eq!(moves(&h, alice).await, 4);

    let (status, body) = send(
        &h,
        alice,
        &cashier,
        usd(50_000),
        "Больше, чем есть",
        Uuid::new_v4(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "referral.main_not_enough");
    assert_eq!(
        body["error"]["message"],
        format!("На основном балансе только {}", shown(39_000))
    );
    assert_eq!(moves(&h, alice).await, 4);

    let money = money_of(&h, alice, &owner).await;
    assert_eq!(money["main_balance"], usd(39_000), "{money}");
    assert_eq!(money["balance"], usd(81_000), "{money}");
    assert_eq!(money["free"], usd(81_000), "{money}");
    assert_eq!(money["from_main"], usd(81_000), "{money}");
    assert_eq!(money["earned"], usd(0), "{money}");
    assert_eq!(money["manual"], usd(0), "{money}");
    let (status, card) = h
        .get(&format!("/api/admin/clients/{}", alice.0), &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["balance"], usd(39_000), "{card}");
    assert_eq!(card["referral_balance"], usd(81_000), "{card}");

    assert_eq!(
        count(
            &h,
            "SELECT count(*) FROM payments WHERE client_id = $1",
            alice
        )
        .await,
        0,
        "перевод не оплата и не пополнение"
    );
    assert_eq!(
        count(
            &h,
            "SELECT count(*) FROM referral_credits WHERE referrer_id = $1",
            boris
        )
        .await,
        0,
        "пригласившему за перевод ничего не начисляется"
    );
    assert_eq!(money_of(&h, boris, &owner).await["earned"], usd(0));
    let (status, summary) = h.get("/api/admin/m/referral/summary", &owner).await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(summary["earned"], usd(0), "{summary}");
    assert_eq!(summary["manual"], usd(0), "{summary}");

    let (status, page) = h
        .get(
            &format!(
                "/api/admin/audit?client={}&action=client.referral_from_main",
                alice.0
            ),
            &owner,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{page}");
    let big = items
        .iter()
        .find(|item| field(item, "amount") == pair("Переведено", &shown(80_000)))
        .unwrap_or_else(|| panic!("{page}"));
    assert_eq!(
        big["title"],
        "Переведено с основного баланса на реферальный"
    );
    assert_eq!(big["actor"]["email"], "cashier@example.com");
    assert_eq!(
        field(big, "reason"),
        pair("Причина", "Бонусы из старой панели")
    );
    assert_eq!(
        big["changes"],
        json!([
            { "label": "Основной баланс", "before": shown(120_000), "after": shown(40_000) },
            { "label": "Реферальный баланс", "before": shown(0), "after": shown(80_000) },
        ]),
        "{big}"
    );

    let history = |token: &str| {
        let path = format!("/api/admin/clients/{}/history?limit=50", alice.0);
        let token = token.to_string();
        let h = &h;
        async move { h.get(&path, &token).await }
    };
    let (status, full) = history(&owner).await;
    assert_eq!(status, StatusCode::OK, "{full}");
    let items = full["items"].as_array().unwrap();
    let moved: Vec<&Value> = items
        .iter()
        .filter(|i| i["action"] == "client.referral_from_main")
        .collect();
    assert_eq!(moved.len(), 2, "{full}");
    assert!(
        !items.iter().any(|i| i["kind"] == "balance_changed"
            && i["event"]["kind"]
                .as_str()
                .is_some_and(|k| k.starts_with("main_to_referral"))),
        "строка из журнала уже говорит о переводе: {full}"
    );
    assert_eq!(full["total"], items.len(), "{full}");
    let (status, cut) = history(&support).await;
    assert_eq!(status, StatusCode::OK, "{cut}");
    let items = cut["items"].as_array().unwrap();
    assert!(
        !items
            .iter()
            .any(|i| i["action"] == "client.referral_from_main"
                || (i["kind"] == "balance_changed")),
        "{cut}"
    );
}

#[tokio::test]
async fn перевод_с_основного_отклоняет_неверное_и_ничего_не_трогает() {
    let Some(h) = with_modules().await else {
        return;
    };
    let owner = h.owner().await;
    referral_module(&h, &owner, true).await;
    let vera = named(&h, 8_310_101, "Вера").await;

    let refused = |amount: Value, reason: String| {
        let h = &h;
        let owner = owner.clone();
        async move {
            let (status, body) = send(h, vera, &owner, amount, &reason, Uuid::new_v4()).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
            (
                body["error"]["code"].as_str().unwrap().to_string(),
                body["error"]["message"].as_str().unwrap().to_string(),
            )
        }
    };
    let (code, message) = refused(usd(1_000), "бонусы".into()).await;
    assert_eq!(code, "referral.main_not_enough");
    assert_eq!(message, "На основном балансе нет денег");

    fund(&h, &owner, vera, 10_000).await;
    assert_eq!(
        refused(json!({ "minor": 1000, "currency": "RUB" }), "бонусы".into())
            .await
            .0,
        "balance.currency"
    );
    for minor in [0, -1_000, 100_000_001] {
        assert_eq!(
            refused(usd(minor), "бонусы".into()).await.0,
            "referral.balance_amount"
        );
    }
    assert_eq!(
        refused(usd(1_000), "   ".into()).await.0,
        "referral.balance_reason"
    );
    assert_eq!(
        refused(usd(1_000), "а".repeat(301)).await.0,
        "referral.balance_reason"
    );
    assert_eq!(
        refused(usd(10_001), "бонусы".into()).await.0,
        "referral.main_not_enough"
    );
    let (status, _) = send(
        &h,
        ClientId(987_654_321),
        &owner,
        usd(1_000),
        "бонусы",
        Uuid::new_v4(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    referral_module(&h, &owner, false).await;
    assert_eq!(
        refused(usd(1_000), "бонусы".into()).await.0,
        "referral.disabled"
    );
    assert_eq!(moves(&h, vera).await, 0);
    let (status, card) = h
        .get(&format!("/api/admin/clients/{}", vera.0), &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["balance"], usd(10_000), "{card}");
    assert_eq!(card["referral_balance"], usd(0), "{card}");

    referral_module(&h, &owner, true).await;
    {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query(
            "CREATE FUNCTION refuse_referral_in() RETURNS trigger LANGUAGE plpgsql AS $$ \
             BEGIN IF NEW.kind = 'main_to_referral_in' THEN RAISE EXCEPTION 'сбой зачисления'; END IF; \
             RETURN NEW; END $$",
        )
        .execute(conn.conn())
        .await
        .unwrap();
        sqlx::query(
            "CREATE TRIGGER refuse_referral_in BEFORE INSERT ON balance_entries \
             FOR EACH ROW EXECUTE FUNCTION refuse_referral_in()",
        )
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let broken = Uuid::new_v4();
    let (status, body) = send(&h, vera, &owner, usd(4_000), "бонусы", broken).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_eq!(
        moves(&h, vera).await,
        0,
        "списание откатилось вместе с зачислением"
    );
    let (status, card) = h
        .get(&format!("/api/admin/clients/{}", vera.0), &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["balance"], usd(10_000), "{card}");
    assert_eq!(card["referral_balance"], usd(0), "{card}");
    {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query("DROP TRIGGER refuse_referral_in ON balance_entries")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let (status, body) = send(&h, vera, &owner, usd(4_000), "бонусы", broken).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "balance": usd(6_000), "referral_balance": usd(4_000), "repeated": false }),
        "после сбоя тот же запрос проходит заново, а не считается повтором"
    );
    let (status, body) = send(
        &h,
        vera,
        &owner,
        usd(6_000),
        &"а".repeat(300),
        Uuid::new_v4(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "balance": usd(0), "referral_balance": usd(10_000), "repeated": false })
    );
}
