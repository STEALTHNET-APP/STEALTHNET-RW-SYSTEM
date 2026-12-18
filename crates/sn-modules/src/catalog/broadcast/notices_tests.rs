use super::auto_promo_tests::module;
use super::notices::{self, Copy, Group, KINDS, Setting};
use super::site;
use super::site::{Mark, News, Show};
use super::site_tests::{feed, news, rows};
use super::tests::{code, context_with, draft, tg_client};
use super::*;
use crate::catalog::testing;
use sn_store::testing::test_store;
use std::collections::BTreeSet;

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| (*id).to_string()).collect()
}

fn copy(client: ClientId, kind: &'static str, origin: &str) -> Copy {
    Copy {
        client,
        kind,
        origin: origin.into(),
        text: "Новый друг по вашей ссылке: @lena_k.".into(),
        button: Some(("Пригласить друга".into(), "/cabinet/friends".into())),
        card: false,
    }
}

#[test]
fn у_каждого_пункта_есть_название_в_кабинете() {
    let titles = include_str!("../../../../../web/src/cabinet/noticeTitles.ts");
    for kind in KINDS {
        assert!(
            titles.contains(&format!("\n  {}: () => t('", kind.id)),
            "{}",
            kind.id
        );
    }
}

#[test]
fn в_каталоге_нужные_пункты_отдельно_и_без_повторов() {
    let ids: BTreeSet<&str> = KINDS.iter().map(|kind| kind.id).collect();
    assert_eq!(ids.len(), KINDS.len());
    for id in [
        notices::REFERRAL_JOINED,
        notices::REFERRAL_LEVEL1,
        notices::REFERRAL_LEVEL2,
        notices::TRAFFIC_RESTRICTED,
        notices::GRACE_EXHAUSTED,
    ] {
        assert!(notices::find(id).is_some(), "{id}");
    }
    for group in Group::ALL {
        assert!(KINDS.iter().any(|kind| kind.group == group), "{group:?}");
    }
}

#[tokio::test]
async fn по_умолчанию_всё_выключено_а_выбор_сохраняется() {
    let Some(db) = test_store().await else {
        return;
    };
    let ctx = context_with(&db.store, None, None);
    let mut conn = db.store.conn().await.unwrap();
    let start = notices::view(&mut conn).await.unwrap();
    assert!(
        start
            .groups
            .iter()
            .flat_map(|g| &g.kinds)
            .all(|k| !k.on && !k.pop)
    );
    assert!(!start.site.enabled);
    assert_eq!(
        notices::wanted(&mut conn, notices::REFERRAL_JOINED)
            .await
            .unwrap(),
        None
    );

    let saved = notices::save(
        &ctx,
        Setting {
            on: set(&[notices::REFERRAL_JOINED, notices::TRAFFIC_RESTRICTED]),
            pop: set(&[notices::TRAFFIC_RESTRICTED, notices::REFERRAL_LEVEL2]),
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(saved.pop, set(&[notices::TRAFFIC_RESTRICTED]));
    assert_eq!(
        notices::wanted(&mut conn, notices::REFERRAL_JOINED)
            .await
            .unwrap(),
        None
    );
    site::switch(&ctx, true, None).await.unwrap();
    assert_eq!(
        notices::wanted(&mut conn, notices::REFERRAL_JOINED)
            .await
            .unwrap(),
        None
    );
    module(&db.store, "broadcast", true).await;
    assert_eq!(
        notices::wanted(&mut conn, notices::REFERRAL_JOINED)
            .await
            .unwrap(),
        Some(false)
    );
    assert_eq!(
        notices::wanted(&mut conn, notices::TRAFFIC_RESTRICTED)
            .await
            .unwrap(),
        Some(true)
    );
    assert_eq!(
        notices::wanted(&mut conn, notices::REFERRAL_LEVEL1)
            .await
            .unwrap(),
        None
    );
    let view = notices::view(&mut conn).await.unwrap();
    let on: Vec<&str> = view
        .groups
        .iter()
        .flat_map(|g| &g.kinds)
        .filter(|k| k.on)
        .map(|k| k.id)
        .collect();
    assert_eq!(on, [notices::REFERRAL_JOINED, notices::TRAFFIC_RESTRICTED]);
    assert_eq!(
        rows(
            &db.store,
            "audit_log WHERE action = 'broadcast.site_notices'"
        )
        .await,
        1
    );

    let wrong = notices::save(
        &ctx,
        Setting {
            on: set(&["no_such_notice"]),
            pop: BTreeSet::new(),
        },
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(code(wrong), "broadcast.invalid");
    assert_eq!(notices::setting(&mut conn).await.unwrap(), saved);
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn копия_пишется_один_раз_живёт_90_дней_и_уходит_вместе_с_клиентом() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let client = tg_client(store, 4801).await;
    let other = tg_client(store, 4802).await;
    let mut conn = store.conn().await.unwrap();
    assert!(
        notices::record(&mut conn, &copy(client, notices::REFERRAL_JOINED, "job:1"))
            .await
            .unwrap()
    );
    assert!(
        !notices::record(&mut conn, &copy(client, notices::REFERRAL_JOINED, "job:1"))
            .await
            .unwrap()
    );
    assert!(
        notices::record(&mut conn, &copy(other, notices::REFERRAL_JOINED, "job:1"))
            .await
            .unwrap()
    );
    assert!(
        notices::record(&mut conn, &copy(client, notices::REFERRAL_LEVEL1, "job:2"))
            .await
            .unwrap()
    );
    assert_eq!(rows(store, "client_site_notices").await, 3);

    sqlx::query("UPDATE client_site_notices SET created_at = now() - interval '91 days' WHERE origin = 'job:2'")
        .execute(conn.conn())
        .await
        .unwrap();
    assert_eq!(notices::prune(&mut conn).await.unwrap(), 1);
    assert_eq!(rows(store, "client_site_notices").await, 2);
    drop(conn);

    let mut tx = store.begin().await.unwrap();
    sqlx::query("UPDATE clients SET deleted_at = now() WHERE id = $1")
        .bind(client.0)
        .execute(tx.conn())
        .await
        .unwrap();
    tx.clients().purge(&[client]).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(rows(store, "client_site_notices").await, 1);
    db.cleanup().await;
}

fn kept(client: ClientId, kind: &'static str, origin: &str, text: &str, card: bool) -> Copy {
    Copy {
        text: text.into(),
        card,
        ..copy(client, kind, origin)
    }
}

async fn post(ctx: &ModuleContext, text: &str) -> i64 {
    let body = Draft {
        channel: Channel::Site,
        site: Some(Show {
            shown: true,
            card: false,
            until: None,
        }),
        ..draft(text, Audience::All)
    };
    let made = create(ctx, &body, None).await.unwrap();
    start(ctx, made.id, None, None).await.unwrap().id
}

#[tokio::test]
async fn копии_идут_в_ленте_вместе_с_рассылками_и_считаются_на_колокольчике() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    site::switch(&ctx, true, None).await.unwrap();
    module(store, "referral", true).await;
    let client = testing::client(store).await;
    let other = testing::client(store).await;
    let mut conn = store.conn().await.unwrap();
    notices::record(
        &mut conn,
        &kept(
            client,
            notices::REFERRAL_JOINED,
            "job:1",
            "Новый друг",
            false,
        ),
    )
    .await
    .unwrap();
    drop(conn);
    let post = post(&ctx, "Новости недели").await;
    let mut conn = store.conn().await.unwrap();
    notices::record(
        &mut conn,
        &kept(
            client,
            notices::TRAFFIC_RESTRICTED,
            "job:2",
            "Трафик кончился",
            true,
        ),
    )
    .await
    .unwrap();
    drop(conn);

    let shown = feed(&ctx, client).await;
    let texts: Vec<&str> = shown.items.iter().map(|i| i.text.as_str()).collect();
    assert_eq!(texts, ["Трафик кончился", "Новости недели", "Новый друг"]);
    let marks: Vec<Option<(&str, &str)>> = shown
        .items
        .iter()
        .map(|i| i.notice.as_ref().map(|n| (n.kind.as_str(), n.icon)))
        .collect();
    assert_eq!(
        marks,
        [
            Some((notices::TRAFFIC_RESTRICTED, "zap")),
            None,
            Some((notices::REFERRAL_JOINED, "users"))
        ]
    );
    assert!(shown.items[0].id < 0 && shown.items[2].id < 0);
    assert_eq!(shown.items[1].id, post);
    assert_eq!(
        shown.items[2]
            .buttons
            .iter()
            .map(|b| (b.text.as_str(), b.path.as_deref()))
            .collect::<Vec<_>>(),
        [("Пригласить друга", Some("/cabinet/friends"))]
    );
    assert_eq!(feed(&ctx, other).await.items.len(), 1);

    let state = news(&ctx, client).await;
    assert_eq!(state.unread, 3);
    let card = state.card.unwrap();
    assert_eq!(card.id, shown.items[0].id);
    assert_eq!(card.notice.unwrap().icon, "zap");

    assert_eq!(
        site::mark(&ctx, client, card.id, Mark::Closed)
            .await
            .unwrap(),
        Some(2)
    );
    assert_eq!(news(&ctx, client).await.card, None);
    assert_eq!(
        site::mark(&ctx, client, shown.items[2].id, Mark::Clicked)
            .await
            .unwrap(),
        Some(1)
    );
    assert_eq!(
        site::mark(&ctx, other, shown.items[2].id, Mark::Closed)
            .await
            .unwrap(),
        Some(1)
    );
    let mut conn = store.conn().await.unwrap();
    let marked: Vec<(bool, bool, bool)> = sqlx::query_as(
        "SELECT seen_at IS NOT NULL, closed_at IS NOT NULL, clicked_at IS NOT NULL \
         FROM client_site_notices ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(marked, [(true, false, true), (true, true, false)]);
    drop(conn);

    site::read(&ctx, client, Some(shown.now)).await.unwrap();
    assert_eq!(news(&ctx, client).await, News::default());

    module(store, "referral", false).await;
    assert!(feed(&ctx, client).await.items[2].buttons.is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn старые_копии_и_выключенный_показ_не_видны() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    let client = testing::client(store).await;
    let mut conn = store.conn().await.unwrap();
    notices::record(
        &mut conn,
        &kept(client, notices::REFERRAL_JOINED, "job:1", "Давно", false),
    )
    .await
    .unwrap();
    notices::record(
        &mut conn,
        &kept(client, notices::GRACE_EXHAUSTED, "job:2", "Недавно", false),
    )
    .await
    .unwrap();
    sqlx::query("UPDATE client_site_notices SET created_at = now() - interval '91 days' WHERE origin = 'job:1'")
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    assert_eq!(site::feed(&ctx, client, None).await.unwrap(), None);
    site::switch(&ctx, true, None).await.unwrap();
    let texts: Vec<String> = feed(&ctx, client)
        .await
        .items
        .into_iter()
        .map(|i| i.text)
        .collect();
    assert_eq!(texts, ["Недавно"]);
    assert_eq!(news(&ctx, client).await.unread, 1);
    db.cleanup().await;
}
