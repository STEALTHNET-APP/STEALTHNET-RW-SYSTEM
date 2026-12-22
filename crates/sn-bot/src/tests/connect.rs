use super::reference::{
    Bench, bench, english, now, person, press, public_site, put_setting, say, with_subscriptions,
};
use super::*;
use sn_domain::bot_connect::{BotConnect, Picks};
use sn_domain::bot_content::ButtonOverride;
use sn_domain::bot_layout::MenuMode;
use sn_domain::connect::{ConnectApp, ConnectApps, LinkButton, Platform, Step, Text};
use sn_domain::ids::{RemnaUserId, SubscriptionId};
use sn_domain::settings::{ClientAccess, keys};
use sn_domain::subscription::{RemnaMirror, SubscriptionStatus};
use sn_remnawave::fake::{FakeRemnawave, Fault, sample_user};
use sn_services::bot_content::ContentUpdate;
use sn_services::bot_layout::LayoutUpdate;
use std::collections::BTreeMap;

const SITE: &str = "https://vpn.example.com";

fn app(id: &str, name: &str, link: Option<&str>, stores: &[&str]) -> ConnectApp {
    ConnectApp {
        id: id.into(),
        name: name.into(),
        icon: None,
        enabled: true,
        featured: false,
        steps: vec![
            Step::Install {
                text: Text::default(),
                buttons: stores
                    .iter()
                    .enumerate()
                    .map(|(n, label)| LinkButton {
                        label: Text::new(label, label),
                        url: format!("https://store.example.com/{id}/{n}"),
                    })
                    .collect(),
            },
            Step::Add {
                text: Text::default(),
                link: link.map(str::to_string),
            },
            Step::Connect {
                text: Text::default(),
                buttons: Vec::new(),
            },
        ],
    }
}

async fn apps(bench: &Bench, list: Vec<(Platform, Vec<ConnectApp>)>) {
    let apps = ConnectApps(list.into_iter().collect()).full();
    put_setting(&bench.services, keys::CONNECT_APPS, serde_json::json!(apps)).await;
}

async fn switch(bench: &Bench, on: bool, picks: Option<Picks>) {
    bench
        .services
        .bot_layout()
        .update(
            &LayoutUpdate {
                connect: Some(BotConnect {
                    on,
                    apps: picks,
                    ..BotConnect::default()
                }),
                ..LayoutUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
}

async fn in_menu(bench: &Bench, menu: bool) {
    bench
        .services
        .bot_layout()
        .update(
            &LayoutUpdate {
                connect: Some(BotConnect {
                    on: true,
                    menu,
                    ..BotConnect::default()
                }),
                ..LayoutUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
}

async fn expire(bench: &Bench, id: i64) {
    let mut conn = bench.db.store.conn().await.unwrap();
    conn.subscriptions()
        .apply_mirror(
            SubscriptionId(id),
            &RemnaMirror {
                status: Some(SubscriptionStatus::Expired),
                expire_at: Some(now() - chrono::Duration::days(1)),
                ..RemnaMirror::default()
            },
        )
        .await
        .unwrap();
}

struct Person {
    from: serde_json::Value,
    ids: Vec<i64>,
    remna: Arc<FakeRemnawave>,
}

async fn client(
    bench: &Bench,
    remna: &Arc<FakeRemnawave>,
    telegram: i64,
    locale: &str,
    count: usize,
) -> Person {
    let from = person(telegram, locale, None);
    handle_update(&bench.ctx, say(telegram, &from, "/start")).await;
    for index in 0..count as i64 {
        let id = telegram * 10 + index;
        let mut user = sample_user(id, &format!("reference_{id}"));
        user.expire_at = now() + chrono::Duration::days(20);
        remna.insert_user(user);
    }
    let client =
        with_subscriptions(bench, telegram, &vec![SubscriptionStatus::Active; count]).await;
    let mut conn = bench.services.store().conn().await.unwrap();
    let ids = conn
        .subscriptions()
        .by_client(client)
        .await
        .unwrap()
        .iter()
        .map(|s| s.id.0)
        .collect();
    Person {
        from,
        ids,
        remna: remna.clone(),
    }
}

async fn tap(bench: &Bench, person: &Person, data: &str) -> Shown {
    bench.services.set_remna(Some(person.remna.clone()));
    let seen = bench.server.received_requests().await.unwrap().len();
    handle_update(&bench.ctx, press(1_000 + seen as i64, &person.from, data)).await;
    last_shown(bench, seen).await
}

async fn last_shown(bench: &Bench, seen: usize) -> Shown {
    let body = bench
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .skip(seen)
        .filter(|r| {
            let path = r.url.path();
            path.ends_with("/editMessageText") || path.ends_with("/sendMessage")
        })
        .filter_map(|r| serde_json::from_slice::<serde_json::Value>(&r.body).ok())
        .next_back()
        .unwrap();
    let rows = body["reply_markup"]["inline_keyboard"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|row| {
            row.as_array()
                .unwrap()
                .iter()
                .map(|b| {
                    let target = ["callback_data", "url"]
                        .iter()
                        .find_map(|key| b[*key].as_str())
                        .or_else(|| b["copy_text"]["text"].as_str())
                        .unwrap_or_default();
                    (b["text"].as_str().unwrap().to_string(), target.to_string())
                })
                .collect()
        })
        .collect();
    Shown {
        text: body["text"].as_str().unwrap().to_string(),
        rows,
    }
}

#[derive(Debug)]
struct Shown {
    text: String,
    rows: Vec<Vec<(String, String)>>,
}

impl Shown {
    fn flat(&self) -> Vec<(&str, &str)> {
        self.rows
            .iter()
            .flatten()
            .map(|(text, target)| (text.as_str(), target.as_str()))
            .collect()
    }

    fn target(&self, text: &str) -> Option<&str> {
        self.flat()
            .into_iter()
            .find(|(label, _)| *label == text)
            .map(|(_, target)| target)
    }

    fn texts(&self) -> Vec<&str> {
        self.flat().into_iter().map(|(text, _)| text).collect()
    }
}

#[tokio::test]
async fn выключено_кнопка_ведёт_на_страницу_а_старая_показывает_подписку() {
    let Some(bench) = bench().await else { return };
    public_site(&bench.services).await;
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4101, "ru", 1).await;
    let id = person.ids[0];
    let page = "https://sub.example.com/short41010";

    let usual = tap(&bench, &person, &format!("sub:{id}")).await;
    assert_eq!(usual.target("Открыть страницу подключения"), Some(page));
    assert_eq!(usual.target("Подключиться"), None);
    for old in ["con", "cono"] {
        let shown = tap(&bench, &person, &format!("{old}:{id}")).await;
        assert_eq!(shown.flat(), usual.flat(), "{old}");
        assert_eq!(shown.text, usual.text, "{old}");
    }

    switch(&bench, true, None).await;
    let on = tap(&bench, &person, &format!("sub:{id}")).await;
    let wanted = format!("con:{id}");
    assert_eq!(on.target("Подключиться"), Some(wanted.as_str()));
    assert_eq!(on.target("Открыть страницу подключения"), None);
    assert_eq!(on.rows.len(), usual.rows.len());

    switch(&bench, false, None).await;
    let off = tap(&bench, &person, &format!("con:{id}")).await;
    assert_eq!(off.flat(), usual.flat());
    bench.db.cleanup().await;
}

async fn ready(bench: &Bench, person: &Person, order: &str) -> Shown {
    ready_with(
        bench,
        person,
        serde_json::json!({
            "order_kind": order,
            "subscription_id": person.ids[0],
            "expire_at": "2027-01-20T10:00:00Z",
        }),
    )
    .await
}

async fn ready_with(bench: &Bench, person: &Person, params: serde_json::Value) -> Shown {
    bench.services.set_remna(Some(person.remna.clone()));
    let chat = person.from["id"].as_i64().unwrap();
    let client = client_of(&bench.services, chat).await.unwrap();
    let config = BotConfig {
        api_base: bench.server.uri(),
        ..BotConfig::default()
    };
    let sent = NotifyHandler::new(&config)
        .handle(
            &bench.services,
            &JobPayload::Notify {
                client_id: client.id,
                template: "order.fulfilled".into(),
                params,
            },
            1,
        )
        .await;
    assert!(matches!(sent, JobResult::Done), "{sent:?}");
    last_shown(bench, 0).await
}

async fn ready_button(bench: &Bench, hidden: bool) {
    bench
        .services
        .bot_content_ops()
        .update_content(
            &ContentUpdate {
                buttons: BTreeMap::from([(
                    "notify.btn.connect".to_string(),
                    Some(ButtonOverride {
                        hidden,
                        ..ButtonOverride::default()
                    }),
                )]),
                ..ContentUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
}

async fn ready_templates(bench: &Bench) {
    let dated = "✅ <b>Подписка активирована</b> и действует до {date}.\n\n🔗 Ваша ссылка подписки:\n<code>{url}</code>";
    bench
        .services
        .bot_content_ops()
        .update_content(
            &ContentUpdate {
                texts: BTreeMap::from([
                    ("notify.subscription_ready".into(), Some(dated.into())),
                    (
                        "notify.subscription_ready_plain".into(),
                        Some("<code>{url}</code>".into()),
                    ),
                ]),
                ..ContentUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn ссылка_активированной_подписки_в_тексте_для_покупки_и_пробы() {
    let Some(bench) = bench().await else { return };
    public_site(&bench.services).await;
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4112, "ru", 2).await;
    ready_templates(&bench).await;

    let paid = ready(&bench, &person, "new").await;
    assert_eq!(
        paid.text.replace(crate::text::NB, " "),
        "✅ <b>Подписка активирована</b> и действует до 20 января 2027.\n\n🔗 Ваша ссылка подписки:\n<code>https://sub.example.com/short41120</code>"
    );
    assert_eq!(paid.flat(), [("Подписка", "subs")]);

    let trial = serde_json::json!({
        "order_kind": "trial",
        "subscription_id": person.ids[1],
        "expire_at": "2027-01-18T10:00:00Z",
    });
    ready_button(&bench, false).await;
    let shown = ready_with(&bench, &person, trial.clone()).await;
    let url = "https://sub.example.com/short41121";
    assert!(shown.text.ends_with(&format!("<code>{url}</code>")));
    assert_eq!(shown.target("Подключить"), Some(url));

    let (site, _) = crate::notify::site::compose(
        &bench.services.bot_content().content,
        "order.fulfilled",
        &trial,
        bench.services.settings().remna_offset(),
    )
    .unwrap();
    assert!(site.starts_with("Подписка готова"));
    assert!(!site.contains(url));

    switch(&bench, true, None).await;
    let inside = ready_with(
        &bench,
        &person,
        serde_json::json!({
            "order_kind": "trial", "subscription_id": person.ids[1],
        }),
    )
    .await;
    assert_eq!(inside.text, format!("<code>{url}</code>"));
    assert_eq!(
        inside.target("Подключить"),
        Some(format!("con:{}", person.ids[1]).as_str())
    );
    let renewed = ready(&bench, &person, "renewal").await;
    assert!(!renewed.text.contains("https://"));
    bench.db.cleanup().await;
}

#[tokio::test]
async fn недоступная_или_чужая_ссылка_не_попадает_в_уведомление() {
    let Some(bench) = bench().await else { return };
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4113, "ru", 1).await;
    let other = client(&bench, &remna, 4114, "ru", 1).await;
    let usual = ready(&bench, &person, "new").await;
    ready_templates(&bench).await;
    remna.fail_next(Fault::Unavailable);
    assert_eq!(ready(&bench, &person, "new").await.text, usual.text);
    for id in [None, Some(other.ids[0])] {
        let shown = ready_with(
            &bench,
            &person,
            serde_json::json!({
                "order_kind": "trial", "subscription_id": id,
                "url": "https://other.example.com/",
            }),
        )
        .await;
        assert_eq!(
            shown.text,
            "Подписка готова. Ссылка — в разделе «Подписка»."
        );
        assert_eq!(shown.flat(), usual.flat());
    }
    bench.db.cleanup().await;
}

#[tokio::test]
async fn кнопка_подключить_в_сообщении_о_готовой_подписке_только_по_настройке() {
    let Some(bench) = bench().await else { return };
    public_site(&bench.services).await;
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4111, "ru", 1).await;
    let id = person.ids[0];
    let page = "https://sub.example.com/short41110";

    let usual = ready(&bench, &person, "new").await;
    assert_eq!(usual.flat(), [("Подписка", "subs")]);

    ready_button(&bench, false).await;
    let on = ready(&bench, &person, "new").await;
    assert_eq!(on.text, usual.text);
    assert_eq!(on.flat(), [("Подключить", page), ("Подписка", "subs")]);
    assert_eq!(on.rows.len(), 2);
    let renewed = ready(&bench, &person, "renewal").await;
    assert_eq!(renewed.flat(), [("Подписка", "subs")]);

    remna.fail_next(Fault::Unavailable);
    let without = ready(&bench, &person, "new").await;
    assert_eq!(without.flat(), [("Подписка", "subs")]);

    switch(&bench, true, None).await;
    let inside = ready(&bench, &person, "new").await;
    let open = format!("con:{id}");
    assert_eq!(
        inside.flat(),
        [("Подключить", open.as_str()), ("Подписка", "subs")]
    );
    let card = tap(&bench, &person, &format!("sub:{id}")).await;
    assert_eq!(card.target("Подключиться"), Some(open.as_str()));

    ready_button(&bench, true).await;
    let off = ready(&bench, &person, "new").await;
    assert_eq!(off.flat(), usual.flat());
    bench.db.cleanup().await;
}

#[tokio::test]
async fn главное_меню_после_активации_покупки_и_пробы_включается_отдельно() {
    let Some(bench) = bench().await else { return };
    public_site(&bench.services).await;
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4113, "ru", 1).await;
    let default = ready(&bench, &person, "trial").await;
    assert_eq!(default.flat(), [("Подписка", "subs")]);
    let save = |button| ContentUpdate {
        buttons: BTreeMap::from([("notify.btn.ready_menu".to_string(), button)]),
        ..ContentUpdate::default()
    };
    let custom = Some(ButtonOverride {
        text: Some("🏡 На главную".into()),
        ..ButtonOverride::default()
    });
    bench
        .services
        .bot_content_ops()
        .update_content(&save(custom), bench.admin)
        .await
        .unwrap();
    let trial = ready_with(
        &bench,
        &person,
        serde_json::json!({
            "order_kind": "trial", "subscription_id": person.ids[0],
        }),
    )
    .await;
    assert_eq!(trial.flat(), [("Подписка", "subs"), ("🏡 На главную", "m")]);
    ready_button(&bench, false).await;
    let paid = ready(&bench, &person, "new").await;
    assert_eq!(paid.rows.len(), 3);
    assert_eq!(
        paid.flat(),
        [
            ("Подключить", "https://sub.example.com/short41130"),
            ("Подписка", "subs"),
            ("🏡 На главную", "m"),
        ]
    );
    let renewed = ready(&bench, &person, "renewal").await;
    assert_eq!(renewed.flat(), [("Подписка", "subs")]);
    let menu = tap(&bench, &person, "m").await;
    let seen = bench.server.received_requests().await.unwrap().len();
    handle_update(&bench.ctx, say(9_000 + seen as i64, &person.from, "/start")).await;
    let start = last_shown(&bench, seen).await;
    assert_eq!(menu.text, start.text);
    assert_eq!(menu.flat(), start.flat());
    let chat = person.from["id"].as_i64().unwrap();
    let blocked = client_of(&bench.services, chat).await.unwrap();
    let status = async |status: ClientStatus| {
        let mut conn = bench.db.store.conn().await.unwrap();
        conn.clients()
            .set_status(blocked.id, status, None)
            .await
            .unwrap();
    };
    status(ClientStatus::Blocked).await;
    let shown = ready(&bench, &person, "new").await;
    assert_eq!(shown.target("🏡 На главную"), None, "{shown:?}");
    status(ClientStatus::Active).await;
    bench
        .services
        .bot_content_ops()
        .update_content(&save(None), bench.admin)
        .await
        .unwrap();
    let reset = ready(&bench, &person, "new").await;
    assert_eq!(reset.rows.len(), 2);
    assert_eq!(reset.target("🏡 На главную"), None);
    bench.db.cleanup().await;
}

#[tokio::test]
async fn экран_подключения_собирается_из_приложений() {
    let Some(bench) = bench().await else { return };
    public_site(&bench.services).await;
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4102, "ru", 1).await;
    let id = person.ids[0];
    switch(&bench, true, None).await;

    let shown = tap(&bench, &person, &format!("con:{id}")).await;
    assert!(shown.text.contains("Если приложение уже установлено"));
    assert!(!shown.text.contains("Подписка:"), "{}", shown.text);
    assert!(shown.rows.iter().all(|row| row.len() == 1), "{shown:?}");
    let others = format!("cono:{id}");
    assert_eq!(
        shown.flat()[..6],
        [
            (
                "Автоподключение Happ",
                "https://vpn.example.com/open-app#k=short41020&a=happ&p=ios"
            ),
            ("Скопировать ключ", "https://sub.example.com/short41020"),
            (
                "Скачать на iPhone (Happ)",
                "https://apps.apple.com/app/happ-proxy-utility/id6504287215"
            ),
            (
                "Скачать на Android (Happ)",
                "https://play.google.com/store/apps/details?id=com.happproxy"
            ),
            ("Другие устройства", others.as_str()),
            ("Страница подключения", "https://sub.example.com/short41020"),
        ]
    );
    assert_eq!(shown.flat()[6..].len(), 1);
    assert_eq!(shown.flat()[6].1, "m");

    let others = tap(&bench, &person, &others).await;
    assert_eq!(
        others.texts()[..4],
        [
            "Автоподключение Hiddify",
            "Скачать на Windows (Hiddify)",
            "Скачать на macOS (Hiddify)",
            "Скачать на Linux (Hiddify)",
        ]
    );
    assert_eq!(
        others.target("Автоподключение Hiddify"),
        Some("https://vpn.example.com/open-app#k=short41020&a=hiddify&p=windows")
    );
    let back = format!("con:{id}");
    assert!(others.flat().iter().any(|(_, target)| *target == back));
    assert!(others.flat().iter().any(|(_, target)| *target == "m"));
    bench.db.cleanup().await;
}

#[tokio::test]
async fn разные_приложения_магазины_и_отметки_оператора() {
    let Some(bench) = bench().await else { return };
    public_site(&bench.services).await;
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4103, "ru", 1).await;
    let open = format!("con:{}", person.ids[0]);
    let mut off = app("off", "Off", Some("off://{url}"), &["Store"]);
    off.enabled = false;
    apps(
        &bench,
        vec![
            (
                Platform::Ios,
                vec![
                    off,
                    app(
                        "alpha",
                        "Alpha",
                        Some("alpha://add/{url}"),
                        &["App Store", "App Store (RU)"],
                    ),
                    app("beta", "Beta", None, &["App Store"]),
                ],
            ),
            (
                Platform::Android,
                vec![app(
                    "gamma",
                    "Gamma",
                    Some("https://gamma.example.com/add?url={url}"),
                    &["Google Play"],
                )],
            ),
        ],
    )
    .await;
    switch(&bench, true, None).await;
    let shown = tap(&bench, &person, &open).await;
    assert_eq!(
        shown.texts()[..7],
        [
            "Автоподключение Alpha",
            "Автоподключение Gamma",
            "Скопировать ключ",
            "Скачать на iPhone (Alpha, App Store)",
            "Скачать на iPhone (Alpha, App Store (RU))",
            "Скачать на Android (Gamma)",
            "Страница подключения",
        ]
    );
    assert_eq!(
        shown.target("Автоподключение Gamma"),
        Some("https://gamma.example.com/add?url=https://sub.example.com/short41030")
    );
    assert_eq!(shown.target("Другие устройства"), None);

    switch(
        &bench,
        true,
        Some(Picks::from([(Platform::Ios, vec!["beta".into()])])),
    )
    .await;
    let shown = tap(&bench, &person, &open).await;
    assert_eq!(
        shown.texts()[..3],
        [
            "Скопировать ключ",
            "Скачать на iPhone (Beta)",
            "Страница подключения"
        ]
    );
    assert!(shown.text.contains("скопируйте ключ"), "{}", shown.text);

    apps(&bench, Vec::new()).await;
    let shown = tap(&bench, &person, &open).await;
    assert_eq!(
        shown.texts()[..2],
        ["Скопировать ключ", "Страница подключения"]
    );
    let shown = tap(&bench, &person, &format!("cono:{}", person.ids[0])).await;
    assert_eq!(
        shown.texts()[..2],
        ["Скопировать ключ", "Страница подключения"]
    );
    bench.db.cleanup().await;
}

#[tokio::test]
async fn кнопки_подключения_правятся_в_раскладке() {
    let Some(bench) = bench().await else { return };
    public_site(&bench.services).await;
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4104, "ru", 1).await;
    let id = person.ids[0];
    switch(&bench, true, None).await;
    let rows = |raw: &[&[&str]]| {
        raw.iter()
            .map(|row| row.iter().map(|key| key.to_string()).collect::<Vec<_>>())
            .collect::<Vec<_>>()
    };
    bench
        .services
        .bot_layout()
        .update(
            &LayoutUpdate {
                layouts: BTreeMap::from([(
                    "connect".to_string(),
                    Some(rows(&[
                        &["connect.btn.ios", "connect.btn.android"],
                        &["connect.btn.auto"],
                        &["connect.btn.copy"],
                        &["connect.btn.other"],
                        &["connect.btn.page"],
                        &["common.btn.menu"],
                    ])),
                )]),
                hidden: BTreeMap::from([("connect.btn.page".to_string(), true)]),
                ..LayoutUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
    bench
        .services
        .bot_content_ops()
        .update_content(
            &ContentUpdate {
                buttons: BTreeMap::from([
                    (
                        "connect.btn.auto".to_string(),
                        Some(ButtonOverride {
                            text: Some("Открыть в {app}".into()),
                            ..ButtonOverride::default()
                        }),
                    ),
                    (
                        "sub.btn.connect".to_string(),
                        Some(ButtonOverride {
                            text: Some("Мой VPN".into()),
                            ..ButtonOverride::default()
                        }),
                    ),
                ]),
                ..ContentUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
    let shown = tap(&bench, &person, &format!("con:{id}")).await;
    assert_eq!(shown.rows[0].len(), 2);
    assert_eq!(shown.rows[1][0].0, "Открыть в Happ");
    assert_eq!(shown.target("Страница подключения"), None);
    let sub = tap(&bench, &person, &format!("sub:{id}")).await;
    let wanted = format!("con:{id}");
    assert_eq!(sub.target("Мой VPN"), Some(wanted.as_str()));
    bench.db.cleanup().await;
}

#[tokio::test]
async fn экран_подключения_по_английски_и_с_именем_подписки() {
    let Some(bench) = bench().await else { return };
    public_site(&bench.services).await;
    english(&bench.services, bench.admin).await;
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4105, "en", 2).await;
    switch(&bench, true, None).await;
    let first = tap(&bench, &person, &format!("con:{}", person.ids[0])).await;
    let second = tap(&bench, &person, &format!("con:{}", person.ids[1])).await;
    assert!(first.text.contains("Auto-connect"), "{}", first.text);
    assert!(first.text.contains("Subscription: "), "{}", first.text);
    assert_ne!(first.text, second.text);
    assert_eq!(
        first.texts()[..6],
        [
            "Auto-connect Happ",
            "Copy key",
            "Download for iPhone (Happ)",
            "Download for Android (Happ)",
            "Other devices",
            "Connection page",
        ]
    );
    assert!(
        first
            .target("Auto-connect Happ")
            .unwrap()
            .contains("k=short41050&")
    );
    assert!(
        second
            .target("Auto-connect Happ")
            .unwrap()
            .contains("k=short41051&")
    );
    let others = tap(&bench, &person, &format!("cono:{}", person.ids[0])).await;
    assert!(others.text.contains("Other devices"), "{}", others.text);
    for shown in [&first, &others] {
        let all = format!("{}{:?}", shown.text.replace("Стандарт", ""), shown.texts());
        assert!(!all.chars().any(|c| ('а'..='я').contains(&c)), "{all}");
    }
    bench.db.cleanup().await;
}

#[tokio::test]
async fn чужая_подписка_и_подписка_без_ссылки_не_показывают_ключ() {
    let Some(bench) = bench().await else { return };
    public_site(&bench.services).await;
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4106, "ru", 1).await;
    let stranger = client(&bench, &remna, 4107, "ru", 1).await;
    switch(&bench, true, None).await;
    for data in ["con", "cono"] {
        let shown = tap(&bench, &stranger, &format!("{data}:{}", person.ids[0])).await;
        let all = format!("{shown:?}");
        assert!(!all.contains("short41060"), "{all}");
        assert_eq!(shown.target("Скопировать ключ"), None);
    }
    for data in ["con:", "con:x", "con:-1", "cono:0"] {
        let shown = tap(&bench, &person, data).await;
        assert!(shown.target("Скопировать ключ").is_none(), "{data}");
    }

    let open = format!("con:{}", person.ids[0]);
    remna.fail_on("get_user", Fault::Unavailable);
    let shown = tap(&bench, &person, &open).await;
    assert_eq!(shown.target("Автоподключение Happ"), None);
    let mut user = remna.user(RemnaUserId(41_060)).unwrap();
    user.subscription_url = String::new();
    remna.insert_user(user);
    let shown = tap(&bench, &person, &open).await;
    assert_eq!(shown.target("Автоподключение Happ"), None);
    assert!(shown.text.contains("Стандарт"), "{}", shown.text);
    bench.db.cleanup().await;
}

#[tokio::test]
async fn новая_ссылка_открывает_экран_подключения() {
    let Some(bench) = bench().await else { return };
    public_site(&bench.services).await;
    bench
        .services
        .settings_ops()
        .update_client_access(
            &ClientAccess {
                self_reissue: true,
                ..ClientAccess::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4108, "ru", 1).await;
    let id = person.ids[0];
    let before = tap(&bench, &person, &format!("reiy:{id}")).await;
    assert!(
        before
            .target("Открыть страницу подключения")
            .unwrap()
            .starts_with("https://")
    );
    switch(&bench, true, None).await;
    let shown = tap(&bench, &person, &format!("reiy:{id}")).await;
    let wanted = format!("con:{id}");
    assert_eq!(shown.target("Подключиться"), Some(wanted.as_str()));
    let key = remna.user(RemnaUserId(41_080)).unwrap().short_uuid;
    assert_ne!(key, "short41080");
    let screen = tap(&bench, &person, &wanted).await;
    let auto = screen.target("Автоподключение Happ").unwrap();
    assert_eq!(auto, format!("{SITE}/open-app#k={key}&a=happ&p=ios"));
    bench.db.cleanup().await;
}

#[tokio::test]
async fn без_https_не_включается_а_веб_режим_не_уводит_кнопку() {
    let Some(bench) = bench().await else { return };
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4109, "ru", 1).await;
    let id = person.ids[0];
    let on = LayoutUpdate {
        connect: Some(BotConnect {
            on: true,
            ..BotConnect::default()
        }),
        ..LayoutUpdate::default()
    };
    for url in ["", "http://vpn.example.com"] {
        put_setting(&bench.services, keys::PUBLIC_URL, serde_json::json!(url)).await;
        let err = bench
            .services
            .bot_layout()
            .update(&on, bench.admin)
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("Подключение в боте не включить"),
            "{err}"
        );
    }
    public_site(&bench.services).await;
    switch(&bench, true, None).await;
    bench
        .services
        .bot_layout()
        .update(
            &LayoutUpdate {
                menu_mode: Some(MenuMode::Web),
                ..LayoutUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
    let wanted = format!("con:{id}");
    let shown = tap(&bench, &person, &format!("sub:{id}")).await;
    assert_eq!(shown.target("Подключиться"), Some(wanted.as_str()));
    let shown = tap(&bench, &person, &wanted).await;
    assert!(shown.target("Автоподключение Happ").is_some());

    put_setting(
        &bench.services,
        keys::PUBLIC_URL,
        serde_json::json!("http://vpn.example.com"),
    )
    .await;
    let shown = tap(&bench, &person, &format!("sub:{id}")).await;
    assert_eq!(
        shown.target("Открыть страницу подключения"),
        Some("https://sub.example.com/short41090")
    );
    bench.db.cleanup().await;
}

#[tokio::test]
async fn кнопка_подключения_в_меню_появляется_только_после_включения() {
    let Some(bench) = bench().await else { return };
    public_site(&bench.services).await;
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4111, "ru", 1).await;
    let id = person.ids[0];
    let usual = tap(&bench, &person, "m").await;
    assert_eq!(usual.target("Подключиться"), None);
    for menu in [false, true, false] {
        in_menu(&bench, menu).await;
        let shown = tap(&bench, &person, "m").await;
        assert_eq!(shown.target("Подключиться"), menu.then_some("conm"));
        assert_eq!(shown.text, usual.text);
        let others: Vec<_> = shown
            .flat()
            .into_iter()
            .filter(|(_, target)| *target != "conm")
            .collect();
        assert_eq!(others, usual.flat());
    }

    in_menu(&bench, true).await;
    let shown = tap(&bench, &person, "conm").await;
    let direct = tap(&bench, &person, &format!("con:{id}")).await;
    assert!(shown.target("Автоподключение Happ").is_some());
    assert_eq!(shown.text, direct.text);
    assert_eq!(shown.flat(), direct.flat());

    bench
        .services
        .bot_layout()
        .update(
            &LayoutUpdate {
                menu_mode: Some(MenuMode::Web),
                ..LayoutUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
    let web = tap(&bench, &person, "m").await;
    assert_eq!(web.target("Подключиться"), Some("conm"));

    switch(&bench, false, None).await;
    let card = tap(&bench, &person, &format!("sub:{id}")).await;
    let old = tap(&bench, &person, "conm").await;
    assert_eq!(old.text, card.text);
    assert_eq!(old.flat(), card.flat());
    bench.db.cleanup().await;
}

#[tokio::test]
async fn кнопка_подключения_без_подписки_ведёт_к_покупке_а_с_несколькими_спрашивает() {
    let Some(bench) = bench().await else { return };
    public_site(&bench.services).await;
    let remna = Arc::new(FakeRemnawave::new());
    in_menu(&bench, true).await;
    let nobody = client(&bench, &remna, 4112, "ru", 0).await;
    let ended = client(&bench, &remna, 4113, "ru", 0).await;
    with_subscriptions(&bench, 4113, &[SubscriptionStatus::Expired]).await;
    for person in [&nobody, &ended] {
        let menu = tap(&bench, person, "m").await;
        assert_eq!(menu.target("Подключиться"), Some("conm"));
        let buy = tap(&bench, person, "buy").await;
        let shown = tap(&bench, person, "conm").await;
        assert_eq!(shown.text, buy.text);
        assert_eq!(shown.flat(), buy.flat());
    }

    let many = client(&bench, &remna, 4114, "ru", 3).await;
    expire(&bench, many.ids[2]).await;
    let shown = tap(&bench, &many, "conm").await;
    let mut targets: Vec<&str> = shown.flat().into_iter().map(|(_, target)| target).collect();
    assert_eq!(targets.pop(), Some("m"));
    targets.sort_unstable();
    let mut wanted: Vec<String> = many.ids[..2].iter().map(|id| format!("con:{id}")).collect();
    wanted.sort_unstable();
    assert_eq!(targets, wanted);
    let shown = tap(&bench, &many, &wanted[0]).await;
    assert!(shown.target("Автоподключение Happ").is_some());

    expire(&bench, many.ids[1]).await;
    let only = tap(&bench, &many, "conm").await;
    let direct = tap(&bench, &many, &format!("con:{}", many.ids[0])).await;
    assert!(only.target("Автоподключение Happ").is_some());
    assert_eq!(only.flat(), direct.flat());
    bench.db.cleanup().await;
}

#[tokio::test]
async fn экран_подключения_влезает_в_пределы_telegram() {
    let Some(bench) = bench().await else { return };
    public_site(&bench.services).await;
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4110, "ru", 1).await;
    let many = |prefix: &str| -> Vec<ConnectApp> {
        (0..3)
            .map(|n| {
                app(
                    &format!("{prefix}{n}"),
                    &format!("{prefix}{n}"),
                    Some("app://{url}"),
                    &["1", "2", "3", "4", "5", "6"],
                )
            })
            .collect()
    };
    let list: Vec<_> = Platform::ALL
        .into_iter()
        .map(|p| (p, many(p.code())))
        .collect();
    let picks = list
        .iter()
        .map(|(p, apps)| (*p, apps.iter().map(|a| a.id.clone()).collect()))
        .collect();
    apps(&bench, list).await;
    switch(&bench, true, Some(picks)).await;
    let mut user = remna.user(RemnaUserId(41_100)).unwrap();
    user.subscription_url = format!("https://sub.example.com/{}/short41100", "a".repeat(300));
    remna.insert_user(user);
    for data in ["con", "cono"] {
        let shown = tap(&bench, &person, &format!("{data}:{}", person.ids[0])).await;
        assert!(shown.flat().len() <= 100, "{data}: {}", shown.flat().len());
        assert_eq!(shown.target("Скопировать ключ"), None);
        assert!(shown.flat().iter().any(|(_, target)| *target == "m"));
    }
    bench.db.cleanup().await;
}

async fn other_device(bench: &Bench, on: bool) {
    bench
        .services
        .bot_layout()
        .update(
            &LayoutUpdate {
                connect: Some(BotConnect {
                    other_device: on,
                    ..BotConnect::default()
                }),
                ..LayoutUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
}

async fn active_links(bench: &Bench) -> i64 {
    let mut conn = bench.services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT count(*) FROM device_links WHERE source = 'bot'")
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn другое_устройство_получает_картинку_с_кодом_и_ссылку() {
    let Some(bench) = bench().await else { return };
    public_site(&bench.services).await;
    let remna = Arc::new(FakeRemnawave::new());
    let person = client(&bench, &remna, 4121, "ru", 1).await;
    let id = person.ids[0];
    let open = format!("cond:{id}");
    let card = tap(&bench, &person, &format!("sub:{id}")).await;
    assert_eq!(card.target("Подключить другое устройство"), None);
    let old = tap(&bench, &person, &open).await;
    assert_eq!(old.flat(), card.flat());
    assert_eq!(active_links(&bench).await, 0);

    other_device(&bench, true).await;
    let shown = tap(&bench, &person, &format!("sub:{id}")).await;
    assert_eq!(
        shown.target("Подключить другое устройство"),
        Some(open.as_str())
    );
    let seen = bench.server.received_requests().await.unwrap().len();
    handle_update(&bench.ctx, press(9_001, &person.from, &open)).await;
    let calls = bench.server.received_requests().await.unwrap();
    let sent = calls
        .iter()
        .skip(seen)
        .find(|r| {
            let path = r.url.path();
            path.ends_with("/sendPhoto") || path.ends_with("/editMessageMedia")
        })
        .expect("картинка с QR-кодом не отправлена");
    let body = String::from_utf8_lossy(&sent.body).into_owned();
    assert!(body.contains("PNG"));
    assert!(body.contains(&format!("{SITE}/open-app#d")), "{body}");
    assert!(body.contains("Скопировать ссылку"));
    assert!(body.contains(&format!("condx:{id}")));
    assert!(!body.contains("sub.example.com"));
    assert_eq!(active_links(&bench).await, 1);

    let off = tap(&bench, &person, &format!("condx:{id}")).await;
    assert!(off.text.contains("Ссылка отключена"));
    assert_eq!(off.target("Получить новую ссылку"), Some(open.as_str()));
    assert_eq!(active_links(&bench).await, 0);

    let stranger = client(&bench, &remna, 4122, "ru", 1).await;
    tap(&bench, &stranger, &open).await;
    assert_eq!(active_links(&bench).await, 0);

    expire(&bench, id).await;
    let mut user = sample_user(41210, "reference_41210");
    user.expire_at = now() - chrono::Duration::days(1);
    user.status = sn_remnawave::UserStatus::Expired;
    remna.insert_user(user);
    let ended = tap(&bench, &person, &format!("sub:{id}")).await;
    assert_eq!(ended.target("Подключить другое устройство"), None);
    tap(&bench, &person, &open).await;
    assert_eq!(active_links(&bench).await, 0);
    bench.db.cleanup().await;
}
