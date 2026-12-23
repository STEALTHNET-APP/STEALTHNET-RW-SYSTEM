use super::leaving_tests::{call, exec, leaving_router, number, switch};
use super::tests::{FakeSender, admin, context_with, fast, owner, spawn_engine, tg_client};
use super::{Audience, store as broadcasts};
use crate::catalog::leaving;
use crate::catalog::leaving::surveys::body::{Body, Occasion, templates};
use crate::catalog::leaving::surveys::{Card, Said, Step, Target, act, run, store};
use crate::context::ModuleContext;
use crate::registry::ModuleRegistry;
use axum::Router;
use axum::http::{Request, StatusCode};
use sn_domain::access::{AdminRole, ClientChannel, ClientPrincipal, Permission};
use sn_domain::ids::{ClientId, SubscriptionId, TicketId};
use sn_domain::module::ModuleId;
use sn_store::Store;
use sn_store::testing::test_store;
use std::time::Duration;
use tower::ServiceExt;

fn sample() -> Body {
    templates().remove(0).body
}

async fn survey(store: &Store, occasion: Occasion) -> i64 {
    let mut conn = store.conn().await.unwrap();
    let id = store::create(&mut conn, "Опрос", occasion, 30, &sample())
        .await
        .unwrap();
    store::enable(&mut conn, id).await.unwrap();
    id
}

async fn renewal_off(ctx: &ModuleContext, client: ClientId, subscription: i64) -> bool {
    let mut tx = ctx.store.begin().await.unwrap();
    let noted = crate::catalog::leaving::surveys::after_renewal_off(
        &mut tx,
        client,
        SubscriptionId(subscription),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    noted
}

async fn state(store: &Store, client: ClientId) -> Vec<String> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar("SELECT state FROM survey_invites WHERE client_id = $1 ORDER BY id")
        .bind(client.0)
        .fetch_all(sn_store::Db::conn(&mut conn))
        .await
        .unwrap()
}

async fn invite_of(store: &Store, client: ClientId) -> Target {
    Target::Invite(
        number(
            store,
            &format!(
                "SELECT id FROM survey_invites WHERE client_id = {} ORDER BY id DESC LIMIT 1",
                client.0
            ),
        )
        .await,
    )
}

fn card(said: Said) -> Card {
    match said {
        Said::Ask(card) => *card,
        other => panic!("ждали вопрос, получили {other:?}"),
    }
}

fn pick(question: &str, option: &str) -> Step {
    Step::Answer {
        question: question.into(),
        options: vec![option.into()],
        words: None,
    }
}

fn write(question: &str, words: &str) -> Step {
    Step::Answer {
        question: question.into(),
        options: Vec::new(),
        words: Some(words.into()),
    }
}

#[tokio::test]
async fn опрос_приходит_после_отключения_автопродления_и_отвечается_по_шагам() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    switch(store, true, 48).await;
    let client = tg_client(store, 7100).await;
    assert!(!renewal_off(&ctx, client, 1).await);
    let id = survey(store, Occasion::RenewalOff).await;
    assert!(renewal_off(&ctx, client, 1).await);
    assert_eq!(run(&ctx).await.unwrap(), 1);
    assert_eq!(state(store, client).await, ["open"]);
    assert_eq!(
        number(
            store,
            "SELECT count(*) FROM broadcast_recipients r JOIN survey_batches b USING (broadcast_id) \
             WHERE r.state = 'pending' AND r.chat_id = 7100"
        )
        .await,
        1
    );
    assert_eq!(run(&ctx).await.unwrap(), 0);

    let target = invite_of(store, client).await;
    let first = card(act(&ctx, client, target, Step::Look).await.unwrap());
    assert_eq!((first.number, first.total), (1, 3));
    let same = card(
        act(
            &ctx,
            client,
            target,
            Step::Skip {
                question: "service".into(),
            },
        )
        .await
        .unwrap(),
    );
    assert_eq!(same.number, 1);
    let foreign = card(
        act(&ctx, client, target, pick("service", "s9"))
            .await
            .unwrap(),
    );
    assert_eq!(foreign.number, 1);
    let second = card(
        act(&ctx, client, target, pick("service", "s4"))
            .await
            .unwrap(),
    );
    assert_eq!(second.question.key, "likes");
    let again = card(
        act(&ctx, client, target, pick("service", "s1"))
            .await
            .unwrap(),
    );
    assert_eq!(again.number, 2);
    let marked = |option: &str| Step::Pick {
        question: "likes".into(),
        option: option.into(),
    };
    for option in ["speed", "price", "speed", "places"] {
        act(&ctx, client, target, marked(option)).await.unwrap();
    }
    let third = card(
        act(
            &ctx,
            client,
            target,
            Step::Done {
                question: "likes".into(),
            },
        )
        .await
        .unwrap(),
    );
    assert_eq!(third.question.key, "improve");
    assert!(matches!(
        act(&ctx, client, target, write("improve", " Быстрее ")).await.unwrap(),
        Said::Thanks(text) if text == "Спасибо, ответы записаны."
    ));
    assert_eq!(
        act(&ctx, client, target, Step::Look).await.unwrap(),
        Said::Already
    );
    let mut conn = store.conn().await.unwrap();
    let counts = store::counts(&mut conn, id, None).await.unwrap();
    assert_eq!(counts.options[&("service".into(), "s4".into())], 1);
    assert_eq!(counts.options.len(), 3);
    assert!(
        !counts
            .options
            .contains_key(&("likes".into(), "speed".into()))
    );
    drop(conn);
    let stranger = tg_client(store, 7101).await;
    assert_eq!(
        act(&ctx, stranger, target, Step::Look).await.unwrap(),
        Said::Over
    );
    db.cleanup().await;
}

#[tokio::test]
async fn не_чаще_одного_опроса_в_срок_а_отказ_останавливает_все() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    switch(store, true, 48).await;
    survey(store, Occasion::RenewalOff).await;
    let client = tg_client(store, 7110).await;
    renewal_off(&ctx, client, 1).await;
    run(&ctx).await.unwrap();
    let target = invite_of(store, client).await;
    act(&ctx, client, target, pick("service", "s5"))
        .await
        .unwrap();
    exec(
        store,
        "UPDATE survey_invites SET state = 'done', finished_at = now()",
    )
    .await;
    renewal_off(&ctx, client, 2).await;
    assert_eq!(run(&ctx).await.unwrap(), 0);
    assert_eq!(state(store, client).await, ["done", "skipped"]);

    exec(
        store,
        "UPDATE survey_invites SET opened_at = now() - interval '31 days' WHERE state = 'done'",
    )
    .await;
    renewal_off(&ctx, client, 3).await;
    assert_eq!(run(&ctx).await.unwrap(), 1);
    let target = invite_of(store, client).await;
    assert_eq!(
        act(&ctx, client, target, Step::Later).await.unwrap(),
        Said::Declined
    );
    exec(
        store,
        "UPDATE survey_invites SET opened_at = now() - interval '40 days' WHERE opened_at IS NOT NULL",
    )
    .await;
    renewal_off(&ctx, client, 4).await;
    assert_eq!(run(&ctx).await.unwrap(), 0);

    let other = tg_client(store, 7111).await;
    assert_eq!(
        act(&ctx, other, Target::Invite(0), Step::Never)
            .await
            .unwrap(),
        Said::OptedOut
    );
    assert!(!renewal_off(&ctx, other, 5).await);
    exec(
        store,
        &format!(
            "INSERT INTO subscriptions (client_id, kind, expire_at) \
             VALUES ({}, 'paid', now() - interval '25 hours'), ({}, 'paid', now() - interval '25 hours')",
            other.0,
            tg_client(store, 7112).await.0
        ),
    )
    .await;
    assert_eq!(leaving::run(&ctx).await.unwrap().asked, 1);
    db.cleanup().await;
}

#[tokio::test]
async fn после_обращения_спрашивают_только_если_поддержка_отвечала() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    switch(store, true, 48).await;
    survey(store, Occasion::TicketClosed).await;
    let mut tickets = Vec::new();
    for (chat, answered, status) in [
        (7120, true, "closed"),
        (7121, false, "closed"),
        (7122, true, "open"),
    ] {
        let client = tg_client(store, chat).await;
        let ticket = number(
            store,
            &format!(
                "INSERT INTO tickets (client_id, channel, subject, status) VALUES ({}, 'bot', 'Вопрос', '{status}') RETURNING id",
                client.0
            ),
        )
        .await;
        if answered {
            exec(
                store,
                &format!("INSERT INTO ticket_messages (ticket_id, author, body) VALUES ({ticket}, 'support', 'Ответ')"),
            )
            .await;
        }
        let mut conn = store.conn().await.unwrap();
        assert!(
            leaving::surveys::after_ticket(&mut conn, client, TicketId(ticket))
                .await
                .unwrap()
        );
        tickets.push(client);
    }
    assert_eq!(run(&ctx).await.unwrap(), 0);
    exec(
        store,
        "UPDATE survey_invites SET due_at = now() - interval '1 minute'",
    )
    .await;
    assert_eq!(run(&ctx).await.unwrap(), 1);
    assert_eq!(state(store, tickets[0]).await, ["open"]);
    assert_eq!(state(store, tickets[1]).await, ["skipped"]);
    assert_eq!(state(store, tickets[2]).await, ["skipped"]);
    db.cleanup().await;
}

#[tokio::test]
async fn первая_покупка_считается_только_после_включения() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    switch(store, true, 24 * 90).await;
    let id = survey(store, Occasion::FirstPurchase).await;
    exec(
        store,
        &format!("UPDATE surveys SET enabled_at = now() - interval '31 days' WHERE id = {id}"),
    )
    .await;
    let mut people = Vec::new();
    for (chat, days) in [(7130, 30.5), (7131, 29.0), (7132, 40.0), (7133, 30.5)] {
        let client = tg_client(store, chat).await;
        exec(
            store,
            &format!(
                "INSERT INTO orders (client_id, kind, status, intent, quote, total_minor, currency, paid_at, created_at) \
                 VALUES ({}, 'new', 'paid', '{{}}', '{{}}', 100, 'USD', now() - interval '1 day' * {days}, now() - interval '1 day' * {days})",
                client.0
            ),
        )
        .await;
        people.push(client);
    }
    exec(
        store,
        &format!(
            "INSERT INTO orders (client_id, kind, status, intent, quote, total_minor, currency, paid_at, created_at) \
             VALUES ({}, 'new', 'paid', '{{}}', '{{}}', 100, 'USD', now() - interval '80 days', now() - interval '80 days')",
            people[3].0
        ),
    )
    .await;
    assert_eq!(run(&ctx).await.unwrap(), 1);
    assert_eq!(state(store, people[0]).await, ["open"]);
    for client in &people[1..] {
        assert!(state(store, *client).await.is_empty());
    }
    assert_eq!(run(&ctx).await.unwrap(), 0);
    db.cleanup().await;
}

#[tokio::test]
async fn после_почему_уходят_опрос_приходит_сразу_а_выключатель_у_вопроса_свой() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    owner(&db).await;
    let ctx = context_with(store, None, None);
    switch(store, true, 48).await;
    survey(store, Occasion::Leaving).await;
    let client = tg_client(store, 7140).await;
    exec(
        store,
        &format!(
            "INSERT INTO subscriptions (client_id, kind, expire_at) VALUES ({}, 'paid', now() - interval '25 hours')",
            client.0
        ),
    )
    .await;
    assert_eq!(leaving::run(&ctx).await.unwrap().asked, 1);
    let batch = number(store, "SELECT broadcast_id FROM leaving_asks").await;
    leaving::press(&ctx, client, batch, "price").await.unwrap();
    assert_eq!(run(&ctx).await.unwrap(), 1);
    assert_eq!(state(store, client).await, ["open"]);

    let router = leaving_router(&ctx);
    let who = admin(AdminRole::Owner);
    let body = serde_json::json!({ "enabled": false });
    let (status, view) = call(&router, &who, "PUT", "/switch", Some(body)).await;
    assert_eq!(
        (status, &view["why"]["enabled"]),
        (StatusCode::OK, &false.into())
    );
    exec(
        store,
        &format!(
            "INSERT INTO subscriptions (client_id, kind, expire_at) VALUES ({}, 'paid', now() - interval '25 hours')",
            tg_client(store, 7141).await.0
        ),
    )
    .await;
    assert_eq!(leaving::run(&ctx).await.unwrap().asked, 0);
    let (_, report) = call(&router, &who, "GET", "/report", None).await;
    assert_eq!(report["answered"], 1);
    db.cleanup().await;
}

fn body(title: &str, occasion: &str, body: &Body) -> serde_json::Value {
    serde_json::json!({ "title": title, "occasion": occasion, "days": 30, "body": body })
}

#[tokio::test]
async fn правка_после_ответов_не_трогает_начатое_и_собранное() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    owner(&db).await;
    let ctx = context_with(store, None, None);
    switch(store, true, 48).await;
    let id = survey(store, Occasion::RenewalOff).await;
    let client = tg_client(store, 7150).await;
    renewal_off(&ctx, client, 1).await;
    run(&ctx).await.unwrap();
    let target = invite_of(store, client).await;
    act(&ctx, client, target, pick("service", "s2"))
        .await
        .unwrap();

    let router = leaving_router(&ctx);
    let who = admin(AdminRole::Owner);
    let path = format!("/surveys/{id}");
    let mut next = sample();
    next.questions.remove(1);
    next.questions[0].options.remove(1);
    let (status, saved) = call(
        &router,
        &who,
        "PUT",
        &path,
        Some(body("Опрос", "renewal_off", &next)),
    )
    .await;
    assert_eq!((status, &saved["version"]), (StatusCode::OK, &2.into()));
    let old = card(act(&ctx, client, target, Step::Look).await.unwrap());
    assert_eq!((old.question.key.as_str(), old.total), ("likes", 3));
    let mut stale = body("Опрос", "renewal_off", &next);
    stale["version"] = 1.into();
    assert_eq!(
        call(&router, &who, "PUT", &path, Some(stale)).await.0,
        StatusCode::CONFLICT
    );
    let mut kind = sample();
    kind.questions[1].kind = leaving::surveys::Kind::Single;
    assert_eq!(
        call(
            &router,
            &who,
            "PUT",
            &path,
            Some(body("Опрос", "renewal_off", &kind))
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (_, report) = call(&router, &who, "GET", &format!("{path}/report"), None).await;
    let bad = report["questions"][0]["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["key"] == "s2")
        .unwrap()
        .clone();
    assert_eq!((&bad["count"], &bad["removed"]), (&1.into(), &true.into()));

    let (_, second) = call(
        &router,
        &who,
        "POST",
        "/surveys",
        Some(body("Второй", "renewal_off", &sample())),
    )
    .await;
    assert_eq!(second["enabled"], false);
    let (status, why) = call(
        &router,
        &who,
        "PUT",
        &format!("/surveys/{}/enabled", second["id"]),
        Some(serde_json::json!({ "enabled": true })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(why.to_string().contains("«Опрос»"));
    db.cleanup().await;
}

async fn file(router: &Router, who: &sn_domain::access::AdminPrincipal, path: &str) -> String {
    let mut request = Request::builder()
        .uri(path)
        .body(axum::body::Body::empty())
        .unwrap();
    request.extensions_mut().insert(who.clone());
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn права_и_файл_без_формул_и_чужих_имён() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    owner(&db).await;
    let ctx = context_with(store, None, None);
    switch(store, true, 48).await;
    let id = survey(store, Occasion::RenewalOff).await;
    let client = tg_client(store, 7160).await;
    renewal_off(&ctx, client, 1).await;
    run(&ctx).await.unwrap();
    let target = invite_of(store, client).await;
    act(&ctx, client, target, pick("service", "s5"))
        .await
        .unwrap();
    act(&ctx, client, target, pick("likes", "price"))
        .await
        .unwrap();
    act(
        &ctx,
        client,
        target,
        write("improve", "\u{200b} =HYPERLINK(\"https://example.com\")"),
    )
    .await
    .unwrap();

    let router = leaving_router(&ctx);
    let mut key = admin(AdminRole::Owner);
    key.api_key = Some(1);
    let mut reader = admin(AdminRole::Custom);
    reader.permissions = vec![Permission::ClientsRead];
    let mut sender = admin(AdminRole::Custom);
    sender.permissions = vec![Permission::Broadcast];
    let paths = [
        "/surveys".to_string(),
        format!("/surveys/{id}"),
        format!("/surveys/{id}/report"),
        format!("/surveys/{id}/people?question=improve"),
    ];
    for path in &paths {
        assert_eq!(
            call(&router, &reader, "GET", path, None).await.0,
            StatusCode::OK
        );
        for who in [&key, &sender] {
            assert_eq!(
                call(&router, who, "GET", path, None).await.0,
                StatusCode::FORBIDDEN
            );
        }
    }
    for (method, path, body) in [
        (
            "POST",
            "/surveys".to_string(),
            Some(body("Новый", "manual", &sample())),
        ),
        ("DELETE", format!("/surveys/{id}"), None),
        (
            "PUT",
            "/surveys/pause".to_string(),
            Some(serde_json::json!({ "days": 1 })),
        ),
    ] {
        assert_eq!(
            call(&router, &reader, method, &path, body).await.0,
            StatusCode::FORBIDDEN
        );
    }
    let export = format!("/surveys/{id}/export");
    let plain = file(&router, &reader, &export).await;
    assert!(plain.starts_with('\u{feff}'));
    assert!(!plain.contains("Имя") && !plain.contains("Тест"));
    assert!(plain.contains("'=HYPERLINK"));
    let full = file(&router, &admin(AdminRole::Owner), &export).await;
    assert!(full.contains("Имя") && full.contains("Тест"));
    assert_eq!(
        number(
            store,
            "SELECT count(*) FROM audit_log WHERE action = 'survey.exported'"
        )
        .await,
        2
    );
    db.cleanup().await;
}

#[tokio::test]
async fn кабинет_показывает_вопрос_записывает_ответ_и_закрыт_для_входа_оператора() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    switch(store, true, 48).await;
    let id = survey(store, Occasion::Manual).await;
    let client = tg_client(store, 7170).await;
    let registry = ModuleRegistry::new(crate::catalog::all()).unwrap();
    let router = registry
        .get(ModuleId::Leaving)
        .client_routes(ctx.clone())
        .unwrap();
    let ask = |method: &str, uri: &str, full: bool, body: Option<serde_json::Value>| {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .body(body.map_or_else(axum::body::Body::empty, |b| {
                axum::body::Body::from(b.to_string())
            }))
            .unwrap();
        request.extensions_mut().insert(ClientPrincipal {
            client_id: client,
            channel: ClientChannel::Cabinet,
            full_access: full,
            session_id: Some(1),
        });
        let router = router.clone();
        async move {
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            (status, super::tests::json_of(response).await)
        }
    };
    let (_, empty) = ask("GET", "/survey", true, None).await;
    assert!(empty["card"].is_null());
    let (_, hidden) = ask("GET", &format!("/survey?survey={id}"), false, None).await;
    assert!(hidden["card"].is_null());
    let (status, view) = ask("GET", &format!("/survey?survey={id}"), true, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (&view["card"]["number"], &view["card"]["row"]),
        (&1.into(), &true.into())
    );
    let invite = view["card"]["invite"].clone();
    let answer = serde_json::json!({ "invite": invite, "question": "service", "options": ["s3"] });
    assert_eq!(
        ask("POST", "/survey/answer", false, Some(answer.clone()))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (_, next) = ask("POST", "/survey/answer", true, Some(answer)).await;
    assert_eq!(next["card"]["question"], "likes");
    let (_, back) = ask("GET", "/survey", true, None).await;
    assert_eq!(back["card"]["number"], 2);
    let (_, gone) = ask(
        "POST",
        "/survey/later",
        true,
        Some(serde_json::json!({ "invite": invite })),
    )
    .await;
    assert!(gone["card"].is_null());
    let (_, after) = ask("GET", "/survey", true, None).await;
    assert!(after["card"].is_null());
    db.cleanup().await;
}

#[tokio::test]
async fn рассылка_с_опросом_пропускает_недавно_опрошенных_и_отбирает_ответивших() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    owner(&db).await;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    switch(store, true, 48).await;
    let id = survey(store, Occasion::Manual).await;
    let fresh = tg_client(store, 7180).await;
    let tired = tg_client(store, 7181).await;
    let refused = tg_client(store, 7182).await;
    act(&ctx, tired, Target::Survey(id), Step::Look)
        .await
        .unwrap();
    act(&ctx, refused, Target::Invite(0), Step::Never)
        .await
        .unwrap();

    let router = leaving_router(&ctx);
    let who = admin(AdminRole::Owner);
    let (status, view) = call(
        &router,
        &who,
        "POST",
        &format!("/surveys/{id}/skipped"),
        Some(serde_json::json!({ "audience": { "kind": "all" }, "channel": "bot" })),
    )
    .await;
    assert_eq!((status, &view["skipped"]), (StatusCode::OK, &2.into()));

    let mail = ModuleRegistry::new(crate::catalog::all())
        .unwrap()
        .get(ModuleId::Broadcast)
        .admin_routes(ctx.clone())
        .unwrap();
    let letter = |section: &str| {
        serde_json::json!({
            "channel": "bot", "text": "Ответьте на вопрос", "audience": { "kind": "all" },
            "buttons": [{ "text": "Ответить", "section": section }],
        })
    };
    assert_eq!(
        call(
            &mail,
            &who,
            "POST",
            "/broadcasts",
            Some(letter("survey:999"))
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (status, draft) = call(
        &mail,
        &who,
        "POST",
        "/broadcasts",
        Some(letter(&format!("survey:{id}"))),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{draft}");
    let engine = spawn_engine(&ctx, &sender, fast());
    let (status, _) = call(
        &mail,
        &who,
        "POST",
        &format!("/broadcasts/{}/send", draft["id"]),
        Some(serde_json::json!({ "at": null })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for _ in 0..200 {
        if !sender.sent().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    engine.stop().await;
    assert_eq!(sender.chats(), [7180]);
    assert_eq!(state(store, fresh).await, ["open"]);
    act(&ctx, fresh, Target::Survey(id), pick("service", "s1"))
        .await
        .unwrap();

    let audience = Audience::Survey {
        survey_id: id,
        question: "service".into(),
        option: Some("s1".into()),
        title: "1".into(),
    }
    .check()
    .unwrap();
    let mut conn = store.conn().await.unwrap();
    let now = crate::catalog::db_now(&mut conn).await.unwrap();
    let reach = broadcasts::reach(&mut conn, &audience, now).await.unwrap();
    assert_eq!(reach.recipients, 1);
    db.cleanup().await;
}

#[tokio::test]
async fn перенос_состояния_берёт_прежнее_включение_модуля() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    exec(
        store,
        "INSERT INTO module_states (module, enabled, updated_at) VALUES ('leaving', true, '2026-10-01 12:00+00')",
    )
    .await;
    exec(store, "DELETE FROM leaving_switch").await;
    let file = include_str!("../../../../sn-store/migrations/1759_surveys.sql");
    let start = file.find("INSERT INTO leaving_switch").unwrap();
    let end = start + file[start..].find(';').unwrap();
    exec(store, &file[start..end]).await;
    assert_eq!(
        number(
            store,
            "SELECT count(*) FROM leaving_switch WHERE enabled AND since = '2026-10-01 12:00+00'"
        )
        .await,
        1
    );
    db.cleanup().await;
}

async fn mailed(
    ctx: &ModuleContext,
    who: &sn_domain::access::AdminPrincipal,
    survey: i64,
    chats: &[i64],
) -> (Router, i64) {
    for chat in chats {
        tg_client(&ctx.store, *chat).await;
    }
    let mail = ModuleRegistry::new(crate::catalog::all())
        .unwrap()
        .get(ModuleId::Broadcast)
        .admin_routes(ctx.clone())
        .unwrap();
    let (status, draft) = call(
        &mail,
        who,
        "POST",
        "/broadcasts",
        Some(serde_json::json!({
            "channel": "bot", "text": "Ответьте на вопрос", "audience": { "kind": "all" },
            "buttons": [{ "text": "Ответить", "section": format!("survey:{survey}") }],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{draft}");
    let id = draft["id"].as_i64().unwrap();
    let (status, sent) = call(
        &mail,
        who,
        "POST",
        &format!("/broadcasts/{id}/send"),
        Some(serde_json::json!({ "at": null })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    (mail, id)
}

async fn chat_client(store: &Store, chat: i64) -> ClientId {
    ClientId(
        number(
            store,
            &format!("SELECT client_id FROM client_identities WHERE value = '{chat}'"),
        )
        .await,
    )
}

async fn taken(store: &Store, broadcast: i64) -> Vec<i64> {
    let mut conn = store.conn().await.unwrap();
    let mut chats = Vec::new();
    loop {
        let some = broadcasts::claim(&mut conn, broadcast, super::Lane::Bot, 1)
            .await
            .unwrap();
        if some.is_empty() {
            chats.sort_unstable();
            return chats;
        }
        chats.extend(some.iter().filter_map(|c| c.chat_id));
    }
}

#[tokio::test]
async fn вид_ответа_меняется_пока_опрос_никто_не_получил() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    owner(&db).await;
    let ctx = context_with(store, None, None);
    switch(store, true, 48).await;
    let router = leaving_router(&ctx);
    let who = admin(AdminRole::Owner);
    let (_, made) = call(
        &router,
        &who,
        "POST",
        "/surveys",
        Some(body("Новый", "manual", &sample())),
    )
    .await;
    assert_eq!(made["locked"], false);
    let id = made["id"].as_i64().unwrap();
    let path = format!("/surveys/{id}");
    let mut changed = sample();
    changed.questions[1].kind = leaving::surveys::Kind::Single;
    let (status, saved) = call(
        &router,
        &who,
        "PUT",
        &path,
        Some(body("Новый", "manual", &changed)),
    )
    .await;
    assert_eq!((status, &saved["version"]), (StatusCode::OK, &2.into()));
    assert_eq!(saved["body"]["questions"][1]["kind"], "single");

    let mut conn = store.conn().await.unwrap();
    store::enable(&mut conn, id).await.unwrap();
    drop(conn);
    let client = tg_client(store, 7190).await;
    act(&ctx, client, Target::Survey(id), Step::Look)
        .await
        .unwrap();
    let (_, view) = call(&router, &who, "GET", &path, None).await;
    assert_eq!(view["locked"], true);
    assert_eq!(
        call(
            &router,
            &who,
            "PUT",
            &path,
            Some(body("Новый", "manual", &sample()))
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    db.cleanup().await;
}

#[tokio::test]
async fn продолжение_рассылки_заново_проверяет_отказы_и_срок() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    owner(&db).await;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    switch(store, true, 48).await;
    let id = survey(store, Occasion::Manual).await;
    let other = survey(store, Occasion::Manual).await;
    let who = admin(AdminRole::Owner);
    let (mail, broadcast) = mailed(&ctx, &who, id, &[7200, 7201, 7202]).await;
    let path = format!("/broadcasts/{broadcast}");
    let (status, _) = call(&mail, &who, "POST", &format!("{path}/cancel"), None).await;
    assert_eq!(status, StatusCode::OK);
    let refused = chat_client(store, 7200).await;
    act(&ctx, refused, Target::Invite(0), Step::Never)
        .await
        .unwrap();
    let tired = chat_client(store, 7201).await;
    act(&ctx, tired, Target::Survey(other), Step::Look)
        .await
        .unwrap();
    let (_, view) = call(&mail, &who, "GET", &path, None).await;
    assert_eq!(view["left"]["clients"], 1);
    let (status, _) = call(&mail, &who, "POST", &format!("{path}/resume"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(taken(store, broadcast).await, [7202]);
    db.cleanup().await;
}

#[tokio::test]
async fn опрос_не_выключить_пока_его_рассылка_идёт_или_запланирована() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    owner(&db).await;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    switch(store, true, 48).await;
    let id = survey(store, Occasion::Manual).await;
    let who = admin(AdminRole::Owner);
    let (_, broadcast) = mailed(&ctx, &who, id, &[7210]).await;
    let router = leaving_router(&ctx);
    let path = format!("/surveys/{id}/enabled");
    let off = || Some(serde_json::json!({ "enabled": false }));
    for status in ["sending", "scheduled"] {
        exec(
            store,
            &format!(
                "UPDATE broadcasts SET status = '{status}', send_at = now() + interval '1 day' WHERE id = {broadcast}"
            ),
        )
        .await;
        let (code, view) = call(&router, &who, "PUT", &path, off()).await;
        assert_eq!(code, StatusCode::CONFLICT, "{view}");
    }
    exec(
        store,
        &format!("UPDATE broadcasts SET status = 'done' WHERE id = {broadcast}"),
    )
    .await;
    assert_eq!(
        call(&router, &who, "PUT", &path, off()).await.0,
        StatusCode::OK
    );
    db.cleanup().await;
}

#[tokio::test]
async fn кто_ответил_или_отказался_на_сайте_не_получает_сообщение_в_бот() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    owner(&db).await;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    switch(store, true, 48).await;
    let id = survey(store, Occasion::Manual).await;
    let who = admin(AdminRole::Owner);
    let (_, broadcast) = mailed(&ctx, &who, id, &[7220, 7221, 7222, 7223]).await;
    let answered = chat_client(store, 7220).await;
    act(&ctx, answered, Target::Survey(id), pick("service", "s5"))
        .await
        .unwrap();
    let later = chat_client(store, 7221).await;
    act(&ctx, later, Target::Survey(id), Step::Later)
        .await
        .unwrap();
    let never = chat_client(store, 7222).await;
    act(&ctx, never, Target::Invite(0), Step::Never)
        .await
        .unwrap();
    assert_eq!(taken(store, broadcast).await, [7223]);
    assert_eq!(
        number(
            store,
            &format!("SELECT count(*) FROM broadcast_recipients WHERE broadcast_id = {broadcast} AND state = 'skipped'")
        )
        .await,
        3
    );

    let auto = survey(store, Occasion::RenewalOff).await;
    let mut batches = Vec::new();
    for chat in [7224, 7225] {
        let client = tg_client(store, chat).await;
        renewal_off(&ctx, client, chat).await;
        batches.push(client);
    }
    assert_eq!(run(&ctx).await.unwrap(), 2);
    act(
        &ctx,
        batches[0],
        invite_of(store, batches[0]).await,
        pick("service", "s5"),
    )
    .await
    .unwrap();
    let batch = number(
        store,
        &format!("SELECT broadcast_id FROM survey_batches WHERE survey_id = {auto}"),
    )
    .await;
    assert_eq!(taken(store, batch).await, [7225]);
    db.cleanup().await;
}

#[tokio::test]
async fn автоматическая_рассылка_не_принимает_кнопку_опроса() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    owner(&db).await;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    switch(store, true, 48).await;
    let id = survey(store, Occasion::Manual).await;
    let mail = ModuleRegistry::new(crate::catalog::all())
        .unwrap()
        .get(ModuleId::Broadcast)
        .admin_routes(ctx.clone())
        .unwrap();
    let rule = |section: String| {
        serde_json::json!({
            "trigger": "expired", "amount": 1, "unit": "days", "channel": "bot", "text": "Вернитесь",
            "buttons": [{ "text": "Открыть", "section": section }], "enabled": true,
        })
    };
    let who = admin(AdminRole::Owner);
    let (status, view) = call(&mail, &who, "POST", "/auto", Some(rule("buy".into()))).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let (status, view) = call(
        &mail,
        &who,
        "POST",
        "/auto",
        Some(rule(format!("survey:{id}"))),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(view.to_string().contains("автоматической"), "{view}");
    db.cleanup().await;
}

#[tokio::test]
async fn выключенный_вопрос_почему_уходят_не_записывает_ответы_по_старым_кнопкам() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    switch(store, true, 48).await;
    for chat in [7230, 7231] {
        let client = tg_client(store, chat).await;
        exec(
            store,
            &format!(
                "INSERT INTO subscriptions (client_id, kind, expire_at) VALUES ({}, 'paid', now() - interval '25 hours')",
                client.0
            ),
        )
        .await;
    }
    assert_eq!(leaving::run(&ctx).await.unwrap().asked, 2);
    let batch = number(store, "SELECT broadcast_id FROM leaving_asks LIMIT 1").await;
    let first = chat_client(store, 7230).await;
    leaving::press(&ctx, first, batch, "other").await.unwrap();
    exec(store, "UPDATE leaving_switch SET enabled = false").await;
    let second = chat_client(store, 7231).await;
    assert_eq!(
        leaving::press(&ctx, second, batch, "price").await.unwrap(),
        leaving::Said::Over
    );
    assert_eq!(
        leaving::words(&ctx, first, batch, Some("Поздно"))
            .await
            .unwrap(),
        leaving::Said::Over
    );
    assert_eq!(
        number(
            store,
            "SELECT count(*) FROM leaving_asks WHERE answer IS NOT NULL OR words IS NOT NULL"
        )
        .await,
        1
    );
    db.cleanup().await;
}

#[tokio::test]
async fn на_сайте_рассылку_с_опросом_не_видят_отказавшиеся() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    switch(store, true, 48).await;
    let id = survey(store, Occasion::Manual).await;
    let shown = tg_client(store, 7240).await;
    let refused = tg_client(store, 7241).await;
    act(&ctx, refused, Target::Invite(0), Step::Never)
        .await
        .unwrap();
    let broadcast = number(
        store,
        &format!(
            "INSERT INTO broadcasts (text, audience, channel, status, on_site, buttons) VALUES \
             ('Опрос', '{{\"kind\": \"all\"}}'::jsonb, 'bot', 'draft', true, \
             '[{{\"text\": \"Ответить\", \"section\": \"survey:{id}\"}}]'::jsonb) RETURNING id"
        ),
    )
    .await;
    let mut tx = store.begin().await.unwrap();
    let now = crate::catalog::db_now(&mut tx).await.unwrap();
    let on = serde_json::json!({ "enabled": true, "since": now });
    sn_store::Db::settings(&mut tx)
        .set_as(super::site::SETTING, &on, None)
        .await
        .unwrap();
    broadcasts::launch(
        &mut tx,
        broadcast,
        &Audience::All,
        super::Channel::Bot,
        now,
        None,
    )
    .await
    .unwrap();
    let total = super::site::publish(&mut tx, broadcast, &Audience::All, super::Channel::Bot, now)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(total, 1);
    assert_eq!(
        number(
            store,
            &format!(
                "SELECT client_id FROM broadcast_site_clients WHERE broadcast_id = {broadcast}"
            )
        )
        .await,
        shown.0
    );
    db.cleanup().await;
}

#[tokio::test]
async fn пока_рассылка_раздаёт_опрос_задача_не_даёт_второй() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    switch(store, true, 48).await;
    survey(store, Occasion::RenewalOff).await;
    let client = tg_client(store, 7250).await;
    renewal_off(&ctx, client, 1).await;
    let mut tx = store.begin().await.unwrap();
    store::hold(&mut tx).await.unwrap();
    assert_eq!(run(&ctx).await.unwrap(), 0);
    assert_eq!(state(store, client).await, ["waiting"]);
    tx.commit().await.unwrap();
    assert_eq!(run(&ctx).await.unwrap(), 1);
    db.cleanup().await;
}
