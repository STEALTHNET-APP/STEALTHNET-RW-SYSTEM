use super::super::site_tests::{rows, texts_for};
use super::super::tests::{
    FakeMail, FakeSender, admin, context_with, draft, fast, fast_mail, json_of, mail_client, owner,
    spawn_engine, spawn_mail, tg_client, wait_status,
};
use super::super::*;
use super::*;
use crate::registry::ModuleRegistry;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_domain::access::AdminRole;
use sn_store::testing::test_store;
use std::sync::Arc;
use tower::ServiceExt;

fn keys(text: &str, numbers: Numbers) -> Vec<String> {
    sheet(text.as_bytes(), numbers)
        .people
        .iter()
        .map(|person| {
            person
                .keys
                .iter()
                .map(|key| {
                    let kind = match key.kind {
                        Kind::Telegram => "tg",
                        Kind::Email => "mail",
                        Kind::Client => "id",
                    };
                    format!("{kind}:{}", key.value)
                })
                .collect::<Vec<_>>()
                .join("+")
        })
        .collect()
}

fn sheet(bytes: &[u8], numbers: Numbers) -> Sheet {
    read(bytes, numbers).unwrap()
}

fn refused(bytes: &[u8]) -> String {
    read(bytes, Numbers::Telegram).unwrap_err().to_string()
}

#[test]
fn список_читается_с_заголовком_кавычками_и_точкой_с_запятой() {
    let text = "\u{feff}\"Имя; полностью\";\"Telegram ID\";Почта\r\n\
                \"Пётр \"\"Первый\"\"\";\"100200\";\r\n\
                Анна;;Anna@Example.com\r\n\
                \"Две\nстроки\";300400;two@example.com\r\n\
                Никто;;\r\n";
    let read = sheet(text.as_bytes(), Numbers::Telegram);
    assert_eq!(
        keys(text, Numbers::Telegram),
        vec![
            "tg:100200",
            "mail:anna@example.com",
            "tg:300400+mail:two@example.com"
        ]
    );
    assert_eq!(read.unread, 1);
    assert!(!read.numeric);
}

#[test]
fn выгрузка_самой_панели_читается_по_telegram_id() {
    let text = "\u{feff}Номер;Имя;Telegram ID;Telegram;Почта;Статус\n\
                7;Анна;100200;@anna;a@example.com;Активна\n\
                8;Борис;;;b@example.com;Активна\n\
                9;Вера;;;;Активна\n";
    assert_eq!(
        keys(text, Numbers::Telegram),
        vec!["tg:100200+mail:a@example.com", "mail:b@example.com"]
    );
    assert_eq!(
        keys(text, Numbers::Client),
        vec!["tg:100200+mail:a@example.com", "mail:b@example.com", "id:9"]
    );
}

#[test]
fn кириллица_читается_в_любой_кодировке_таблиц() {
    let text = "Клиент;Почта\n5;a@example.com\n";
    let single: Vec<u8> = text
        .chars()
        .map(|c| match c {
            'А'..='я' => u8::try_from(u32::from(c) - 0x0410 + 0xc0).unwrap(),
            c => u8::try_from(u32::from(c)).unwrap(),
        })
        .collect();
    let mut little = vec![0xff, 0xfe];
    little.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let mut big = vec![0xfe, 0xff];
    big.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
    for bytes in [text.as_bytes().to_vec(), single, little, big] {
        let people = sheet(&bytes, Numbers::Telegram).people;
        assert_eq!(people.len(), 1);
        assert_eq!(people[0].keys[0].value, "a@example.com");
    }
}

#[test]
fn простой_список_читается_в_столбик_через_пробел_и_через_запятую() {
    let wanted = vec!["tg:100200", "mail:a@example.com", "id:15"];
    for text in [
        "100200\na@example.com\n№15\n",
        "100200, a@example.com, #15",
        "100200 a@example.com №15",
        "\n\n 100200 \r\n\r\na@example.com\r\n№ 15\r\n",
    ] {
        assert_eq!(keys(text, Numbers::Telegram), wanted, "{text:?}");
    }
    assert_eq!(
        keys("a@example.com\nb@example.com\n100200\n", Numbers::Telegram),
        vec!["mail:a@example.com", "mail:b@example.com", "tg:100200"]
    );
    assert_eq!(keys("15\n16.0\n", Numbers::Client), vec!["id:15", "id:16"]);
    assert_eq!(
        keys("user_id\n100200\n", Numbers::Telegram),
        vec!["tg:100200"]
    );
    assert_eq!(
        keys("sep=|\nid|name\n15|A\n", Numbers::Client),
        vec!["id:15"]
    );
    assert_eq!(
        keys("tg_id\temail\n100200\ta@example.com\n", Numbers::Telegram),
        vec!["tg:100200+mail:a@example.com"]
    );
    assert!(sheet(b"100200\n100300\n", Numbers::Telegram).numeric);
}

#[test]
fn непонятный_файл_отклоняется_понятными_словами() {
    assert!(refused(b"PK\x03\x04rest").contains("CSV"));
    assert!(refused(b"a\0b").contains(".csv"));
    assert!(refused(b"").contains("пустой"));
    assert!(refused("telegram_id;email\n".as_bytes()).contains("только названия"));
    assert!(refused("Имя\nАнна\nБорис\n".as_bytes()).contains("нет ни Telegram ID"));
    assert!(refused("id\n\"100200\n".as_bytes()).contains("кавычка"));
    assert!(refused("100200;500\n100300;700\n".as_bytes()).contains("названия столбцов"));
    let big = vec![b'1'; BYTES_MAX + 1];
    assert!(refused(&big).contains("больше 5 МБ"));
    let long = "100200\n".repeat(ROWS_MAX + 1);
    assert!(refused(long.as_bytes()).contains("строк"));
    let titled = format!("telegram_id\n{}", "100200\n".repeat(ROWS_MAX));
    assert_eq!(
        sheet(titled.as_bytes(), Numbers::Telegram).people.len(),
        ROWS_MAX
    );
}

#[test]
fn старые_аудитории_читаются_как_раньше() {
    for text in [
        r#"{"kind":"all"}"#,
        r#"{"kind":"tariff","tariff_id":4}"#,
        r#"{"kind":"expiring","days":3}"#,
    ] {
        let read: Audience = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), text);
        assert_eq!(read.list(), None);
    }
    let list: Audience = serde_json::from_str(r#"{"kind":"list","list_id":3}"#).unwrap();
    assert_eq!(
        list,
        Audience::List {
            list_id: 3,
            total: 0
        }
    );
    assert!(
        Audience::List {
            list_id: 0,
            total: 1
        }
        .check()
        .is_err()
    );
}

#[tokio::test]
async fn до_отправки_видно_найденных_повторы_и_ненайденных() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), Some(FakeMail::new()));
    let first = mail_client(store, Some(73_001), Some("One@Example.com")).await;
    let second = mail_client(store, None, Some("two@example.com")).await;
    tg_client(store, 73_003).await;
    let text = format!(
        "telegram_id;email;client_id\n\
         73001;;\n;one@example.com;\n;TWO@example.com;\n;;{}\n99999;;\n99999;;\n;stranger@example.com;\n;;\n-;-;-\n",
        second.0
    );
    let loaded = load(&ctx, text.as_bytes(), Numbers::Telegram, None)
        .await
        .unwrap();
    assert_eq!(loaded.total, 2);
    assert_eq!(
        loaded.by,
        Found {
            telegram: 1,
            email: 1,
            client: 0
        }
    );
    assert_eq!(
        (loaded.duplicates, loaded.missing, loaded.unread),
        (3, 2, 1)
    );
    assert_eq!(loaded.missing_values, vec!["99999", "stranger@example.com"]);
    assert_eq!(loaded.rows, 8);
    let mut conn = store.conn().await.unwrap();
    let kept: Vec<i64> = sqlx::query_scalar(
        "SELECT client_id FROM broadcast_list_clients WHERE list_id = $1 ORDER BY client_id",
    )
    .bind(loaded.list_id.unwrap())
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(kept, vec![first.0, second.0]);
    drop(conn);
    let nobody = load(&ctx, b"99999\n88888\n", Numbers::Telegram, None)
        .await
        .unwrap();
    assert_eq!((nobody.list_id, nobody.total, nobody.missing), (None, 0, 2));
    assert_eq!(rows(store, "broadcast_lists").await, 1);
    db.cleanup().await;
}

async fn list_of(ctx: &ModuleContext, text: &str) -> Audience {
    let loaded = load(ctx, text.as_bytes(), Numbers::Telegram, None)
        .await
        .unwrap();
    Audience::List {
        list_id: loaded.list_id.unwrap(),
        total: 999,
    }
}

#[tokio::test]
async fn по_списку_уходит_только_своим_в_бот_на_почту_и_на_сайт() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(sender.clone()), Some(mail.clone()));
    site::switch(&ctx, true, None).await.unwrap();
    let listed = mail_client(store, Some(73_101), Some("in@example.com")).await;
    let other = mail_client(store, Some(73_102), Some("out@example.com")).await;
    let audience = list_of(&ctx, "73101\n73999\n").await;
    let seen = reach(&ctx, audience.clone()).await.unwrap();
    assert_eq!((seen.recipients, seen.emails, seen.site), (1, 1, Some(1)));
    let made = create(
        &ctx,
        &Draft {
            channel: Channel::Both,
            subject: Some("По списку".into()),
            site: Some(site::Show {
                shown: true,
                card: false,
                until: None,
            }),
            ..draft("Для своих", audience.clone())
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(made.audience_label, "Список клиентов: 1");
    start(&ctx, made.id, None, None).await.unwrap();
    let only = create(
        &ctx,
        &Draft {
            channel: Channel::Site,
            site: Some(site::Show {
                shown: true,
                card: false,
                until: None,
            }),
            ..draft("Только на сайте", audience)
        },
        None,
    )
    .await
    .unwrap();
    start(&ctx, only.id, None, None).await.unwrap();
    let bot = spawn_engine(&ctx, &sender, fast());
    let post = spawn_mail(&ctx, &mail, fast_mail());
    wait_status(store, made.id, Status::Done).await;
    bot.stop().await;
    post.stop().await;
    assert_eq!(sender.chats(), vec![73_101]);
    let to: Vec<String> = mail.mailed().into_iter().map(|m| m.to).collect();
    assert_eq!(to, vec!["in@example.com".to_string()]);
    let mut texts = texts_for(&ctx, listed).await;
    texts.sort();
    assert_eq!(texts, vec!["Для своих", "Только на сайте"]);
    assert!(texts_for(&ctx, other).await.is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn список_живёт_пока_нужен_копиям_и_уходит_вместе_с_ними() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    let client = tg_client(store, 73_201).await;
    tg_client(store, 73_202).await;
    let audience = list_of(&ctx, "73201\n73202\n").await;
    let made = create(&ctx, &draft("Список", audience), None)
        .await
        .unwrap();
    start(&ctx, made.id, None, None).await.unwrap();
    cancel(&ctx, made.id, None).await.unwrap();
    let again = copy(&ctx, made.id, None).await.unwrap();
    assert_eq!(again.audience, made.audience);
    let third = copy(&ctx, again.id, None).await.unwrap();
    delete(&ctx, again.id).await.unwrap();
    assert_eq!(rows(store, "broadcast_lists").await, 1);

    let mut tx = store.begin().await.unwrap();
    sqlx::query("UPDATE clients SET deleted_at = now() WHERE id = $1")
        .bind(client.0)
        .execute(tx.conn())
        .await
        .unwrap();
    tx.clients().purge(&[client]).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(rows(store, "broadcast_list_clients").await, 1);
    assert_eq!(
        reach(&ctx, third.audience.clone())
            .await
            .unwrap()
            .recipients,
        1
    );

    let mut conn = store.conn().await.unwrap();
    sqlx::query("UPDATE broadcast_lists SET created_at = now() - interval '3 days'")
        .execute(conn.conn())
        .await
        .unwrap();
    assert_eq!(prune(&mut conn, 24).await.unwrap(), 0);
    sqlx::query("DELETE FROM broadcasts WHERE id = $1")
        .bind(made.id)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    delete(&ctx, third.id).await.unwrap();
    assert_eq!(rows(store, "broadcast_lists").await, 0);
    assert_eq!(rows(store, "broadcast_list_clients").await, 0);

    let unused = list_of(&ctx, "73202\n").await;
    let mut conn = store.conn().await.unwrap();
    assert_eq!(prune(&mut conn, 24).await.unwrap(), 0);
    sqlx::query("UPDATE broadcast_lists SET created_at = now() - interval '3 days'")
        .execute(conn.conn())
        .await
        .unwrap();
    assert_eq!(prune(&mut conn, 24).await.unwrap(), 1);
    drop(conn);
    for err in [
        reach(&ctx, unused.clone()).await.map(|_| ()).unwrap_err(),
        create(&ctx, &draft("Поздно", unused), None)
            .await
            .map(|_| ())
            .unwrap_err(),
    ] {
        assert!(err.to_string().contains("загрузите его снова"), "{err}");
    }
    db.cleanup().await;
}

#[tokio::test]
async fn загрузить_список_можно_только_с_правом_и_в_пределах_размера() {
    let Some(db) = test_store().await else {
        return;
    };
    owner(&db).await;
    let ctx = context_with(&db.store, Some(FakeSender::new()), None);
    let client = tg_client(&db.store, 73_301).await;
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.admin_router(ctx.clone());
    let call = |role, query: &str, body: Vec<u8>| {
        Request::post(format!("/broadcast/lists{query}"))
            .header("content-type", "text/csv")
            .extension(admin(role))
            .body(Body::from(body))
            .unwrap()
    };
    let denied = router
        .clone()
        .oneshot(call(AdminRole::Support, "", b"73301".to_vec()))
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let loaded = router
        .clone()
        .oneshot(call(AdminRole::Admin, "", b"73301".to_vec()))
        .await
        .unwrap();
    assert_eq!(loaded.status(), StatusCode::OK);
    let loaded = json_of(loaded).await;
    assert_eq!(
        (&loaded["total"], &loaded["by"]["telegram"]),
        (&1.into(), &1.into())
    );
    let by_number = router
        .clone()
        .oneshot(call(
            AdminRole::Admin,
            "?numbers=client",
            client.0.to_string().into_bytes(),
        ))
        .await
        .unwrap();
    assert_eq!(json_of(by_number).await["by"]["client"], 1);
    let big = router
        .oneshot(call(AdminRole::Admin, "", vec![b'1'; BYTES_MAX + 1]))
        .await
        .unwrap();
    assert!(big.status().is_client_error());
    let big = json_of(big).await;
    assert_eq!(big["error"]["code"], "broadcast.list");
    assert_eq!(rows(&db.store, "broadcast_lists").await, 2);
    db.cleanup().await;
}
