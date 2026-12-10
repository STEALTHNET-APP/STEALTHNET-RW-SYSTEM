use super::tests::{
    FakeSender, admin, context_with, fast, held_context, json_of, owner, spawn_engine, tg_client,
};
use super::{Audience, Lane, store as broadcasts};
use crate::catalog::leaving::form::{AnswerOption, FORM_KEY, Texts};
use crate::catalog::leaving::store::{self, PeopleFilter, Span};
use crate::catalog::leaving::{self, Form, Report, Said, Then};
use crate::catalog::testing::{self, TestCore};
use crate::context::ModuleContext;
use crate::registry::ModuleRegistry;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_domain::access::{AdminPrincipal, AdminRole, Permission};
use sn_domain::ids::ClientId;
use sn_domain::module::ModuleId;
use sn_domain::money::Currency;
use sn_store::testing::test_store;
use sn_store::{Db, Store};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use tower::ServiceExt;

async fn exec(store: &Store, sql: &str) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(sql).execute(conn.conn()).await.unwrap();
}

async fn number(store: &Store, sql: &str) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(sql)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn switch(store: &Store, enabled: bool, hours_ago: i64) {
    exec(
        store,
        &format!(
            "INSERT INTO module_states (module, enabled, updated_at) \
             VALUES ('leaving', {enabled}, now() - interval '{hours_ago} hours') \
             ON CONFLICT (module) DO UPDATE SET enabled = EXCLUDED.enabled, updated_at = EXCLUDED.updated_at"
        ),
    )
    .await;
}

async fn ended(store: &Store, client: ClientId, kind: &str, hours_ago: f64) -> i64 {
    number(
        store,
        &format!(
            "INSERT INTO subscriptions (client_id, kind, expire_at) \
             VALUES ({}, '{kind}', now() - interval '1 hour' * {hours_ago}) RETURNING id",
            client.0
        ),
    )
    .await
}

async fn asked(store: &Store) -> Vec<i64> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar("SELECT client_id FROM leaving_asks ORDER BY client_id")
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

async fn batch_of(store: &Store, client: ClientId) -> i64 {
    number(
        store,
        &format!(
            "SELECT broadcast_id FROM leaving_asks WHERE client_id = {} ORDER BY id DESC LIMIT 1",
            client.0
        ),
    )
    .await
}

fn quiet(store: &Store) -> ModuleContext {
    context_with(store, None, None)
}

#[tokio::test]
async fn вопрос_получают_только_недавно_ушедшие_с_платной_подписки() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let mut people = Vec::new();
    for chat in 0..14 {
        people.push(tg_client(store, 9000 + chat).await);
    }
    for client in &people[..10] {
        ended(store, *client, "paid", 25.0).await;
    }
    exec(
        store,
        &format!(
            "UPDATE clients SET bot_unreachable = true WHERE id = {}",
            people[1].0
        ),
    )
    .await;
    exec(
        store,
        &format!(
            "UPDATE clients SET status = 'blocked' WHERE id = {}",
            people[2].0
        ),
    )
    .await;
    exec(
        store,
        &format!(
            "INSERT INTO subscriptions (client_id, kind, expire_at) VALUES ({}, 'trial', now() + interval '3 days')",
            people[3].0
        ),
    )
    .await;
    exec(
        store,
        &format!(
            "UPDATE subscriptions SET expire_at = now() + interval '30 days' WHERE client_id = {}",
            people[4].0
        ),
    )
    .await;
    exec(
        store,
        &format!(
            "UPDATE subscriptions SET status = 'disabled' WHERE client_id = {}",
            people[5].0
        ),
    )
    .await;
    exec(
        store,
        &format!(
            "UPDATE subscriptions SET ended_at = expire_at - interval '5 days' WHERE client_id = {}",
            people[6].0
        ),
    )
    .await;
    exec(
        store,
        &format!(
            "UPDATE subscriptions SET expire_at = now() - interval '23 hours' WHERE client_id = {}",
            people[7].0
        ),
    )
    .await;
    exec(
        store,
        &format!(
            "UPDATE subscriptions SET expire_at = now() - interval '60 hours' WHERE client_id = {}",
            people[8].0
        ),
    )
    .await;
    for (client, kind) in people[10..]
        .iter()
        .zip(["gift", "manual", "trial", "promo"])
    {
        ended(store, *client, kind, 25.0).await;
    }
    let ctx = quiet(store);

    assert_eq!(leaving::run(&ctx).await.unwrap(), Report::default());
    switch(store, false, 48).await;
    assert_eq!(leaving::run(&ctx).await.unwrap(), Report::default());
    switch(store, true, 48).await;
    assert_eq!(
        leaving::run(&ctx).await.unwrap(),
        Report {
            asked: 2,
            earlier: 0
        }
    );
    assert_eq!(asked(store).await, [people[0].0, people[9].0]);
    assert_eq!(leaving::run(&ctx).await.unwrap(), Report::default());

    exec(
        store,
        &format!(
            "INSERT INTO settings (key, value) VALUES ('{FORM_KEY}', '{}'::jsonb)",
            serde_json::to_string(&Form {
                trials: true,
                ..Form::default()
            })
            .unwrap()
            .replace('\'', "''")
        ),
    )
    .await;
    assert_eq!(leaving::run(&ctx).await.unwrap().asked, 1);
    assert_eq!(asked(store).await, [people[0].0, people[9].0, people[12].0]);
    db.cleanup().await;
}

#[tokio::test]
async fn второй_раз_спрашивают_не_раньше_чем_через_два_месяца() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let client = tg_client(store, 9100).await;
    ended(store, client, "paid", 25.0).await;
    switch(store, true, 24 * 90).await;
    let ctx = quiet(store);
    assert_eq!(leaving::run(&ctx).await.unwrap().asked, 1);

    ended(store, client, "paid", 24.5).await;
    assert_eq!(leaving::run(&ctx).await.unwrap().asked, 0);
    exec(
        store,
        "UPDATE leaving_asks SET queued_at = now() - interval '59 days'",
    )
    .await;
    assert_eq!(leaving::run(&ctx).await.unwrap().asked, 0);
    exec(
        store,
        "UPDATE leaving_asks SET queued_at = now() - interval '61 days'",
    )
    .await;
    assert_eq!(leaving::run(&ctx).await.unwrap().asked, 0);
    exec(store, "UPDATE leaving_batches SET day = day - 61").await;
    assert_eq!(leaving::run(&ctx).await.unwrap().asked, 1);
    assert_eq!(asked(store).await.len(), 2);
    db.cleanup().await;
}

#[tokio::test]
async fn вопрос_уходит_с_кнопками_и_не_виден_среди_рассылок() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let client = tg_client(store, 9200).await;
    ended(store, client, "paid", 25.0).await;
    switch(store, true, 48).await;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    leaving::run(&ctx).await.unwrap();
    let batch = batch_of(store, client).await;
    let mut conn = store.conn().await.unwrap();
    assert!(broadcasts::automatic(&mut conn, batch).await.unwrap());
    assert!(broadcasts::view(&mut conn, batch).await.is_err());
    assert!(broadcasts::lock(&mut conn, batch).await.is_err());
    let listed = broadcasts::list(&mut conn, sn_domain::paging::PageRequest::default())
        .await
        .unwrap();
    assert!(listed.items.is_empty());
    drop(conn);

    let engine = spawn_engine(&ctx, &sender, fast());
    for _ in 0..200 {
        if !sender.sent().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    engine.stop().await;
    let sent = sender.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].chat, 9200);
    assert!(sent[0].html.contains("почему решили не продлевать"));
    assert_eq!(
        sent[0]
            .buttons
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>(),
        [
            "Дорого",
            "Плохо работает",
            "Пока не нужен",
            "Перехожу в другой сервис",
            "Другое"
        ]
    );
    assert_eq!(
        sent[0].buttons[0].callback.as_deref(),
        Some(format!("lv:{batch}:price").as_str())
    );
    super::sales::refresh(store).await.unwrap();
    assert_eq!(
        number(store, "SELECT count(*) FROM broadcast_sales").await,
        0
    );
    db.cleanup().await;
}

#[tokio::test]
async fn после_выключения_очередь_не_уходит_и_после_повторного_включения() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let client = tg_client(store, 9300).await;
    ended(store, client, "paid", 30.0).await;
    switch(store, true, 48).await;
    let ctx = quiet(store);
    assert_eq!(leaving::run(&ctx).await.unwrap().asked, 1);
    let batch = batch_of(store, client).await;
    let next = async || {
        let mut conn = store.conn().await.unwrap();
        broadcasts::next_sending(&mut conn, Lane::Bot, false)
            .await
            .unwrap()
    };
    let claim = async || {
        let mut conn = store.conn().await.unwrap();
        broadcasts::claim(&mut conn, batch, Lane::Bot, 10)
            .await
            .unwrap()
            .len()
    };
    assert_eq!(next().await, Some(batch));
    switch(store, false, 0).await;
    assert_eq!(next().await, None);
    assert_eq!(claim().await, 0);
    switch(store, true, 0).await;
    assert_eq!(next().await, None);
    assert_eq!(claim().await, 0);
    assert_eq!(leaving::run(&ctx).await.unwrap(), Report::default());
    assert!(asked(store).await.is_empty());
    assert_eq!(
        number(
            store,
            "SELECT count(*) FROM broadcast_recipients WHERE state = 'skipped'"
        )
        .await,
        1
    );
    db.cleanup().await;
}

#[tokio::test]
async fn ответ_записывается_один_раз_а_слова_только_после_ответа() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let client = tg_client(store, 9400).await;
    let stranger = tg_client(store, 9401).await;
    let subscription = ended(store, client, "paid", 25.0).await;
    switch(store, true, 48).await;
    let ctx = quiet(store);
    leaving::run(&ctx).await.unwrap();
    let batch = batch_of(store, client).await;

    assert_eq!(
        leaving::press(&ctx, stranger, batch, "price")
            .await
            .unwrap(),
        Said::Over
    );
    assert_eq!(
        leaving::press(&ctx, client, batch, "нет").await.unwrap(),
        Said::Over
    );
    assert_eq!(
        leaving::press(&ctx, client, batch + 100, "price")
            .await
            .unwrap(),
        Said::Over
    );
    leaving::words(&ctx, client, batch, Some("рано"))
        .await
        .unwrap();
    let Said::Reply {
        then,
        subscription: found,
        ..
    } = leaving::press(&ctx, client, batch, "other").await.unwrap()
    else {
        panic!("ждали просьбу написать словами");
    };
    assert_eq!((then, found.0), (Then::Words, subscription));
    assert_eq!(
        leaving::press(&ctx, client, batch, "price").await.unwrap(),
        Said::Thanks("Спасибо за ответ!".into())
    );
    let long = "я".repeat(leaving::WORDS_MAX + 50);
    assert_eq!(
        leaving::words(&ctx, client, batch, Some(&long))
            .await
            .unwrap(),
        Said::Thanks("Спасибо за ответ!".into())
    );
    leaving::words(&ctx, client, batch, Some("ещё раз"))
        .await
        .unwrap();
    let mut conn = store.conn().await.unwrap();
    let span = Span {
        from: None,
        to: None,
        offset_seconds: 0,
    };
    let people = store::people(&mut conn, span, &PeopleFilter::default(), 0, 50)
        .await
        .unwrap();
    assert_eq!(people.len(), 1);
    assert_eq!(people[0].title, "Другое");
    assert_eq!(
        people[0].words.as_deref().map(|w| w.chars().count()),
        Some(leaving::WORDS_MAX)
    );
    drop(conn);

    let off = testing::context(store, &TestCore::new(store), Currency::Usd);
    assert_eq!(
        leaving::press(&off, client, batch, "other").await.unwrap(),
        Said::Over
    );
    assert_eq!(
        leaving::words(&off, client, batch, Some("поздно"))
            .await
            .unwrap(),
        Said::Over
    );
    db.cleanup().await;
}

#[tokio::test]
async fn ответ_отбирает_получателей_новой_рассылки() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let one = tg_client(store, 9500).await;
    let two = tg_client(store, 9501).await;
    for client in [one, two] {
        ended(store, client, "paid", 25.0).await;
    }
    switch(store, true, 48).await;
    let ctx = quiet(store);
    leaving::run(&ctx).await.unwrap();
    let batch = batch_of(store, one).await;
    leaving::press(&ctx, one, batch, "price").await.unwrap();
    leaving::press(&ctx, two, batch, "later").await.unwrap();
    let audience = Audience::Leaving {
        answer: "price".into(),
        title: "Дорого".into(),
    }
    .check()
    .unwrap();
    assert_eq!(
        audience.describe(None, None),
        "Ответили «Дорого» на «Почему уходят»"
    );
    let mut conn = store.conn().await.unwrap();
    let now = crate::catalog::db_now(&mut conn).await.unwrap();
    let reach = broadcasts::reach(&mut conn, &audience, now).await.unwrap();
    assert_eq!(reach.recipients, 1);
    drop(conn);
    for answer in ["", "'; DROP", "очень"] {
        assert!(
            Audience::Leaving {
                answer: answer.into(),
                title: "Дорого".into()
            }
            .check()
            .is_err()
        );
    }
    db.cleanup().await;
}

#[test]
fn форма_проверяет_варианты_и_тексты() {
    assert!(Form::default().check().is_ok());
    assert_eq!(Form::default().check().unwrap(), Form::default());
    let broken = |change: &dyn Fn(&mut Form)| {
        let mut form = Form::default();
        change(&mut form);
        form.check().is_err()
    };
    assert!(broken(&|f| f.days = 0));
    assert!(broken(&|f| f.days = 31));
    assert!(broken(&|f| f.options.truncate(1)));
    assert!(broken(&|f| f.question.ru = "  ".into()));
    assert!(broken(&|f| f.options[0].title.ru = String::new()));
    assert!(broken(&|f| f.options[0].title.ru = "я".repeat(65)));
    assert!(broken(&|f| f.options[1].title.ru = "ДОРОГО".into()));
    assert!(broken(&|f| f.options[1].key = "price".into()));
    assert!(broken(&|f| f.options[1].key = "Цена".into()));
    assert!(broken(&|f| f.options[0].reply.ru = "<b>нет".into()));
    assert!(broken(&|f| {
        f.options = (0..7)
            .map(|n| AnswerOption {
                key: format!("o{n}"),
                title: Texts {
                    ru: format!("Вариант {n}"),
                    en: String::new(),
                },
                reply: Texts {
                    ru: "Спасибо".into(),
                    en: String::new(),
                },
                then: Then::Thanks,
            })
            .collect();
    }));
}

async fn call(
    router: &Router,
    who: &AdminPrincipal,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let mut request = Request::builder().method(method).uri(path);
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    let mut request = request
        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
        .unwrap();
    request.extensions_mut().insert(who.clone());
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    (status, json_of(response).await)
}

#[tokio::test]
async fn ответы_видны_с_правом_на_клиентов_и_не_отдаются_ключу_api() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    owner(&db).await;
    let who = admin(AdminRole::Owner);
    let client = tg_client(store, 9600).await;
    ended(store, client, "paid", 25.0).await;
    ended(store, tg_client(store, 9601).await, "paid", 400.0).await;
    switch(store, true, 48).await;
    let ctx = held_context(store, None, None, Arc::new(AtomicBool::new(false)));
    leaving::run(&ctx).await.unwrap();
    let batch = batch_of(store, client).await;
    leaving::press(&ctx, client, batch, "price").await.unwrap();
    let registry = ModuleRegistry::new(crate::catalog::all()).unwrap();
    let router = registry
        .get(ModuleId::Leaving)
        .admin_routes(ctx.clone())
        .unwrap();

    let (status, view) = call(&router, &who, "GET", "/report", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((&view["asked"], &view["answered"]), (&1.into(), &1.into()));
    assert_eq!(view["answers"][0]["title"], "Дорого");
    assert_eq!(view["answers"].as_array().unwrap().len(), 5);
    let (_, view) = call(&router, &who, "GET", "/people?answer=price&days=30", None).await;
    assert_eq!(view["total"], 1);
    let (_, view) = call(&router, &who, "GET", "/people?words=true", None).await;
    assert_eq!(view["total"], 0);

    let mut key = who.clone();
    key.api_key = Some(1);
    for path in ["/state", "/report", "/people"] {
        assert_eq!(
            call(&router, &key, "GET", path, None).await.0,
            StatusCode::FORBIDDEN
        );
    }
    let mut reader = admin(AdminRole::Custom);
    reader.permissions = vec![Permission::ClientsRead];
    assert_eq!(
        call(&router, &reader, "GET", "/people", None).await.0,
        StatusCode::OK
    );
    let form = serde_json::to_value(Form::default()).unwrap();
    assert_eq!(
        call(&router, &reader, "PUT", "/form", Some(form.clone()))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let mut sender = admin(AdminRole::Custom);
    sender.permissions = vec![Permission::Broadcast];
    assert_eq!(
        call(&router, &sender, "GET", "/people", None).await.0,
        StatusCode::FORBIDDEN
    );
    let mut changed = form;
    changed["days"] = 3.into();
    let (status, view) = call(&router, &who, "PUT", "/form", Some(changed)).await;
    assert_eq!((status, &view["form"]["days"]), (StatusCode::OK, &3.into()));

    let (_, view) = call(&router, &who, "GET", "/earlier?days=30", None).await;
    assert_eq!(view["total"], 1);
    assert_eq!(
        call(
            &router,
            &who,
            "POST",
            "/earlier",
            Some(serde_json::json!({ "days": 7, "expected": 1 }))
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (status, view) = call(
        &router,
        &who,
        "POST",
        "/earlier",
        Some(serde_json::json!({ "days": 30, "expected": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["earlier"]["state"], "running");
    assert_eq!(leaving::run(&ctx).await.unwrap().earlier, 1);
    let (_, view) = call(&router, &who, "GET", "/state", None).await;
    assert_eq!(
        (&view["earlier"]["state"], &view["earlier"]["queued"]),
        (&"done".into(), &1.into())
    );
    db.cleanup().await;
}
