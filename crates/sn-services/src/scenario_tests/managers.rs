use super::*;
use crate::alert_channels::{AlertChannels, ChannelInput, ChannelType, ChannelView, Sender};
use crate::alerts::{Alert, AlertsUpdate, RouteInput};
use crate::ext_modules::alerts::{AlertRequest, AlertStatus};
use crate::ext_modules::{Deliverer, InstallRequest};
use serde_json::{Value, json};
use sn_domain::access::{AdminPrincipal, AdminRole};
use sn_domain::alerts::AlertKind;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const PRIMARY: &str = "123456:TEST-primary-token-abcdefgh";
const EXTRA: &str = "777001:TEST-extra-token-abcdefghijk";
const TOKEN: &str = "700100200:TEST-managers-token-abcdefg";
const GROUP: i64 = -100_200_300;
const MOVED: i64 = -100_999_888;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Sent {
    chat: i64,
    thread: Option<i64>,
    text: String,
    parsed: bool,
    url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Topic {
    name: String,
    icon: Option<String>,
    closed: bool,
}

struct World {
    group: i64,
    title: String,
    forum: bool,
    status: &'static str,
    topics_right: bool,
    moved_from: Option<i64>,
    updates: Vec<Value>,
    polled_elsewhere: bool,
    topics: BTreeMap<i64, Topic>,
    next_topic: i64,
    refusals: VecDeque<Value>,
    sent: Vec<Sent>,
}

#[derive(Clone)]
struct Telegram(Arc<Mutex<World>>);

fn refusal(code: u16, description: &str, parameters: Value) -> Value {
    json!({ "ok": false, "error_code": code, "description": description, "parameters": parameters })
}

impl Telegram {
    async fn start() -> (MockServer, Telegram) {
        let telegram = Telegram(Arc::new(Mutex::new(World {
            group: GROUP,
            title: "Менеджеры".into(),
            forum: true,
            status: "administrator",
            topics_right: true,
            moved_from: None,
            updates: Vec::new(),
            polled_elsewhere: false,
            topics: BTreeMap::new(),
            next_topic: 10,
            refusals: VecDeque::new(),
            sent: Vec::new(),
        })));
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path_regex("^/bot"))
            .respond_with(telegram.clone())
            .mount(&server)
            .await;
        (server, telegram)
    }

    fn with<T>(&self, act: impl FnOnce(&mut World) -> T) -> T {
        act(&mut self.0.lock().unwrap())
    }

    fn sent(&self) -> Vec<Sent> {
        self.with(|w| std::mem::take(&mut w.sent))
    }

    fn refuse(&self, code: u16, description: &str, parameters: Value) {
        self.with(|w| w.refusals.push_back(refusal(code, description, parameters)));
    }

    fn topic(&self, name: &str) -> i64 {
        self.with(|w| {
            let found: Vec<i64> = w
                .topics
                .iter()
                .filter(|(_, t)| t.name == name)
                .map(|(id, _)| *id)
                .collect();
            assert_eq!(found.len(), 1, "темы «{name}»: {:?}", w.topics);
            found[0]
        })
    }
}

impl World {
    fn here(&self, chat: i64) -> Result<(), Value> {
        if chat == self.group {
            return Ok(());
        }
        if self.moved_from == Some(chat) {
            return Err(refusal(
                400,
                "Bad Request: group chat was upgraded to a supergroup chat",
                json!({ "migrate_to_chat_id": self.group }),
            ));
        }
        Err(refusal(400, "Bad Request: chat not found", json!({})))
    }

    fn answer(&mut self, name: &str, body: &Value) -> Result<Value, Value> {
        let chat = body["chat_id"].as_i64().unwrap_or_default();
        match name {
            "getMe" => Ok(json!({ "id": 700_100_200, "is_bot": true, "username": "managers_bot" })),
            "getChat" => {
                self.here(chat)?;
                Ok(json!({
                    "id": self.group, "type": "supergroup", "title": self.title,
                    "is_forum": self.forum, "permissions": { "can_manage_topics": false }
                }))
            }
            "getChatMember" => {
                self.here(chat)?;
                assert_eq!(body["user_id"], 700_100_200);
                Ok(json!({ "status": self.status, "can_manage_topics": self.topics_right }))
            }
            "getUpdates" if self.polled_elsewhere => Err(refusal(
                409,
                "Conflict: terminated by other getUpdates request",
                json!({}),
            )),
            "getUpdates" => {
                assert!(body.get("allowed_updates").is_none(), "{body}");
                let offset = body["offset"].as_i64().unwrap_or_default();
                assert!(offset >= 0, "{body}");
                let limit = usize::try_from(body["limit"].as_u64().unwrap()).unwrap();
                let page: Vec<&Value> = self
                    .updates
                    .iter()
                    .filter(|update| update["update_id"].as_i64().unwrap() >= offset)
                    .take(limit)
                    .collect();
                Ok(json!(page))
            }
            "getForumTopicIconStickers" => Ok(json!([
                { "emoji": "💬", "custom_emoji_id": "icon-chat" },
                { "emoji": "🏆", "custom_emoji_id": "icon-cup" }
            ])),
            "createForumTopic" => {
                self.here(chat)?;
                if !self.forum {
                    return Err(refusal(
                        400,
                        "Bad Request: the chat is not a forum",
                        json!({}),
                    ));
                }
                if !self.topics_right {
                    return Err(refusal(
                        400,
                        "Bad Request: not enough rights to create a topic",
                        json!({}),
                    ));
                }
                let id = self.next_topic;
                self.next_topic += 1;
                self.topics.insert(
                    id,
                    Topic {
                        name: body["name"].as_str().unwrap().into(),
                        icon: body["icon_custom_emoji_id"].as_str().map(str::to_string),
                        closed: false,
                    },
                );
                Ok(json!({ "message_thread_id": id }))
            }
            "reopenForumTopic" => {
                if !self.topics_right {
                    return Err(refusal(400, "Bad Request: not enough rights", json!({})));
                }
                let id = body["message_thread_id"].as_i64().unwrap();
                self.topics.get_mut(&id).unwrap().closed = false;
                Ok(json!(true))
            }
            "sendMessage" => {
                if let Some(refused) = self.refusals.pop_front() {
                    return Err(refused);
                }
                self.here(chat)?;
                let thread = body["message_thread_id"].as_i64();
                if let Some(id) = thread {
                    match self.topics.get(&id) {
                        None => {
                            return Err(refusal(
                                400,
                                "Bad Request: message thread not found",
                                json!({}),
                            ));
                        }
                        Some(topic) if topic.closed => {
                            return Err(refusal(400, "Bad Request: TOPIC_CLOSED", json!({})));
                        }
                        Some(_) => {}
                    }
                }
                self.sent.push(Sent {
                    chat,
                    thread,
                    text: body["text"].as_str().unwrap().into(),
                    parsed: body["parse_mode"] == "HTML",
                    url: body["reply_markup"]["inline_keyboard"][0][0]["url"]
                        .as_str()
                        .map(str::to_string),
                });
                Ok(json!({ "message_id": self.sent.len() }))
            }
            other => panic!("неожиданный вызов {other}"),
        }
    }
}

impl Respond for Telegram {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let path = request.url.path();
        let (bot, name) = path.rsplit_once('/').unwrap();
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let answer = if bot == format!("/bot{TOKEN}") {
            self.with(|w| w.answer(name, &body))
        } else {
            Err(refusal(401, "Unauthorized", json!({})))
        };
        match answer {
            Ok(result) => {
                ResponseTemplate::new(200).set_body_json(json!({ "ok": true, "result": result }))
            }
            Err(body) => {
                let code = u16::try_from(body["error_code"].as_u64().unwrap()).unwrap();
                ResponseTemplate::new(code).set_body_json(body)
            }
        }
    }
}

fn session(admin_id: AdminId) -> AdminPrincipal {
    AdminPrincipal {
        admin_id,
        role: AdminRole::Owner,
        permissions: Vec::new(),
        session_id: 1,
        api_key: None,
        utm_links: None,
        utm_sums: false,
        utm_sources: None,
        module_pages: Default::default(),
    }
}

struct Desk {
    env: Env,
    admin: AdminId,
    telegram: Telegram,
    _server: MockServer,
}

impl Desk {
    async fn open() -> Option<Desk> {
        let (server, telegram) = Telegram::start().await;
        let env = env_with_fallbacks(
            ModuleRegistry::catalog_only(),
            EnvFallbacks {
                bot_token: Some(PRIMARY.into()),
                telegram_api: Some(server.uri()),
                public_url: Some("https://panel.example.com".into()),
                ..EnvFallbacks::default()
            },
        )
        .await?;
        let admin = owner(&env.services).await;
        env.services
            .settings_ops()
            .toggle_module(ModuleId::AlertChannels, true, admin)
            .await
            .unwrap();
        Some(Desk {
            env,
            admin,
            telegram,
            _server: server,
        })
    }

    fn services(&self) -> &Services {
        &self.env.services
    }

    fn channels(&self) -> AlertChannels {
        AlertChannels::new(self.services())
    }

    async fn create(&self, input: &ChannelInput) -> ServiceResult<ChannelView> {
        self.channels().create(&session(self.admin), input).await
    }

    async fn update(&self, id: i64, input: &ChannelInput) -> ServiceResult<ChannelView> {
        self.channels()
            .update(&session(self.admin), id, input)
            .await
    }

    async fn ready(&self, kinds: &[AlertKind]) -> ChannelView {
        let channel = self
            .create(&ChannelInput {
                token: Some(TOKEN.into()),
                chat_id: Some(GROUP),
                ..input(kinds)
            })
            .await
            .unwrap();
        assert_eq!(channel.problem, None);
        channel
    }

    async fn round(&self) -> usize {
        Sender::new(self.services().clone()).round().await.unwrap()
    }

    async fn deliver(&self, alerts: Vec<Alert>) {
        let services = self.services();
        let group = services.alerts().config().await.unwrap();
        let tap = crate::alert_channels::Tap::load(services, &group)
            .await
            .unwrap();
        tap.split(services, alerts).await.unwrap();
    }

    async fn later(&self, seconds: i64) {
        let now = self.services().now();
        self.env.clock.set(now + Duration::seconds(seconds));
    }

    async fn queue(&self) -> Vec<(String, i32, Option<String>)> {
        let mut conn = self.services().store().conn().await.unwrap();
        sqlx::query_as("SELECT status, attempts, error FROM alert_channel_queue ORDER BY id")
            .fetch_all(conn.conn())
            .await
            .unwrap()
    }

    async fn view(&self, id: i64) -> ChannelView {
        let overview = self.channels().overview().await.unwrap();
        overview
            .channels
            .into_iter()
            .find(|channel| channel.id == id)
            .unwrap()
    }

    async fn ticket(&self, client: ClientId, body: &str) -> sn_domain::ids::TicketId {
        self.services()
            .support()
            .open(
                client,
                &OpenTicket {
                    subscription_id: None,
                    channel: TicketChannel::Cabinet,
                    subject: Some("Не подключается".into()),
                    body: body.into(),
                },
            )
            .await
            .unwrap();
        let mut conn = self.services().store().conn().await.unwrap();
        let id: i64 = sqlx::query_scalar("SELECT max(id) FROM tickets")
            .fetch_one(conn.conn())
            .await
            .unwrap();
        sn_domain::ids::TicketId(id)
    }

    async fn answer(&self, ticket: sn_domain::ids::TicketId, body: &str) {
        self.services()
            .support()
            .reply(
                ticket,
                &ReplyRequest {
                    body: body.into(),
                    close: false,
                },
                Actor::Admin(self.admin),
            )
            .await
            .unwrap();
    }

    async fn route(&self, kind: AlertKind, on: bool) {
        self.services()
            .alerts()
            .update(
                &AlertsUpdate {
                    routes: vec![RouteInput {
                        kind,
                        on,
                        topic: None,
                    }],
                },
                self.admin,
            )
            .await
            .unwrap();
    }
}

fn input(kinds: &[AlertKind]) -> ChannelInput {
    ChannelInput {
        kind: Some(ChannelType::Telegram),
        name: "Менеджеры".into(),
        url: None,
        email: None,
        endpoint_id: None,
        token: None,
        chat_id: None,
        by_topic: None,
        kinds: kinds.iter().map(|k| k.as_str().to_string()).collect(),
        quiet: None,
    }
}

fn alert(kind: AlertKind, html: &str) -> Alert {
    Alert {
        kind,
        html: html.into(),
        path: "/admin/support".into(),
    }
}

fn said<T: std::fmt::Debug>(result: ServiceResult<T>) -> String {
    result.unwrap_err().to_string()
}

#[tokio::test]
async fn бот_менеджеров_отдельный_и_токен_нигде_не_виден() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let services = desk.services();
    services
        .multi_bots()
        .add("Резерв", EXTRA, desk.admin)
        .await
        .unwrap();
    for (token, expected) in [
        (None, "Вставьте токен бота"),
        (Some("12345"), "Токен выглядит как"),
        (Some(PRIMARY), "Это основной бот панели"),
        (Some(EXTRA), "Это дополнительный бот панели"),
        (
            Some("55501:TEST-unknown-token-abcdefgh"),
            "Telegram не принял токен бота",
        ),
    ] {
        let text = said(
            desk.create(&ChannelInput {
                token: token.map(str::to_string),
                ..input(&[AlertKind::Support])
            })
            .await,
        );
        assert!(text.contains(expected), "{token:?}: {text}");
    }
    assert!(
        desk.channels()
            .overview()
            .await
            .unwrap()
            .channels
            .is_empty()
    );

    let channel = desk
        .create(&ChannelInput {
            token: Some(format!("  {TOKEN} ")),
            ..input(&[AlertKind::Support])
        })
        .await
        .unwrap();
    let telegram = channel.telegram.as_ref().unwrap();
    assert_eq!(telegram.bot, "managers_bot");
    assert_eq!(telegram.chat_id, None);
    assert!(telegram.by_topic);
    assert_eq!(
        channel.problem.as_deref(),
        Some("осталось подключить группу")
    );

    let client = telegram_client(services, 7_601).await;
    assert!(services.alerts().collect().await.unwrap().is_empty());
    desk.ticket(client, "Не открывается сайт").await;
    let sender = Sender::new(services.clone());
    assert!(!sender.collect(false).await.unwrap());
    assert!(desk.queue().await.is_empty());
    assert!(!desk.channels().test(channel.id).await.unwrap().ok);

    let mut conn = services.store().conn().await.unwrap();
    let seen: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM audit_log WHERE details::text LIKE '%TEST-managers%') \
              + (SELECT count(*) FROM alert_channels c WHERE to_jsonb(c)::text LIKE '%TEST-managers%') \
              + (SELECT count(*) FROM settings WHERE value::text LIKE '%TEST-managers%')",
    )
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(seen, 0);
    let details: Value = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'alert_channels.created' ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(details["bot"], "@managers_bot");
    drop(conn);
    assert!(
        !serde_json::to_string(&channel)
            .unwrap()
            .contains("TEST-managers")
    );
    desk.env.db.cleanup().await;
}

#[tokio::test]
async fn группа_находится_по_ссылке_и_получает_обращение_и_ответ_в_одной_теме() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let services = desk.services();
    let client = telegram_client(services, 7_602).await;
    let channel = desk
        .create(&ChannelInput {
            token: Some(TOKEN.into()),
            ..input(&[
                AlertKind::Support,
                AlertKind::SupportReplies,
                AlertKind::Prizes,
            ])
        })
        .await
        .unwrap();
    let link = desk.channels().group_link(channel.id).await.unwrap();
    assert_eq!(link.expires_at, start() + Duration::minutes(30));
    let code = link
        .link
        .strip_prefix("https://t.me/managers_bot?startgroup=alerts_")
        .and_then(|rest| rest.strip_suffix("&admin=manage_topics"))
        .unwrap()
        .to_string();

    let by = session(desk.admin);
    let nothing = desk.channels().find_group(&by, channel.id).await.unwrap();
    assert!(!nothing.found);
    assert_eq!(nothing.problem, None);
    desk.telegram.with(|w| w.polled_elsewhere = true);
    let busy = desk.channels().find_group(&by, channel.id).await.unwrap();
    assert!(!busy.found);
    assert!(busy.problem.unwrap().contains("уже опрашивает другая"));
    desk.telegram.with(|w| {
        w.polled_elsewhere = false;
        w.updates = (1..=100)
            .map(|n| {
                json!({ "update_id": n, "message": { "chat": { "id": -5, "type": "group" },
                "text": "/start alerts_чужой" } })
            })
            .collect();
        w.updates.push(
            json!({ "update_id": 101, "message": { "chat": { "id": GROUP, "type": "supergroup" },
                "text": format!("/start@managers_bot alerts_{code}") } }),
        );
    });
    let found = desk.channels().find_group(&by, channel.id).await.unwrap();
    assert!(found.found, "{found:?}");
    assert_eq!(found.problem, None);
    let telegram = found.channel.telegram.unwrap();
    assert_eq!(telegram.chat_id, Some(GROUP));
    assert_eq!(telegram.title.as_deref(), Some("Менеджеры"));
    assert!(telegram.forum);
    assert_eq!(found.channel.problem, None);
    let hello = desk.telegram.sent();
    assert_eq!(hello.len(), 1);
    assert_eq!((hello[0].chat, hello[0].thread), (GROUP, None));
    assert!(hello[0].text.contains("Канал «Менеджеры» настроен"));
    assert!(
        desk.channels()
            .find_group(&by, channel.id)
            .await
            .unwrap()
            .found
    );
    assert!(desk.telegram.sent().is_empty());

    let sender = Sender::new(services.clone());
    assert!(sender.collect(false).await.unwrap());
    let ticket = desk.ticket(client, "Не открывается <b>сайт</b>").await;
    sender.collect(false).await.unwrap();
    assert_eq!(desk.round().await, 1);
    desk.answer(ticket, "Обновите подписку").await;
    desk.answer(ticket, "И перезапустите приложение").await;
    sender.collect(false).await.unwrap();
    assert_eq!(desk.round().await, 1);
    let topic = desk.telegram.topic("Поддержка");
    assert_eq!(
        desk.telegram
            .with(|w| w.topics.clone())
            .values()
            .map(|t| (t.name.as_str(), t.icon.as_deref()))
            .collect::<Vec<_>>(),
        vec![("Поддержка", Some("icon-chat"))]
    );
    let sent = desk.telegram.sent();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent.iter().all(|m| m.thread == Some(topic) && m.parsed));
    assert!(
        sent[0]
            .text
            .contains("Не открывается &lt;b&gt;сайт&lt;/b&gt;")
    );
    let reply = &sent[1].text;
    assert!(
        reply.starts_with(&format!("<b>Ответ в обращении №{}</b>", ticket.0)),
        "{reply}"
    );
    for part in [
        "Клиент: ",
        "Тема: Не подключается",
        "Администратор: owner@example.com",
        "«И перезапустите приложение»",
        "Сообщений: 2",
    ] {
        assert!(reply.contains(part), "{part}: {reply}");
    }
    assert_eq!(
        sent[1].url.as_deref(),
        Some(
            format!(
                "https://panel.example.com/admin/support?ticket={}",
                ticket.0
            )
            .as_str()
        )
    );

    let again = desk.channels().group_link(channel.id).await.unwrap();
    assert_ne!(again.link, link.link);
    desk.later(31 * 60).await;
    assert_eq!(
        code_of(desk.channels().find_group(&by, channel.id).await),
        "alert_channels.link_expired"
    );
    desk.env.db.cleanup().await;
}

fn code_of<T: std::fmt::Debug>(result: ServiceResult<T>) -> &'static str {
    result.unwrap_err().code()
}

#[tokio::test]
async fn группа_подключается_по_номеру_и_без_права_на_темы_пишет_в_общий_чат() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let with_group = |chat_id: i64| ChannelInput {
        token: Some(TOKEN.into()),
        chat_id: Some(chat_id),
        ..input(&[AlertKind::Withdrawals])
    };
    assert!(said(desk.create(&with_group(200_300)).await).contains("начинается с минуса"));
    assert!(said(desk.create(&with_group(-42)).await).contains("группа не найдена"));
    desk.telegram.with(|w| w.status = "left");
    assert!(said(desk.create(&with_group(GROUP)).await).contains("бота нет в этой группе"));
    desk.telegram.with(|w| {
        w.status = "administrator";
        w.topics_right = false;
    });
    let channel = desk.create(&with_group(GROUP)).await.unwrap();
    assert_eq!(channel.target.as_deref(), Some("Менеджеры"));
    let telegram = channel.telegram.unwrap();
    assert!(
        telegram
            .topics_problem
            .unwrap()
            .contains("«Управление темами»")
    );

    desk.deliver(vec![alert(AlertKind::Withdrawals, "Заявка №1")])
        .await;
    assert_eq!(desk.round().await, 1);
    assert_eq!(desk.telegram.sent()[0].thread, None);

    desk.telegram.with(|w| w.topics_right = true);
    let checked = desk.channels().test(channel.id).await.unwrap();
    assert!(checked.ok, "{checked:?}");
    desk.telegram.sent();
    assert_eq!(
        desk.view(channel.id).await.telegram.unwrap().topics_problem,
        None
    );
    desk.deliver(vec![alert(AlertKind::Withdrawals, "Заявка №2")])
        .await;
    assert_eq!(desk.round().await, 1);
    let topic = desk.telegram.topic("Выводы");
    assert_eq!(desk.telegram.sent()[0].thread, Some(topic));

    desk.update(
        channel.id,
        &ChannelInput {
            by_topic: Some(false),
            ..input(&[AlertKind::Withdrawals])
        },
    )
    .await
    .unwrap();
    desk.deliver(vec![alert(AlertKind::Withdrawals, "Заявка №3")])
        .await;
    assert_eq!(desk.round().await, 1);
    assert_eq!(desk.telegram.sent()[0].thread, None);

    let mut conn = desk.services().store().conn().await.unwrap();
    let changed: Value = sqlx::query_scalar(
        "SELECT details -> 'changed' FROM audit_log WHERE action = 'alert_channels.updated' \
         ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(changed, json!(["by_topic"]));
    drop(conn);
    desk.env.db.cleanup().await;
}

#[tokio::test]
async fn удалённая_и_закрытая_тема_и_переезд_группы_не_теряют_сообщения() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let channel = desk.ready(&[AlertKind::Prizes, AlertKind::Support]).await;
    let prize = |n: u32| alert(AlertKind::Prizes, &format!("Приз {n}"));

    desk.deliver(vec![prize(1)]).await;
    assert_eq!(desk.round().await, 1);
    let first = desk.telegram.topic("Призы");
    desk.telegram.with(|w| {
        assert_eq!(w.topics[&first].icon.as_deref(), Some("icon-cup"));
        w.topics.clear();
    });
    desk.deliver(vec![prize(2)]).await;
    assert_eq!(desk.round().await, 1);
    let second = desk.telegram.topic("Призы");
    assert_ne!(first, second);

    desk.telegram
        .with(|w| w.topics.get_mut(&second).unwrap().closed = true);
    desk.deliver(vec![prize(3)]).await;
    assert_eq!(desk.round().await, 1);
    desk.telegram.with(|w| {
        assert!(!w.topics[&second].closed);
        w.topics.get_mut(&second).unwrap().closed = true;
        w.topics_right = false;
    });
    desk.deliver(vec![prize(4)]).await;
    assert_eq!(desk.round().await, 1);
    let sent = desk.telegram.sent();
    assert_eq!(
        sent.iter()
            .map(|m| (m.text.as_str(), m.thread))
            .collect::<Vec<_>>(),
        vec![
            ("Приз 1", Some(first)),
            ("Приз 2", Some(second)),
            ("Приз 3", Some(second)),
            ("Приз 4", None)
        ]
    );

    desk.telegram.with(|w| {
        w.topics_right = true;
        w.group = MOVED;
        w.moved_from = Some(GROUP);
        w.topics.clear();
    });
    desk.deliver(vec![prize(5), alert(AlertKind::Support, "Обращение")])
        .await;
    assert_eq!(desk.round().await, 2);
    let sent = desk.telegram.sent();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent.iter().all(|m| m.chat == MOVED && m.thread.is_some()));
    let view = desk.view(channel.id).await;
    assert_eq!(view.telegram.unwrap().chat_id, Some(MOVED));
    assert_eq!(view.last_error, None);

    desk.telegram.with(|w| {
        w.forum = false;
        w.topics.clear();
    });
    desk.deliver(vec![alert(AlertKind::Prizes, "Приз 6")]).await;
    assert_eq!(desk.round().await, 1);
    assert_eq!(desk.telegram.sent()[0].thread, None);
    assert!(!desk.view(channel.id).await.telegram.unwrap().forum);
    desk.env.db.cleanup().await;
}

#[tokio::test]
async fn бота_вернули_в_группу_и_ждавшее_сообщение_приходит_в_свою_тему() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let channel = desk.ready(&[AlertKind::Prizes]).await;
    desk.telegram.with(|w| w.group = MOVED);
    desk.deliver(vec![alert(AlertKind::Prizes, "Приз 1")]).await;
    assert_eq!(desk.round().await, 0);
    let view = desk.view(channel.id).await;
    assert_eq!(view.pending, 1);
    assert!(
        view.last_error
            .unwrap()
            .contains("проверьте ID и что бот в неё добавлен")
    );
    assert_eq!(view.telegram.unwrap().topics_problem, None);
    desk.telegram.with(|w| w.group = GROUP);
    desk.later(31).await;
    assert_eq!(desk.round().await, 1);
    let topic = desk.telegram.topic("Призы");
    assert_eq!(desk.telegram.sent()[0].thread, Some(topic));
    assert_eq!(desk.view(channel.id).await.last_error, None);
    desk.env.db.cleanup().await;
}

#[tokio::test]
async fn непринятая_разметка_и_кнопка_не_роняют_сообщение_а_запрет_писать_ждёт() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let channel = desk.ready(&[AlertKind::Withdrawals]).await;
    let request = || alert(AlertKind::Withdrawals, "<b>Заявка</b> a &lt; b");
    desk.telegram.refuse(
        400,
        "Bad Request: inline keyboard button URL 'https://panel.example.com/' is invalid: Wrong HTTP URL",
        json!({}),
    );
    desk.telegram.refuse(
        400,
        "Bad Request: can't parse entities: unexpected end tag",
        json!({}),
    );
    desk.deliver(vec![request()]).await;
    assert_eq!(desk.round().await, 1);
    let sent = desk.telegram.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].text, "Заявка a &lt; b");
    assert_eq!(sent[0].url, None);

    for (code, text) in [
        (
            400,
            "Bad Request: not enough rights to send text messages to the chat",
        ),
        (403, "Forbidden: bot was kicked from the supergroup chat"),
    ] {
        desk.telegram.refuse(code, text, json!({}));
        desk.deliver(vec![request(), request()]).await;
        assert_eq!(desk.round().await, 0);
        let waiting: Vec<_> = desk
            .queue()
            .await
            .into_iter()
            .filter(|(status, ..)| status == "pending")
            .collect();
        assert_eq!(waiting.len(), 2, "{waiting:?}");
        assert!(waiting.iter().all(|(_, attempts, error)| {
            *attempts == 1
                && error
                    .as_deref()
                    .unwrap()
                    .contains("не может писать в группу")
        }));
        assert!(desk.view(channel.id).await.last_error.is_some());
        desk.later(31).await;
        assert_eq!(desk.round().await, 2);
        assert_eq!(desk.view(channel.id).await.last_error, None);
        desk.telegram.sent();
    }

    desk.telegram
        .refuse(400, "Bad Request: message is too long", json!({}));
    desk.deliver(vec![request(), request()]).await;
    assert_eq!(desk.round().await, 1);
    let rows = desk.queue().await;
    assert_eq!(rows.iter().filter(|r| r.0 == "failed").count(), 1);
    assert!(rows.iter().all(|r| r.0 != "pending"));
    desk.env.db.cleanup().await;
}

#[tokio::test]
async fn группа_получает_не_больше_18_сообщений_в_минуту_и_ждёт_когда_просит_telegram() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    desk.ready(&[AlertKind::Withdrawals]).await;
    let many: Vec<Alert> = (1..=30)
        .map(|n| alert(AlertKind::Withdrawals, &format!("Заявка №{n}")))
        .collect();
    desk.deliver(many).await;
    let mut sent = 0;
    for _ in 0..12 {
        sent += desk.round().await;
    }
    assert_eq!(sent, 18);
    desk.later(61).await;
    desk.telegram.refuse(
        429,
        "Too Many Requests: retry after 40",
        json!({ "retry_after": 40 }),
    );
    assert_eq!(desk.round().await, 0);
    assert_eq!(desk.round().await, 0);
    desk.later(40).await;
    assert_eq!(desk.round().await, 0);
    desk.later(2).await;
    for _ in 0..6 {
        sent += desk.round().await;
    }
    assert_eq!(sent, 30);
    let texts: Vec<String> = desk.telegram.sent().into_iter().map(|m| m.text).collect();
    let expected: Vec<String> = (1..=30).map(|n| format!("Заявка №{n}")).collect();
    assert_eq!(texts, expected);
    assert!(
        desk.queue()
            .await
            .iter()
            .all(|(status, attempts, _)| status == "sent" && *attempts == 1)
    );
    desk.env.db.cleanup().await;
}

#[tokio::test]
async fn смена_бота_без_доступа_к_группе_отключает_её_и_удаление_стирает_токен() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let channel = desk.ready(&[AlertKind::Withdrawals]).await;
    desk.deliver(vec![alert(AlertKind::Withdrawals, "Заявка №1")])
        .await;
    desk.telegram.with(|w| w.status = "left");
    let updated = desk
        .update(
            channel.id,
            &ChannelInput {
                token: Some(TOKEN.into()),
                ..input(&[AlertKind::Withdrawals])
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.telegram.unwrap().chat_id, None);
    assert_eq!(
        updated.problem.as_deref(),
        Some("осталось подключить группу")
    );
    assert_eq!(desk.round().await, 0);
    assert_eq!(
        desk.queue().await,
        vec![(
            "skipped".to_string(),
            0,
            Some("группа отключена".to_string())
        )]
    );
    let key = format!("alert_channels.{}.token", channel.id);
    let stored = async || -> i64 {
        let mut conn = desk.services().store().conn().await.unwrap();
        sqlx::query_scalar("SELECT count(*) FROM secrets WHERE key = $1")
            .bind(&key)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(stored().await, 1);
    desk.channels()
        .delete(&session(desk.admin), channel.id)
        .await
        .unwrap();
    assert_eq!(stored().await, 0);
    desk.env.db.cleanup().await;
}

#[tokio::test]
async fn ответы_поддержки_и_призы_в_основной_группе_выключены_и_старое_не_приходит() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let services = desk.services();
    let client = telegram_client(services, 7_603).await;
    set_bot(services).await;
    let link = services.alerts().link().await.unwrap();
    let code = link
        .link
        .split("startgroup=alerts_")
        .nth(1)
        .and_then(|rest| rest.strip_suffix("&admin=manage_topics"))
        .unwrap()
        .to_string();
    assert!(
        services
            .alerts()
            .bind_group(&code, -100_500, Some("Админы".into()), true)
            .await
            .unwrap()
    );
    let of = |alerts: Vec<Alert>, kind: AlertKind| -> Vec<String> {
        alerts
            .into_iter()
            .filter(|a| a.kind == kind)
            .map(|a| a.html)
            .collect()
    };
    services.alerts().collect().await.unwrap();
    let ticket = desk.ticket(client, "Когда придёт приз?").await;
    desk.answer(ticket, "Старый ответ").await;
    let got = services.alerts().collect().await.unwrap();
    assert!(of(got, AlertKind::SupportReplies).is_empty());

    desk.route(AlertKind::SupportReplies, true).await;
    let got = services.alerts().collect().await.unwrap();
    assert!(of(got, AlertKind::SupportReplies).is_empty());
    desk.answer(ticket, "Новый ответ").await;
    let got = of(
        services.alerts().collect().await.unwrap(),
        AlertKind::SupportReplies,
    );
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].contains("«Новый ответ»"), "{}", got[0]);
    assert!(!got[0].contains("Сообщений"), "{}", got[0]);
    assert!(
        of(
            services.alerts().collect().await.unwrap(),
            AlertKind::SupportReplies
        )
        .is_empty()
    );
    desk.route(AlertKind::SupportReplies, false).await;
    desk.answer(ticket, "Пока выключено").await;
    services.alerts().collect().await.unwrap();
    desk.route(AlertKind::SupportReplies, true).await;
    let got = services.alerts().collect().await.unwrap();
    assert!(of(got, AlertKind::SupportReplies).is_empty());
    desk.env.db.cleanup().await;
}

#[tokio::test]
async fn свой_приз_конкурса_приходит_менеджерам() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let services = desk.services();
    let client = telegram_client(services, 7_604).await;
    let won = async |place: i32| {
        let mut conn = services.store().conn().await.unwrap();
        let contest: i64 = sqlx::query_scalar(
            "INSERT INTO contests (title, prize, winners, starts_at, ends_at, seed, seed_hash) \
             VALUES ('Розыгрыш <лето>', $1, 2, now() - interval '2 days', now(), $2, 'hash') RETURNING id",
        )
        .bind(json!({ "kind": "tiered", "tiers": [
            { "from_place": 1, "to_place": 1, "prize": { "kind": "custom", "title": "Наушники" } },
            { "from_place": 2, "to_place": 2, "prize": { "kind": "days", "days": 30 } }
        ] }))
        .bind(vec![7u8; 32])
        .fetch_one(conn.conn())
        .await
        .unwrap();
        for kind in ["prize_manual", "prize_issued"] {
            sqlx::query(
                "INSERT INTO contest_log (contest_id, kind, text, details) VALUES ($1, $2, 'Приз', $3)",
            )
            .bind(contest)
            .bind(kind)
            .bind(json!({ "client_id": client.0, "place": place }))
            .execute(conn.conn())
            .await
            .unwrap();
        }
        contest
    };
    won(1).await;
    desk.ready(&[AlertKind::Prizes]).await;
    let sender = Sender::new(services.clone());
    sender.collect(false).await.unwrap();
    assert_eq!(desk.round().await, 0);
    let contest = won(1).await;
    sender.collect(false).await.unwrap();
    assert_eq!(desk.round().await, 1);
    let sent = desk.telegram.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    let text = &sent[0].text;
    assert!(text.starts_with("<b>Приз в конкурсе</b>"), "{text}");
    assert!(text.contains("Приз: Наушники"), "{text}");
    assert!(
        text.contains("Конкурс: «Розыгрыш &lt;лето&gt;», место 1"),
        "{text}"
    );
    assert_eq!(
        sent[0].url.as_deref(),
        Some(format!("https://panel.example.com/admin/m/contests/{contest}").as_str())
    );
    desk.env.db.cleanup().await;
}

fn prize(client: ClientId, event: &str, title: &str) -> AlertRequest {
    AlertRequest {
        kind: "prize".into(),
        event: event.into(),
        reference: "win:a1".into(),
        client_id: client,
        title: title.into(),
        source: None,
        at: None,
        note: None,
    }
}

async fn game(desk: &Desk) -> AdminPrincipal {
    let source = json!({
        "format": 1,
        "id": "game",
        "name": "Бонус-игра",
        "version": "1.0.0",
        "author": "Студия Пример",
        "webhook": "https://game.example.com/events",
        "events": ["client_registered"],
        "permissions": ["clients_read"]
    })
    .to_string();
    let parsed = crate::ext_modules::manifest::parse(&source).unwrap();
    let installed = desk
        .services()
        .ext_modules()
        .install(
            &session(desk.admin),
            &InstallRequest {
                manifest: source,
                permissions: parsed.permissions,
                events: parsed.events,
                update: None,
                webhook: parsed.webhook,
                page: None,
            },
        )
        .await
        .unwrap();
    desk.services()
        .api_keys()
        .principal(&installed.credentials.unwrap().api_key)
        .await
        .unwrap()
}

#[tokio::test]
async fn приз_из_модуля_приходит_менеджерам_один_раз_а_контакты_стираются_через_неделю() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let services = desk.services();
    let client = telegram_client(services, 7_605).await;
    let game = game(&desk).await;
    let modules = services.ext_modules();

    let early = modules
        .alert(&game, &prize(client, "won", "Наушники <X>"))
        .await
        .unwrap();
    assert_eq!(early.status, AlertStatus::Accepted);
    assert!(!early.listening);
    desk.ready(&[AlertKind::Prizes]).await;
    let again = modules
        .alert(&game, &prize(client, "won", "Наушники <X>"))
        .await
        .unwrap();
    assert_eq!(again.status, AlertStatus::Duplicate);
    assert!(again.listening);
    let contacts = modules
        .alert(
            &game,
            &AlertRequest {
                source: Some("Колесо призов".into()),
                note: Some("Анна,\n+7 900 000-00-00".into()),
                ..prize(client, "contacts", "Наушники <X>")
            },
        )
        .await
        .unwrap();
    assert_eq!(contacts.status, AlertStatus::Accepted);
    assert_eq!(
        (contacts.reference.as_str(), contacts.event.as_str()),
        ("win:a1", "contacts")
    );
    modules
        .alert(
            &game,
            &AlertRequest {
                reference: "win:a2".into(),
                at: Some(start() - Duration::hours(2)),
                ..prize(client, "won", "Колонка")
            },
        )
        .await
        .unwrap();

    let sender = Sender::new(services.clone());
    sender.collect(false).await.unwrap();
    assert_eq!(desk.round().await, 3);
    sender.collect(false).await.unwrap();
    assert_eq!(desk.round().await, 0);
    let sent = desk.telegram.sent();
    let topic = desk.telegram.topic("Призы");
    assert!(sent.iter().all(|m| m.thread == Some(topic)), "{sent:?}");
    let link = format!("https://panel.example.com/admin/clients/{}", client.0);
    assert!(sent.iter().all(|m| m.url.as_deref() == Some(&link)));
    assert_eq!(
        sent[0].text,
        "<b>Физический приз</b>\nКлиент: Алексей (@morozov_a)\nПриз: Наушники &lt;X&gt;\nОткуда: Бонус-игра"
    );
    assert_eq!(
        sent[1].text,
        "<b>Контакты для приза</b>\nКлиент: Алексей (@morozov_a)\nПриз: Наушники &lt;X&gt;\n\
         Откуда: Колесо призов\nКонтакты: Анна, +7 900 000-00-00"
    );
    assert!(sent[2].text.contains("\nКогда: "), "{}", sent[2].text);

    let notes = async || -> Vec<Option<String>> {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query_scalar("SELECT note FROM ext_module_alerts ORDER BY id")
            .fetch_all(conn.conn())
            .await
            .unwrap()
    };
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query("UPDATE ext_module_alerts SET created_at = $1")
        .bind(services.now())
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    let deliverer = Deliverer::new(services.clone());
    desk.later(6 * 86_400).await;
    deliverer.cleanup().await.unwrap();
    assert!(notes().await[1].is_some());
    desk.later(2 * 86_400).await;
    deliverer.cleanup().await.unwrap();
    assert_eq!(notes().await, vec![None, None, None]);
    let late = modules
        .alert(&game, &prize(client, "won", "Наушники <X>"))
        .await
        .unwrap();
    assert_eq!(late.status, AlertStatus::Duplicate);
    desk.env.db.cleanup().await;
}

#[tokio::test]
async fn неверное_сообщение_о_призе_отклоняется_и_старое_не_приходит() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let services = desk.services();
    let client = telegram_client(services, 7_606).await;
    let game = game(&desk).await;
    let modules = services.ext_modules();
    let fine = || prize(client, "won", "Наушники");
    for (request, expected) in [
        (
            AlertRequest {
                kind: "sale".into(),
                ..fine()
            },
            "alert.invalid",
        ),
        (
            AlertRequest {
                event: "lost".into(),
                ..fine()
            },
            "alert.invalid",
        ),
        (
            AlertRequest {
                title: " \n ".into(),
                ..fine()
            },
            "alert.invalid",
        ),
        (
            AlertRequest {
                title: "я".repeat(201),
                ..fine()
            },
            "alert.invalid",
        ),
        (
            AlertRequest {
                note: Some("я".repeat(301)),
                ..fine()
            },
            "alert.invalid",
        ),
        (
            AlertRequest {
                reference: "плохая ссылка".into(),
                ..fine()
            },
            "reward.reference",
        ),
        (
            AlertRequest {
                client_id: ClientId(client.0 + 1_000),
                ..fine()
            },
            "alert.client",
        ),
    ] {
        assert_eq!(code_of(modules.alert(&game, &request).await), expected);
    }
    assert_eq!(
        code_of(modules.alert(&session(desk.admin), &fine()).await),
        "ext_modules.not_module"
    );
    let mut accepted = 0;
    let refused = loop {
        let request = AlertRequest {
            reference: format!("win:{accepted}"),
            ..fine()
        };
        match modules.alert(&game, &request).await {
            Ok(_) => accepted += 1,
            Err(err) => break err,
        }
    };
    assert_eq!(refused.code(), RATE_LIMITED);
    assert_eq!(accepted, 119);

    desk.later(25 * 3_600).await;
    desk.ready(&[AlertKind::Prizes]).await;
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query("UPDATE ext_module_alerts SET created_at = $1")
        .bind(start())
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    Sender::new(services.clone()).collect(false).await.unwrap();
    assert_eq!(desk.round().await, 0);
    desk.env.db.cleanup().await;
}

#[tokio::test]
async fn реквизиты_вывода_видны_только_в_telegram_команды() {
    const WALLET: &str = "TJRyWwFs9wTFGZg3JbrVriFbNfCug5tDeC";
    let Some(desk) = Desk::open().await else {
        return;
    };
    let services = desk.services();
    let client = telegram_client(services, 7_640).await;
    let managers = desk.ready(&[AlertKind::Withdrawals]).await;
    let mut outside = Vec::new();
    for (kind, name, url, email) in [
        (
            ChannelType::Discord,
            "Discord",
            Some("https://discord.com/api/webhooks/1/discordtoken"),
            None,
        ),
        (
            ChannelType::Slack,
            "Slack",
            Some("https://hooks.slack.com/services/T1/B2/slacktoken"),
            None,
        ),
        (ChannelType::Email, "Почта", None, Some("ops@example.com")),
    ] {
        let channel = desk
            .create(&ChannelInput {
                kind: Some(kind),
                name: name.into(),
                url: url.map(str::to_string),
                email: email.map(str::to_string),
                ..input(&[AlertKind::Withdrawals])
            })
            .await
            .unwrap();
        outside.push(channel.id);
    }
    {
        let mut conn = services.store().conn().await.unwrap();
        let webhook: i64 = sqlx::query_scalar(
            "INSERT INTO alert_channels (kind, name, kinds) \
             VALUES ('webhook', 'CRM', ARRAY['withdrawals']) RETURNING id",
        )
        .fetch_one(conn.conn())
        .await
        .unwrap();
        outside.push(webhook);
    }
    set_bot(services).await;
    let link = services.alerts().link().await.unwrap().link;
    let code = link
        .split_once("startgroup=alerts_")
        .and_then(|(_, rest)| rest.split('&').next())
        .unwrap();
    assert!(
        services
            .alerts()
            .bind_group(code, -100_500, Some("Админы".into()), false)
            .await
            .unwrap()
    );
    assert!(services.alerts().collect().await.unwrap().is_empty());
    let id: i64 = {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query_scalar(
            "INSERT INTO referral_withdrawals (client_id, amount_minor, currency, method, details) \
             VALUES ($1, 1500, 'USD', 'usdt_trc20', $2) RETURNING id",
        )
        .bind(client.0)
        .bind(WALLET)
        .fetch_one(conn.conn())
        .await
        .unwrap()
    };
    let short = format!(
        "<b>Заявка на вывод №{id}</b>\nКлиент: Алексей (@morozov_a)\nСумма: $15.00, USDT (TRC20)"
    );
    let full = format!("{short}\nКошелёк: <code>{WALLET}</code>");

    let got = services.alerts().collect().await.unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].html, full);

    let mut conn = services.store().conn().await.unwrap();
    let queued: Vec<(i64, String)> =
        sqlx::query_as("SELECT channel_id, html FROM alert_channel_queue ORDER BY channel_id")
            .fetch_all(conn.conn())
            .await
            .unwrap();
    let mut wanted = vec![(managers.id, full.clone())];
    wanted.extend(outside.into_iter().map(|id| (id, short.clone())));
    assert_eq!(queued, wanted);
    let leaked: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM audit_log a WHERE to_jsonb(a)::text LIKE '%' || $1 || '%') \
              + (SELECT count(*) FROM domain_events e WHERE to_jsonb(e)::text LIKE '%' || $1 || '%') \
              + (SELECT count(*) FROM notifications_sent n WHERE to_jsonb(n)::text LIKE '%' || $1 || '%')",
    )
    .bind(WALLET)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(leaked, 0);
    sqlx::query("DELETE FROM alert_channel_queue WHERE channel_id <> $1")
        .bind(managers.id)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    assert_eq!(desk.round().await, 1);
    let sent = desk.telegram.sent();
    assert_eq!(sent[0].text, full);
    assert!(sent[0].parsed);
    desk.env.db.cleanup().await;
}
