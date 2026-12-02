use super::*;
use futures_util::StreamExt;
use sn_domain::ids::TicketId;
use sn_domain::support::HandoffReason;
use sn_modules::catalog::{self, ai};
use sn_services::support::Delivered;
use sn_services::support::live::{ADMIN_STREAMS, CHANNEL_QUERY, CLIENT_STREAMS};
use sn_store::SessionChannel;
use sqlx::postgres::PgListener;
use std::collections::BTreeSet;
use std::time::Duration as Wait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

const ADMIN_EVENTS: &str = "/api/admin/support/events";
const CLIENT_EVENTS: &str = "/api/client/support/events";
const TICKETS: &str = "/api/client/support/tickets";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x10\0\0\0\x08\x08\x06\0\0\0\0\0\0\0\0\0\0\0IEND\0\0\0\0";
const PATIENCE: Wait = Wait::from_secs(5);

async fn live_http() -> Option<Http> {
    let db = test_store().await?;
    let clock = Arc::new(FixedClock::new(start()));
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::new(catalog::all()).unwrap()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: clock.clone(),
        env: EnvFallbacks::default(),
    });
    services.reload().await.unwrap();
    services.support().start_unread().await.unwrap();
    let remna = Arc::new(FakeRemnawave::new());
    services.set_remna(Some(remna.clone()));
    Some(Http {
        db,
        state: AppState::new(ServerConfig::default(), services),
        clock,
        remna,
    })
}

struct Relay {
    stop: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl Relay {
    async fn start(h: &Http) -> Relay {
        let services = h.services().clone();
        let mut listener = PgListener::connect_with(services.store().pool())
            .await
            .unwrap();
        let channel: String = sqlx::query_scalar(CHANNEL_QUERY)
            .fetch_one(&mut listener)
            .await
            .unwrap();
        listener.listen(&channel).await.unwrap();
        let stop = CancellationToken::new();
        let quit = stop.clone();
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = quit.cancelled() => return,
                    message = listener.recv() => match message {
                        Ok(notification) => services.support_live().notified(notification.payload()),
                        Err(_) => return,
                    },
                }
            }
        });
        Relay { stop, task }
    }

    async fn stop(self) {
        self.stop.cancel();
        self.task.await.unwrap();
    }
}

#[derive(Debug)]
enum Next {
    Frame(String, Value),
    End,
    Silent,
}

struct Feed {
    body: axum::body::BodyDataStream,
    text: String,
    seen: BTreeSet<i64>,
    got: Vec<(i64, String)>,
}

async fn connect(h: &Http, path: &str, token: Option<&str>) -> axum::response::Response {
    let mut builder = Request::builder()
        .method(Method::GET)
        .uri(path)
        .header(header::ACCEPT, "text/event-stream");
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    router(h.state.clone())
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn refused(h: &Http, path: &str, token: Option<&str>) -> (StatusCode, Value) {
    let response = connect(h, path, token).await;
    let status = response.status();
    (status, body_json(response).await)
}

impl Feed {
    async fn open(h: &Http, path: &str, token: &str) -> Feed {
        let response = connect(h, path, Some(token)).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let headers = response.headers();
        assert_eq!(headers[header::CONTENT_TYPE], "text/event-stream");
        assert_eq!(headers[header::CACHE_CONTROL], "no-cache, no-transform");
        assert_eq!(headers["x-accel-buffering"], "no");
        let mut feed = Feed {
            body: response.into_body().into_data_stream(),
            text: String::new(),
            seen: BTreeSet::new(),
            got: Vec::new(),
        };
        match feed.next(PATIENCE).await {
            Next::Frame(name, _) if name == "ready" => {}
            other => panic!("первым должно прийти ready, пришло {other:?}"),
        }
        feed
    }

    async fn next(&mut self, wait: Wait) -> Next {
        let until = tokio::time::Instant::now() + wait;
        loop {
            if let Some(end) = self.text.find("\n\n") {
                let block: String = self.text.drain(..end + 2).collect();
                let mut name = String::new();
                let mut data = String::new();
                for line in block.lines() {
                    if let Some(value) = line.strip_prefix("event:") {
                        name = value.trim().to_string();
                    } else if let Some(value) = line.strip_prefix("data:") {
                        data.push_str(value.trim());
                    }
                }
                if name.is_empty() {
                    continue;
                }
                let data = serde_json::from_str(&data).unwrap_or(Value::Null);
                return Next::Frame(name, data);
            }
            match tokio::time::timeout_at(until, self.body.next()).await {
                Err(_) => return Next::Silent,
                Ok(None | Some(Err(_))) => return Next::End,
                Ok(Some(Ok(bytes))) => self.text.push_str(std::str::from_utf8(&bytes).unwrap()),
            }
        }
    }

    async fn expect(&mut self, ticket: i64, kind: &str) {
        let until = tokio::time::Instant::now() + PATIENCE;
        loop {
            if let Some(at) = self
                .got
                .iter()
                .position(|(id, got)| *id == ticket && got == kind)
            {
                self.got.remove(at);
                return;
            }
            let left = until.saturating_duration_since(tokio::time::Instant::now());
            match self.next(left).await {
                Next::Frame(name, data) if name == "tickets" => {
                    for change in data.as_array().unwrap() {
                        assert_eq!(change.as_object().unwrap().len(), 2, "{change}");
                        let id = change["id"].as_i64().unwrap();
                        self.seen.insert(id);
                        self.got
                            .push((id, change["kind"].as_str().unwrap().to_string()));
                    }
                }
                Next::Frame(name, data) => panic!("ждали {ticket} {kind}, пришло {name} {data}"),
                other => panic!(
                    "не дождались {ticket} {kind}, есть {:?}: {other:?}",
                    self.got
                ),
            }
        }
    }

    async fn opened(&mut self, ticket: i64) {
        self.expect(ticket, "new").await;
        self.expect(ticket, "message").await;
    }

    async fn quiet(&mut self) {
        assert!(self.got.is_empty(), "лишние события: {:?}", self.got);
        match self.next(Wait::from_millis(400)).await {
            Next::Silent => {}
            Next::Frame(name, data) => panic!("пришло лишнее: {name} {data}"),
            Next::End => panic!("поток закрылся"),
        }
    }
}

fn ai_on(h: &Http) {
    h.services()
        .modules()
        .apply_rows(&[sn_store::ModuleStateRow {
            module: "ai".into(),
            enabled: true,
            config: json!({ "api_key": "gsk_server_test", "cabinet": true, "miniapp": false }),
            updated_at: Utc::now(),
        }]);
}

async fn mini_token(h: &Http, client: ClientId) -> String {
    h.services()
        .auth()
        .client_session_for(client, SessionChannel::Miniapp, &Default::default(), false)
        .await
        .unwrap()
        .token
}

async fn open_ticket(h: &Http, token: &str, text: &str) -> i64 {
    let (status, body) = h
        .write(Method::POST, TICKETS, token, json!({ "body": text }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["ticket_id"].as_i64().unwrap()
}

async fn post(h: &Http, path: &str, token: &str, body: Value) {
    let (status, answer) = h.write(Method::POST, path, token, body).await;
    assert_eq!(status, StatusCode::OK, "{path}: {answer}");
}

async fn upload(h: &Http, token: &str) -> i64 {
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/client/support/files?name=screen.png")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(PNG.to_vec()))
        .unwrap();
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    body_json(response).await["id"].as_i64().unwrap()
}

#[tokio::test]
async fn поток_поддержки_открывается_только_тем_у_кого_есть_доступ() {
    let Some(h) = live_http().await else {
        return;
    };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let viewer = h.admin("viewer@example.com", AdminRole::ReadOnly).await;
    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/api-keys",
            &owner,
            json!({ "name": "Интеграция", "permissions": ["support"], "expires_in_days": 30, "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let key = created["token"].as_str().unwrap().to_string();
    let (status, list) = h.get("/api/admin/support/tickets", &key).await;
    assert_eq!(status, StatusCode::OK, "{list}");

    assert_eq!(
        refused(&h, ADMIN_EVENTS, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        refused(&h, ADMIN_EVENTS, Some(&viewer)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        refused(&h, ADMIN_EVENTS, Some(&key)).await.0,
        StatusCode::FORBIDDEN
    );
    let alice = h.client(5_400_001).await;
    let alice_token = h.client_token(alice).await;
    assert_eq!(
        refused(&h, ADMIN_EVENTS, Some(&alice_token)).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        refused(&h, CLIENT_EVENTS, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        refused(&h, CLIENT_EVENTS, Some(&support)).await.0,
        StatusCode::UNAUTHORIZED
    );

    let mut tabs = Vec::new();
    for _ in 0..ADMIN_STREAMS {
        tabs.push(Feed::open(&h, ADMIN_EVENTS, &support).await);
    }
    let (status, body) = refused(&h, ADMIN_EVENTS, Some(&support)).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert_eq!(body["error"]["code"], "support.live_busy");
    Feed::open(&h, ADMIN_EVENTS, &owner).await;
    tabs.pop();
    tabs.push(Feed::open(&h, ADMIN_EVENTS, &support).await);

    let mut clients = Vec::new();
    for _ in 0..CLIENT_STREAMS {
        clients.push(Feed::open(&h, CLIENT_EVENTS, &alice_token).await);
    }
    let (status, body) = refused(&h, CLIENT_EVENTS, Some(&alice_token)).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    let bob = h.client(5_400_002).await;
    Feed::open(&h, CLIENT_EVENTS, &mini_token(&h, bob).await).await;
    drop(clients);
    drop(tabs);
    assert_eq!(h.services().support_live().streams(), 0);
    h.db.cleanup().await;
}

#[tokio::test]
async fn сообщения_клиента_оператора_ии_и_бота_приходят_сразу_и_только_владельцу() {
    let Some(h) = live_http().await else {
        return;
    };
    ai_on(&h);
    let relay = Relay::start(&h).await;
    let owner = h.owner().await;
    let alice = h.client(5_400_011).await;
    let alice_cabinet = h.client_token(alice).await;
    let alice_mini = mini_token(&h, alice).await;
    let bob = h.client(5_400_012).await;
    let bob_token = h.client_token(bob).await;
    let mut desk = Feed::open(&h, ADMIN_EVENTS, &owner).await;
    let mut alice_feed = Feed::open(&h, CLIENT_EVENTS, &alice_mini).await;
    let mut bob_feed = Feed::open(&h, CLIENT_EVENTS, &bob_token).await;

    let ticket = open_ticket(&h, &alice_cabinet, "Не подключается ноутбук").await;
    desk.opened(ticket).await;
    alice_feed.opened(ticket).await;

    let mut conn = h.services().store().conn().await.unwrap();
    let claimed = ai::store::claim(&mut conn, 60).await.unwrap().unwrap();
    assert_eq!(claimed.ticket_id, TicketId(ticket));
    alice_feed.quiet().await;
    ai::store::answer(
        &mut conn,
        &claimed,
        "Перезапустите приложение",
        &ai::store::Spent::NONE,
    )
    .await
    .unwrap();
    drop(conn);
    alice_feed.expect(ticket, "message").await;
    desk.expect(ticket, "message").await;

    let file = upload(&h, &alice_mini).await;
    post(
        &h,
        &format!("{TICKETS}/{ticket}"),
        &alice_mini,
        json!({ "body": "", "files": [file] }),
    )
    .await;
    desk.expect(ticket, "message").await;
    alice_feed.expect(ticket, "message").await;

    post(
        &h,
        &format!("{TICKETS}/{ticket}/operator"),
        &alice_cabinet,
        json!({}),
    )
    .await;
    desk.expect(ticket, "state").await;
    alice_feed.expect(ticket, "state").await;

    post(
        &h,
        &format!("/api/admin/support/tickets/{ticket}"),
        &owner,
        json!({ "body": "Смотрим, ответим в течение часа" }),
    )
    .await;
    alice_feed.expect(ticket, "message").await;
    desk.expect(ticket, "message").await;

    let Delivered::Opened(from_bot) = h
        .services()
        .support()
        .from_telegram(bob, "Здравствуйте, не проходит оплата", None)
        .await
        .unwrap()
    else {
        panic!("из бота должно открыться новое обращение");
    };
    bob_feed.opened(from_bot.0).await;
    desk.opened(from_bot.0).await;
    let added = h
        .services()
        .support()
        .from_telegram(bob, "Карта Мир", None)
        .await
        .unwrap();
    assert_eq!(added, Delivered::Added(from_bot));
    bob_feed.expect(from_bot.0, "message").await;
    desk.expect(from_bot.0, "message").await;

    let second = open_ticket(&h, &alice_cabinet, "Верните деньги за месяц").await;
    alice_feed.opened(second).await;
    desk.opened(second).await;
    let mut conn = h.services().store().conn().await.unwrap();
    assert!(
        ai::store::hand_off(
            &mut conn,
            TicketId(second),
            HandoffReason::Money,
            &ai::store::Spent::NONE,
            None
        )
        .await
        .unwrap()
    );
    drop(conn);
    alice_feed.expect(second, "state").await;
    desk.expect(second, "state").await;

    alice_feed.quiet().await;
    bob_feed.quiet().await;
    assert_eq!(alice_feed.seen, BTreeSet::from([ticket, second]));
    assert_eq!(bob_feed.seen, BTreeSet::from([from_bot.0]));
    assert!(
        desk.seen
            .is_superset(&BTreeSet::from([ticket, second, from_bot.0]))
    );
    relay.stop().await;
    h.db.cleanup().await;
}

#[tokio::test]
async fn закрытие_удаление_и_массовые_действия_тоже_приходят() {
    let Some(h) = live_http().await else {
        return;
    };
    let relay = Relay::start(&h).await;
    let owner = h.owner().await;
    let alice = h.client(5_400_021).await;
    let alice_token = h.client_token(alice).await;
    let bob = h.client(5_400_022).await;
    let bob_token = h.client_token(bob).await;
    let mut desk = Feed::open(&h, ADMIN_EVENTS, &owner).await;
    let mut alice_feed = Feed::open(&h, CLIENT_EVENTS, &alice_token).await;
    let mut bob_feed = Feed::open(&h, CLIENT_EVENTS, &bob_token).await;
    let first = open_ticket(&h, &alice_token, "Первый вопрос").await;
    let second = open_ticket(&h, &alice_token, "Второй вопрос").await;
    let old = open_ticket(&h, &bob_token, "Давний вопрос").await;
    for ticket in [first, second] {
        alice_feed.opened(ticket).await;
        desk.opened(ticket).await;
    }
    bob_feed.opened(old).await;
    desk.opened(old).await;

    post(
        &h,
        &format!("/api/admin/support/tickets/{first}/close"),
        &owner,
        json!({}),
    )
    .await;
    alice_feed.expect(first, "status").await;
    desk.expect(first, "status").await;
    post(
        &h,
        &format!("/api/admin/support/tickets/{first}/reopen"),
        &owner,
        json!({}),
    )
    .await;
    alice_feed.expect(first, "status").await;
    post(
        &h,
        &format!("{TICKETS}/{first}/close"),
        &alice_token,
        json!({}),
    )
    .await;
    alice_feed.expect(first, "status").await;
    desk.expect(first, "status").await;

    post(
        &h,
        "/api/admin/support/tickets/close-many",
        &owner,
        json!({ "ids": [second] }),
    )
    .await;
    alice_feed.expect(second, "status").await;
    desk.expect(second, "status").await;

    sqlx::query(
        "UPDATE ticket_messages SET created_at = now() - interval '40 days' WHERE ticket_id = $1",
    )
    .bind(old)
    .execute(h.services().store().pool())
    .await
    .unwrap();
    post(
        &h,
        "/api/admin/support/tickets/close-many",
        &owner,
        json!({ "waiting_days": 30 }),
    )
    .await;
    bob_feed.expect(old, "status").await;
    desk.expect(old, "status").await;

    let (status, _, body) = h
        .send(
            Method::DELETE,
            &format!("/api/admin/support/tickets/{first}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    alice_feed.expect(first, "deleted").await;
    desk.expect(first, "deleted").await;

    alice_feed.quiet().await;
    bob_feed.quiet().await;
    assert_eq!(alice_feed.seen, BTreeSet::from([first, second]));
    assert_eq!(bob_feed.seen, BTreeSet::from([old]));
    relay.stop().await;
    h.db.cleanup().await;
}

#[tokio::test]
async fn поток_заканчивается_при_остановке_сервера() {
    let Some(h) = live_http().await else {
        return;
    };
    let owner = h.owner().await;
    let alice = h.client(5_400_031).await;
    let alice_token = h.client_token(alice).await;
    let mut desk = Feed::open(&h, ADMIN_EVENTS, &owner).await;
    let mut client = Feed::open(&h, CLIENT_EVENTS, &alice_token).await;
    h.state.shutdown.cancel();
    assert!(matches!(desk.next(PATIENCE).await, Next::End));
    assert!(matches!(client.next(PATIENCE).await, Next::End));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let cancel = CancellationToken::new();
    let server = tokio::spawn(crate::serve_on(
        listener,
        AppState::new(ServerConfig::default(), h.services().clone()),
        cancel.clone(),
    ));
    let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
    socket
        .write_all(
            format!(
                "GET {ADMIN_EVENTS} HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept: text/event-stream\r\n\
                 Authorization: Bearer {owner}\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut seen = Vec::new();
    let mut chunk = [0u8; 1024];
    while !String::from_utf8_lossy(&seen).contains("event: ready") {
        let read = tokio::time::timeout(PATIENCE, socket.read(&mut chunk))
            .await
            .expect("ready не пришёл")
            .unwrap();
        assert!(read > 0, "сервер закрыл соединение раньше времени");
        seen.extend_from_slice(&chunk[..read]);
    }
    assert!(String::from_utf8_lossy(&seen).starts_with("HTTP/1.1 200"));
    assert_eq!(h.services().support_live().streams(), 1);
    cancel.cancel();
    tokio::time::timeout(PATIENCE, server)
        .await
        .expect("сервер ждёт открытый поток и не останавливается")
        .unwrap()
        .unwrap();
    let mut rest = Vec::new();
    tokio::time::timeout(PATIENCE, socket.read_to_end(&mut rest))
        .await
        .expect("соединение не закрылось")
        .unwrap();
    assert_eq!(h.services().support_live().streams(), 0);
    h.db.cleanup().await;
}
