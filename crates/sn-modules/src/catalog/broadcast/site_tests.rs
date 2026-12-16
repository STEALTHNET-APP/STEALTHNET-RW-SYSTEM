use super::auto::{self, Trigger};
use super::auto_promo_tests::{code_of, exec, exec_at, lapse, module, now_of, rule_draft, send};
use super::site::{self, Change, Feed, Item, Mark, News, Show};
use super::tests::{
    FakeMail, FakeSender, admin, code, context_with, draft, fast, json_of, mail_client, owner, png,
    spawn_engine, tg_client, wait_status,
};
use super::*;
use crate::catalog::testing;
use crate::registry::ModuleRegistry;
use crate::sender::Delivery;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_domain::access::{AdminRole, ClientChannel, ClientPrincipal};
use sn_domain::settings::keys;
use sn_store::Store;
use sn_store::testing::test_store;
use tower::ServiceExt;

const SHOWN: Show = Show {
    shown: true,
    card: false,
    until: None,
};

const CARD: Show = Show {
    shown: true,
    card: true,
    until: None,
};

fn site_draft(text: &str, audience: Audience, show: Show) -> Draft {
    Draft {
        channel: Channel::Site,
        site: Some(show),
        ..draft(text, audience)
    }
}

async fn publish(ctx: &ModuleContext, body: &Draft) -> Broadcast {
    let made = create(ctx, body, None).await.unwrap();
    start(ctx, made.id, None, None).await.unwrap()
}

pub(super) async fn news(ctx: &ModuleContext, client: ClientId) -> News {
    site::news(ctx, client).await.unwrap().unwrap()
}

pub(super) async fn feed(ctx: &ModuleContext, client: ClientId) -> Feed {
    site::feed(ctx, client, None).await.unwrap().unwrap()
}

fn texts(items: &[Item]) -> Vec<&str> {
    items.iter().map(|item| item.text.as_str()).collect()
}

pub(super) async fn texts_for(ctx: &ModuleContext, client: ClientId) -> Vec<String> {
    feed(ctx, client)
        .await
        .items
        .into_iter()
        .map(|item| item.text)
        .collect()
}

pub(super) async fn rows(store: &Store, table: &str) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn пока_показ_выключен_на_сайте_ничего_нет() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let client = tg_client(store, 4101).await;

    assert!(!options(&ctx).await.unwrap().site.enabled);
    assert_eq!(reach(&ctx, Audience::All).await.unwrap().site, None);

    let sent = publish(
        &ctx,
        &Draft {
            site: Some(CARD),
            ..draft("Новые серверы", Audience::All)
        },
    )
    .await;
    assert_eq!(sent.site, None);
    assert_eq!(sent.progress.total, 1);
    send(&ctx, store, &sender).await;
    assert_eq!(sender.chats(), vec![4101]);

    assert_eq!(site::news(&ctx, client).await.unwrap(), None);
    assert_eq!(site::feed(&ctx, client, None).await.unwrap(), None);
    assert_eq!(site::read(&ctx, client, None).await.unwrap(), None);
    assert_eq!(
        site::mark(&ctx, client, sent.id, Mark::Closed)
            .await
            .unwrap(),
        None
    );
    assert_eq!(rows(store, "broadcast_site_clients").await, 0);
    assert_eq!(rows(store, "broadcast_site_marks").await, 0);

    let only = create(&ctx, &site_draft("Только сайт", Audience::All, CARD), None)
        .await
        .unwrap();
    assert_eq!(
        code(start(&ctx, only.id, None, None).await.unwrap_err()),
        "broadcast.site_off"
    );
    let later = now_of(store).await + Span::hours(2);
    assert_eq!(
        code(start(&ctx, only.id, Some(later), None).await.unwrap_err()),
        "broadcast.site_off"
    );
    assert_eq!(view(&ctx, only.id).await.unwrap().status, Status::Draft);
}

#[tokio::test]
async fn лента_повторяет_полученное_в_боте_а_прошлое_уже_прочитано() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let client = tg_client(store, 4201).await;
    let other = tg_client(store, 4202).await;

    let ancient = publish(&ctx, &draft("Давно", Audience::All)).await;
    let recent = publish(&ctx, &draft("На прошлой неделе", Audience::All)).await;
    send(&ctx, store, &sender).await;
    for (id, days) in [(ancient.id, 40), (recent.id, 7)] {
        exec_at(
            store,
            "UPDATE broadcast_recipients SET done_at = $2 WHERE broadcast_id = $1",
            id,
            now_of(store).await - Span::days(days),
        )
        .await;
    }

    site::switch(&ctx, true, None).await.unwrap();
    assert!(options(&ctx).await.unwrap().site.enabled);
    let found = feed(&ctx, client).await;
    assert_eq!(texts(&found.items), vec!["На прошлой неделе"]);
    assert!(!found.items[0].unread);
    assert_eq!(news(&ctx, client).await, News::default());

    sender.answer(
        4201,
        vec![Delivery::Failed {
            error: "Telegram не принял".into(),
            retry: false,
        }],
    );
    let fresh = publish(&ctx, &draft("Сегодня", Audience::All)).await;
    assert_eq!(fresh.site, None);
    send(&ctx, store, &sender).await;
    let found = feed(&ctx, client).await;
    assert_eq!(texts(&found.items), vec!["Сегодня", "На прошлой неделе"]);
    assert_eq!(
        found.items.iter().map(|i| i.unread).collect::<Vec<_>>(),
        vec![true, false]
    );
    let state = news(&ctx, client).await;
    assert_eq!((state.unread, state.card), (1, None));

    assert_eq!(
        site::read(&ctx, client, Some(found.now)).await.unwrap(),
        Some(0)
    );
    assert!(!feed(&ctx, client).await.items[0].unread);
    assert_eq!(news(&ctx, other).await.unread, 1);

    exec(
        store,
        "INSERT INTO leaving_batches (broadcast_id, day, locale, stamp, since, answers) \
         VALUES ($1, current_date, 'ru', 'тест', now(), '[]')",
        fresh.id,
    )
    .await;
    assert_eq!(texts_for(&ctx, client).await, vec!["На прошлой неделе"]);
    exec(
        store,
        "UPDATE broadcasts SET status = 'canceled' WHERE id = $1",
        recent.id,
    )
    .await;
    assert!(texts_for(&ctx, client).await.is_empty());
}

#[tokio::test]
async fn только_на_сайте_видят_все_и_без_telegram_и_почты() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    site::switch(&ctx, true, None).await.unwrap();
    let plain = testing::client(store).await;
    let chat = tg_client(store, 4301).await;
    let banned = testing::client(store).await;
    exec(
        store,
        "UPDATE clients SET status = 'blocked' WHERE id = $1",
        banned.0,
    )
    .await;

    for (audience, text) in [
        (Audience::All, "Обновили серверы"),
        (
            Audience::Filter(ClientConditions::default()),
            "Скидка неделю",
        ),
    ] {
        let reached = reach(&ctx, audience.clone()).await.unwrap();
        assert_eq!((reached.recipients, reached.site), (1, Some(2)), "{text}");
        let sent = publish(&ctx, &site_draft(text, audience, CARD)).await;
        assert_eq!(sent.status, Status::Done, "{text}");
        assert_eq!(sent.progress.total, 0, "{text}");
        let shown = sent.site.unwrap();
        assert_eq!((shown.shown, shown.card, shown.total), (true, true, 2));
    }
    assert_eq!(rows(store, "broadcast_site_clients").await, 0);
    assert_eq!(rows(store, "broadcast_recipients").await, 0);
    let listed = list(&ctx, PageRequest::default()).await.unwrap().items;
    assert_eq!(
        (listed[0].channel, listed[0].site),
        (Channel::Site, Some(2))
    );

    for client in [plain, chat] {
        let state = news(&ctx, client).await;
        assert_eq!(state.unread, 2);
        assert_eq!(state.card.unwrap().text, "Скидка неделю");
    }
    let newcomer = testing::client(store).await;
    assert_eq!(news(&ctx, newcomer).await, News::default());
    assert!(sender.chats().is_empty());
}

#[tokio::test]
async fn по_условиям_видят_только_те_кто_подошёл() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    site::switch(&ctx, true, None).await.unwrap();
    let now = now_of(store).await;
    let lapsed = testing::client(store).await;
    lapse(store, lapsed, 5, now).await;
    let empty = testing::client(store).await;

    let filter = Audience::Filter(ClientConditions {
        status: Some(ClientSegment::NoSubscription),
        ..ClientConditions::default()
    });
    for (audience, text) in [
        (Audience::NoSubscription, "Старое условие"),
        (filter, "Новое условие"),
    ] {
        assert_eq!(
            reach(&ctx, audience.clone()).await.unwrap().site,
            Some(1),
            "{text}"
        );
        let sent = publish(&ctx, &site_draft(text, audience, SHOWN)).await;
        assert_eq!(sent.site.unwrap().total, 1, "{text}");
    }
    assert_eq!(
        texts_for(&ctx, empty).await,
        vec!["Новое условие", "Старое условие"]
    );
    assert!(texts_for(&ctx, lapsed).await.is_empty());
    assert_eq!(rows(store, "broadcast_site_clients").await, 2);

    let nobody = create(&ctx, &site_draft("Никому", Audience::Trial, SHOWN), None)
        .await
        .unwrap();
    assert_eq!(
        code(start(&ctx, nobody.id, None, None).await.unwrap_err()),
        "broadcast.empty"
    );
}

#[tokio::test]
async fn в_бот_с_показом_на_сайте_видят_и_те_до_кого_бот_не_дотянулся() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    site::switch(&ctx, true, None).await.unwrap();
    let plain = testing::client(store).await;

    let alone = publish(
        &ctx,
        &Draft {
            site: Some(SHOWN),
            ..draft("Пока без Telegram", Audience::All)
        },
    )
    .await;
    assert_eq!(alone.status, Status::Done);
    assert_eq!(alone.site.unwrap().total, 1);

    let chat = tg_client(store, 4401).await;
    let both = publish(
        &ctx,
        &Draft {
            site: Some(SHOWN),
            ..draft("Всем", Audience::All)
        },
    )
    .await;
    assert_eq!((both.progress.total, both.site.unwrap().total), (1, 2));
    assert_eq!(both.status, Status::Sending);
    assert_eq!(
        texts_for(&ctx, plain).await,
        vec!["Всем", "Пока без Telegram"]
    );
    send(&ctx, store, &sender).await;
    assert_eq!(texts_for(&ctx, chat).await, vec!["Всем"]);

    let quiet = publish(
        &ctx,
        &Draft {
            site: Some(Show::default()),
            ..draft("Только в бот", Audience::All)
        },
    )
    .await;
    send(&ctx, store, &sender).await;
    assert!(!quiet.site.unwrap().shown);
    assert_eq!(sender.chats(), vec![4401, 4401]);
    assert_eq!(texts_for(&ctx, chat).await, vec!["Всем"]);
}

#[tokio::test]
async fn всплывает_одна_самая_новая_карточка_а_закрытая_не_возвращается() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    site::switch(&ctx, true, None).await.unwrap();
    let client = testing::client(store).await;
    let other = testing::client(store).await;

    let first = publish(&ctx, &site_draft("Первая", Audience::All, CARD)).await;
    let second = publish(&ctx, &site_draft("Вторая", Audience::All, CARD)).await;
    publish(&ctx, &site_draft("Без карточки", Audience::All, SHOWN)).await;
    let state = news(&ctx, client).await;
    assert_eq!(state.unread, 3);
    assert_eq!(state.card.unwrap().id, second.id);

    site::mark(&ctx, client, second.id, Mark::Seen)
        .await
        .unwrap();
    assert_eq!(news(&ctx, client).await.card.unwrap().id, second.id);
    assert_eq!(
        site::mark(&ctx, client, second.id, Mark::Closed)
            .await
            .unwrap(),
        Some(2)
    );
    assert_eq!(news(&ctx, client).await.card.unwrap().id, first.id);
    assert_eq!(
        site::mark(&ctx, client, first.id, Mark::Clicked)
            .await
            .unwrap(),
        Some(1)
    );
    assert_eq!(news(&ctx, client).await.card, None);
    assert_eq!(news(&ctx, other).await.card.unwrap().id, second.id);

    let opened = feed(&ctx, other).await;
    site::read(&ctx, other, Some(opened.now)).await.unwrap();
    assert_eq!(news(&ctx, other).await, News::default());

    let report = view(&ctx, second.id).await.unwrap().site.unwrap();
    assert_eq!(
        (report.total, report.seen, report.closed, report.clicked),
        (2, 2, 1, 0)
    );
    let report = view(&ctx, first.id).await.unwrap().site.unwrap();
    assert_eq!((report.seen, report.closed, report.clicked), (2, 0, 1));
}

#[tokio::test]
async fn показывать_до_убирает_вовремя_а_после_отправки_срок_меняется() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    site::switch(&ctx, true, None).await.unwrap();
    let client = testing::client(store).await;
    let now = now_of(store).await;

    let late = create(
        &ctx,
        &site_draft(
            "Опоздало",
            Audience::All,
            Show {
                until: Some(now - Span::minutes(1)),
                ..CARD
            },
        ),
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        code(start(&ctx, late.id, None, None).await.unwrap_err()),
        "broadcast.invalid"
    );

    let sent = publish(
        &ctx,
        &site_draft(
            "До вечера",
            Audience::All,
            Show {
                until: Some(now + Span::hours(3)),
                ..CARD
            },
        ),
    )
    .await;
    assert!(news(&ctx, client).await.card.is_some());
    exec_at(
        store,
        "UPDATE broadcasts SET site_until = $2 WHERE id = $1",
        sent.id,
        now - Span::seconds(5),
    )
    .await;
    assert_eq!(news(&ctx, client).await, News::default());
    assert!(texts_for(&ctx, client).await.is_empty());

    let copied = copy(&ctx, sent.id, None).await.unwrap().site.unwrap();
    assert_eq!(
        (copied.shown, copied.card, copied.until),
        (true, true, None)
    );

    let back = Change {
        card: false,
        until: None,
    };
    let changed = site::change(&ctx, sent.id, back, None).await.unwrap();
    assert!(!changed.site.unwrap().card);
    let state = news(&ctx, client).await;
    assert_eq!((state.unread, state.card), (1, None));

    site::hide(&ctx, sent.id, None).await.unwrap();
    assert!(texts_for(&ctx, client).await.is_empty());
    assert_eq!(
        code(
            site::change(
                &ctx,
                sent.id,
                Change {
                    card: true,
                    until: Some(now - Span::hours(1)),
                },
                None,
            )
            .await
            .unwrap_err()
        ),
        "broadcast.invalid"
    );
    exec_at(
        store,
        "UPDATE broadcasts SET started_at = $2 WHERE id = $1",
        sent.id,
        now - Span::days(site::FEED_DAYS + 1),
    )
    .await;
    assert_eq!(
        code(site::change(&ctx, sent.id, back, None).await.unwrap_err()),
        "broadcast.state"
    );
    assert_eq!(
        code(site::hide(&ctx, late.id, None).await.unwrap_err()),
        "broadcast.state"
    );
}

#[tokio::test]
async fn запланированная_только_на_сайте_выходит_в_срок() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    site::switch(&ctx, true, None).await.unwrap();
    let client = testing::client(store).await;
    let later = now_of(store).await + Span::hours(1);
    let mut planned = Vec::new();
    for text in ["По расписанию", "Когда показ уже выключен"] {
        let made = create(&ctx, &site_draft(text, Audience::All, CARD), None)
            .await
            .unwrap();
        start(&ctx, made.id, Some(later), None).await.unwrap();
        planned.push(made.id);
    }
    assert_eq!(news(&ctx, client).await, News::default());

    let due = "UPDATE broadcasts SET send_at = now() - interval '1 second' WHERE id = $1";
    let engine = spawn_engine(&ctx, &sender, fast());
    exec(store, due, planned[0]).await;
    let sent = wait_status(store, planned[0], Status::Done).await;
    assert_eq!((sent.notice, sent.site.unwrap().total), (None, 1));
    assert_eq!(news(&ctx, client).await.card.unwrap().text, "По расписанию");

    site::switch(&ctx, false, None).await.unwrap();
    exec(store, due, planned[1]).await;
    let missed = wait_status(store, planned[1], Status::Done).await;
    engine.stop().await;
    assert_eq!(missed.site.unwrap().total, 0);
    assert!(missed.notice.unwrap().contains("выключен"));
    site::switch(&ctx, true, None).await.unwrap();
    assert_eq!(texts_for(&ctx, client).await, vec!["По расписанию"]);
}

#[tokio::test]
async fn вместо_промокода_в_ленте_код_этого_клиента() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    site::switch(&ctx, true, None).await.unwrap();
    let now = now_of(store).await;
    let first = tg_client(store, 4501).await;
    lapse(store, first, 30, now).await;
    let second = tg_client(store, 4502).await;
    lapse(store, second, 30, now).await;
    module(store, "promo", true).await;
    create_rule(&ctx, &rule_draft(Trigger::Lapsed, 30, Channel::Bot), None)
        .await
        .unwrap();
    auto::check(&ctx, now).await.unwrap();
    assert!(texts_for(&ctx, first).await.is_empty());
    send(&ctx, store, &sender).await;

    for client in [first, second] {
        let code = code_of(store, client).await;
        let text = texts_for(&ctx, client).await.remove(0);
        assert!(text.contains(&code.code), "{text}");
        assert!(!text.contains('{'), "{text}");
    }
    let dropped = code_of(store, second).await;
    exec(
        store,
        "UPDATE auto_broadcast_codes SET promo_id = NULL WHERE promo_id = $1",
        dropped.id,
    )
    .await;
    assert!(texts_for(&ctx, second).await.is_empty());
    assert_eq!(news(&ctx, second).await.unread, 0);
}

#[tokio::test]
async fn в_ленте_картинка_но_не_видео_и_кнопки_ведут_в_кабинет() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    site::switch(&ctx, true, None).await.unwrap();
    let client = testing::client(store).await;
    module(store, "referral", true).await;
    let mut conn = store.conn().await.unwrap();
    conn.settings()
        .set(keys::BOT_USERNAME, &serde_json::json!("shop_bot"), None)
        .await
        .unwrap();
    drop(conn);
    let picture = upload_image(&ctx, &png(1200, 600), None).await.unwrap();
    let button = |text: &str, section: Option<BotSection>| ButtonSpec {
        text: text.into(),
        url: section.is_none().then(|| "t.me/shop_news".to_string()),
        section,
        style: None,
        emoji_id: None,
    };
    let long = "Текст ".repeat(300);
    let sent = publish(
        &ctx,
        &Draft {
            image_id: Some(picture.id),
            buttons: vec![
                button("Канал", None),
                button("Купить", Some(BotSection::Buy)),
                button("Друзья", Some(BotSection::Referral)),
                button("Опции", Some(BotSection::Options)),
                button("Конкурсы", Some(BotSection::Contests)),
            ],
            ..site_draft(&long, Audience::All, SHOWN)
        },
    )
    .await;
    let item = feed(&ctx, client).await.items.remove(0);
    let shown = item.image.unwrap();
    assert!(shown.url.starts_with("/api/public/m/broadcast/images/"));
    assert_eq!((shown.width, shown.height), (1200, 600));
    let places: Vec<(Option<&str>, Option<&str>)> = item
        .buttons
        .iter()
        .map(|b| (b.url.as_deref(), b.path))
        .collect();
    assert_eq!(
        places,
        vec![
            (Some("https://t.me/shop_news"), None),
            (None, Some("/cabinet/pay")),
            (None, Some("/cabinet/friends")),
            (None, Some("/cabinet")),
            (None, Some("/cabinet")),
        ]
    );
    module(store, "contests", true).await;
    let contests = feed(&ctx, client).await.items.remove(0).buttons.remove(4);
    assert_eq!(
        (contests.url.as_deref(), contests.path),
        (Some("https://t.me/shop_bot"), None)
    );

    exec(
        store,
        "UPDATE broadcast_images SET kind = 'video', content_type = 'video/mp4', duration = 5 WHERE id = $1",
        picture.id,
    )
    .await;
    let item = feed(&ctx, client).await.items.remove(0);
    assert_eq!((item.id, item.image), (sent.id, None));
    assert_eq!(
        code(
            create(
                &ctx,
                &Draft {
                    image_id: Some(picture.id),
                    ..site_draft("Видео", Audience::All, SHOWN)
                },
                None,
            )
            .await
            .unwrap_err()
        ),
        "broadcast.invalid"
    );
}

#[tokio::test]
async fn лента_листается_без_повторов_и_уборка_не_трогает_видимое() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    site::switch(&ctx, true, None).await.unwrap();
    let client = testing::client(store).await;
    for n in 0..25 {
        publish(
            &ctx,
            &site_draft(&format!("Новость {n}"), Audience::NoSubscription, SHOWN),
        )
        .await;
    }
    let first = feed(&ctx, client).await;
    assert_eq!(first.items.len(), 20);
    let second = site::feed(&ctx, client, first.next.as_deref())
        .await
        .unwrap()
        .unwrap();
    assert_eq!((second.items.len(), second.next), (5, None));
    let mut ids: Vec<i64> = first
        .items
        .iter()
        .chain(second.items.iter())
        .map(|item| item.id)
        .collect();
    assert!(ids.windows(2).all(|pair| pair[0] > pair[1]));
    ids.dedup();
    assert_eq!(ids.len(), 25);

    let now = now_of(store).await;
    let old = now - Span::days(site::FEED_DAYS + 1);
    for (id, until) in [(ids[0], None), (ids[1], Some(now + Span::days(1)))] {
        exec_at(
            store,
            "UPDATE broadcasts SET started_at = $2 WHERE id = $1",
            id,
            old,
        )
        .await;
        exec_at(
            store,
            "UPDATE broadcast_site_clients SET added_at = $2 WHERE broadcast_id = $1",
            id,
            old,
        )
        .await;
        if let Some(until) = until {
            exec_at(
                store,
                "UPDATE broadcasts SET site_until = $2 WHERE id = $1",
                id,
                until,
            )
            .await;
        }
    }
    cleanup(&ctx).await.unwrap();
    assert_eq!(rows(store, "broadcast_site_clients").await, 24);
    let mut all = Vec::new();
    let mut after = None;
    loop {
        let page = site::feed(&ctx, client, after.as_deref())
            .await
            .unwrap()
            .unwrap();
        all.extend(page.items.into_iter().map(|item| item.id));
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(all.len(), 24);
    assert!(all.contains(&ids[1]) && !all.contains(&ids[0]));
}

#[tokio::test]
async fn письмо_и_бот_дают_в_ленте_одну_запись() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(sender.clone()), Some(mail));
    site::switch(&ctx, true, None).await.unwrap();
    let client = mail_client(store, Some(4601), Some("client@example.com")).await;
    let sent = publish(
        &ctx,
        &Draft {
            channel: Channel::Both,
            subject: Some("Новости".into()),
            ..draft("Обоими путями", Audience::All)
        },
    )
    .await;
    assert_eq!(sent.progress.total, 2);
    exec(
        store,
        "UPDATE broadcast_recipients SET state = 'sent', done_at = now() WHERE broadcast_id = $1",
        sent.id,
    )
    .await;
    assert_eq!(texts_for(&ctx, client).await, vec!["Обоими путями"]);
    assert_eq!(news(&ctx, client).await.unread, 1);
}

#[tokio::test]
async fn маршруты_ленты_и_настройки_проверяют_права() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    owner(&db).await;
    module(store, "broadcast", true).await;
    let ctx = context_with(store, None, None);
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    let panel = registry.admin_router(ctx.clone());
    let cabinet = registry.client_router(ctx.clone());
    let person = testing::client(store).await;
    let ask = |method: &str, uri: &str, full: bool, body: Option<serde_json::Value>| {
        Request::builder()
            .method(method)
            .uri(format!("/broadcast{uri}"))
            .header("content-type", "application/json")
            .extension(ClientPrincipal {
                client_id: person,
                channel: ClientChannel::Cabinet,
                full_access: full,
                session_id: Some(1),
            })
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap()
    };
    let manage = |method: &str, uri: &str, role: AdminRole, body: Option<serde_json::Value>| {
        Request::builder()
            .method(method)
            .uri(format!("/broadcast{uri}"))
            .header("content-type", "application/json")
            .extension(admin(role))
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap()
    };
    let on = Some(serde_json::json!({ "enabled": true }));

    let off = cabinet
        .clone()
        .oneshot(ask("GET", "/news", true, None))
        .await
        .unwrap();
    assert_eq!(off.status(), StatusCode::NOT_FOUND);
    assert_eq!(json_of(off).await["error"]["code"], "news.off");
    let denied = panel
        .clone()
        .oneshot(manage("PUT", "/site", AdminRole::Support, on.clone()))
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let switched = panel
        .clone()
        .oneshot(manage("PUT", "/site", AdminRole::Admin, on))
        .await
        .unwrap();
    assert_eq!(switched.status(), StatusCode::OK);
    assert_eq!(json_of(switched).await["enabled"], true);

    let made = panel
        .clone()
        .oneshot(manage(
            "POST",
            "/broadcasts",
            AdminRole::Admin,
            Some(serde_json::json!({
                "channel": "site",
                "text": "Новость",
                "audience": { "kind": "all" },
                "site": { "card": true },
            })),
        ))
        .await
        .unwrap();
    let made = json_of(made).await;
    assert_eq!(made["site"]["shown"], true);
    let id = made["id"].as_i64().unwrap();
    let sent = panel
        .clone()
        .oneshot(manage(
            "POST",
            &format!("/broadcasts/{id}/send"),
            AdminRole::Admin,
            Some(serde_json::json!({})),
        ))
        .await
        .unwrap();
    assert_eq!(json_of(sent).await["status"], "done");

    let limited = cabinet
        .clone()
        .oneshot(ask("GET", "/news/state", false, None))
        .await
        .unwrap();
    assert_eq!(limited.status(), StatusCode::FORBIDDEN);
    let state = cabinet
        .clone()
        .oneshot(ask("GET", "/news/state", true, None))
        .await
        .unwrap();
    let state = json_of(state).await;
    assert_eq!(
        (&state["unread"], &state["card"]["id"]),
        (&serde_json::json!(1), &serde_json::json!(id))
    );
    for (uri, unread) in [("seen", 1), ("close", 0), ("click", 0)] {
        let left = cabinet
            .clone()
            .oneshot(ask("POST", &format!("/news/{id}/{uri}"), true, None))
            .await
            .unwrap();
        assert_eq!(json_of(left).await["unread"], unread, "{uri}");
    }
    let read = cabinet
        .clone()
        .oneshot(ask(
            "POST",
            "/news/read",
            true,
            Some(serde_json::json!({ "at": Utc::now() })),
        ))
        .await
        .unwrap();
    assert_eq!(json_of(read).await["unread"], 0);

    let report = panel
        .clone()
        .oneshot(manage(
            "PUT",
            &format!("/broadcasts/{id}/site"),
            AdminRole::Admin,
            Some(serde_json::json!({ "card": false, "until": null })),
        ))
        .await
        .unwrap();
    let report = json_of(report).await;
    assert_eq!(
        report["site"],
        serde_json::json!({
            "shown": true, "card": false, "until": null,
            "total": 1, "seen": 1, "closed": 1, "clicked": 1,
        })
    );
    let hidden = panel
        .oneshot(manage(
            "DELETE",
            &format!("/broadcasts/{id}/site"),
            AdminRole::Admin,
            None,
        ))
        .await
        .unwrap();
    assert!(json_of(hidden).await["site"]["until"].is_string());
    let feed = cabinet
        .oneshot(ask("GET", "/news", true, None))
        .await
        .unwrap();
    assert_eq!(json_of(feed).await["items"], serde_json::json!([]));
}

#[test]
fn показ_на_сайте_приводится_к_каналу() {
    assert_eq!(Show::clean(None, Channel::Bot), None);
    assert_eq!(Show::clean(None, Channel::Site), Some(SHOWN));
    assert_eq!(
        Show::clean(Some(Show::default()), Channel::Site),
        Some(SHOWN)
    );
    let hidden = Show {
        shown: false,
        card: true,
        until: Some(Utc::now()),
    };
    assert_eq!(
        Show::clean(Some(hidden), Channel::Both),
        Some(Show::default())
    );
    assert_eq!(Show::clean(Some(CARD), Channel::Bot), Some(CARD));
}
