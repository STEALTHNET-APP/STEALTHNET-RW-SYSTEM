use super::presence::PRESENCE_TTL;
use super::store::{self, Claimed};
use super::*;
use crate::catalog::testing;
use chrono::{Duration, TimeZone};
use sn_domain::access::AdminRole;
use sn_domain::ids::{AdminId, TicketId};
use sn_domain::support::{MessageAuthor, TicketChannel};
use sn_store::testing::test_store;
use sn_store::{Db, NewAdmin, NewReply, NewTicket, Store, StoreError};
use std::time::Instant;

fn config(pairs: &[(&str, &str)]) -> ModuleConfig {
    ModuleConfig(
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), serde_json::json!(v)))
            .collect(),
    )
}

fn moscow() -> FixedOffset {
    FixedOffset::east_opt(3 * 3600).unwrap()
}

fn local(day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
    moscow()
        .with_ymd_and_hms(2026, 12, day, hour, minute, 0)
        .unwrap()
        .with_timezone(&Utc)
}

fn office() -> WorkHours {
    WorkHours {
        from: 10 * 60,
        to: 19 * 60,
        days: Days::Weekdays,
    }
}

#[test]
fn время_рабочего_дня_читается_в_минутах() {
    assert_eq!(clock("10:00"), Some(600));
    assert_eq!(clock(" 9:05 "), Some(545));
    assert_eq!(clock("7"), Some(420));
    assert_eq!(clock("24:00"), Some(1440));
    assert_eq!(clock("0:00"), Some(0));
    for bad in [
        "24:01", "25:00", "10:60", "ab", "", "10:", ":30", "1000", "-1:00",
    ] {
        assert_eq!(clock(bad), None, "{bad}");
    }
}

#[test]
fn настройки_по_умолчанию_круглосуточно_час() {
    let settings = Settings::parse(&ModuleConfig::default()).unwrap();
    assert_eq!(settings, Settings::default());
    assert_eq!(settings.sla_minutes, 60);
    assert_eq!(settings.work, None);
    let work = Settings::parse(&config(&[("hours", "work")])).unwrap();
    assert_eq!(work.work, Some(office()));
    let night = Settings::parse(&config(&[
        ("sla_minutes", "15"),
        ("hours", "work"),
        ("work_from", "22:00"),
        ("work_to", "6:00"),
        ("work_days", "all"),
    ]))
    .unwrap();
    assert_eq!(night.sla_minutes, 15);
    assert_eq!(night.work.unwrap().length(), 8 * 60);
    let whole = Settings::parse(&config(&[
        ("hours", "work"),
        ("work_from", "00:00"),
        ("work_to", "24:00"),
    ]))
    .unwrap();
    assert_eq!(whole.work.unwrap().length(), 24 * 60);
}

#[test]
fn неверные_настройки_не_сохраняются() {
    for pairs in [
        vec![("sla_minutes", "4")],
        vec![("sla_minutes", "10081")],
        vec![("sla_minutes", "час")],
        vec![("hours", "never")],
        vec![("hours", "work"), ("work_from", "25:00")],
        vec![("hours", "work"), ("work_from", "24:00")],
        vec![("hours", "work"), ("work_to", "19-00")],
        vec![
            ("hours", "work"),
            ("work_from", "10:00"),
            ("work_to", "10:30"),
        ],
        vec![("hours", "work"), ("work_days", "sundays")],
    ] {
        let config = config(&pairs);
        assert!(Settings::parse(&config).is_err(), "{pairs:?}");
        assert!(
            SupportQueueModule::default()
                .validate_config(&config)
                .is_err()
        );
        assert_eq!(Settings::of(&config), Settings::default());
    }
    let config = config(&[("hours", "always"), ("work_from", "мусор")]);
    assert!(Settings::parse(&config).is_ok());
}

#[test]
fn круглосуточно_срок_это_время_обращения_плюс_минуты() {
    let since = local(9, 3, 17);
    assert_eq!(
        schedule::due(since, 60, None, moscow()),
        since + Duration::minutes(60)
    );
}

#[test]
fn в_рабочие_часы_срок_стоит_ночью_и_в_выходные() {
    let work = office();
    let due = |since, sla| schedule::due(since, sla, Some(&work), moscow());
    assert_eq!(due(local(9, 12, 0), 60), local(9, 13, 0));
    assert_eq!(due(local(9, 18, 30), 60), local(10, 10, 30));
    assert_eq!(due(local(11, 22, 0), 60), local(14, 11, 0));
    assert_eq!(due(local(12, 12, 0), 60), local(14, 11, 0));
    assert_eq!(due(local(7, 7, 0), 60), local(7, 11, 0));
    assert_eq!(due(local(7, 10, 0), 600), local(8, 11, 0));
    assert_eq!(due(local(9, 19, 0), 5), local(10, 10, 5));
    let saturday = WorkHours {
        days: Days::MonSat,
        ..work
    };
    assert_eq!(
        schedule::due(local(12, 12, 0), 60, Some(&saturday), moscow()),
        local(12, 13, 0)
    );
}

#[test]
fn ночная_смена_через_полночь_считается_от_вчерашнего_начала() {
    let night = WorkHours {
        from: 22 * 60,
        to: 6 * 60,
        days: Days::All,
    };
    let due = |since, sla| schedule::due(since, sla, Some(&night), moscow());
    assert_eq!(due(local(9, 5, 30), 60), local(9, 22, 30));
    assert_eq!(due(local(9, 23, 0), 60), local(10, 0, 0));
    assert_eq!(due(local(9, 12, 0), 30), local(9, 22, 30));
    let weekdays = WorkHours {
        days: Days::Weekdays,
        ..night
    };
    assert_eq!(
        schedule::due(local(12, 1, 0), 60, Some(&weekdays), moscow()),
        local(12, 2, 0)
    );
    assert_eq!(
        schedule::due(local(12, 23, 0), 60, Some(&weekdays), moscow()),
        local(14, 23, 0)
    );
}

#[test]
fn просрочка_наступает_ровно_в_срок() {
    let due = local(9, 13, 0);
    assert!(!schedule::is_late(due, due - Duration::seconds(1)));
    assert!(schedule::is_late(due, due));
}

#[test]
fn присутствие_видно_другим_и_гаснет_без_сигнала() {
    let presence = Presence::default();
    let ticket = TicketId(7);
    let start = Instant::now();
    assert!(presence.touch(ticket, AdminId(1), start).is_empty());
    assert_eq!(presence.touch(ticket, AdminId(2), start), vec![AdminId(1)]);
    assert_eq!(presence.touch(ticket, AdminId(1), start), vec![AdminId(2)]);
    assert!(presence.touch(TicketId(8), AdminId(3), start).is_empty());
    let later = start + PRESENCE_TTL;
    assert!(presence.touch(ticket, AdminId(2), later).is_empty());
    assert_eq!(presence.touch(ticket, AdminId(1), later), vec![AdminId(2)]);
    presence.leave(ticket, AdminId(2));
    assert!(presence.touch(ticket, AdminId(1), later).is_empty());
}

async fn admin(store: &Store, email: &str) -> AdminId {
    let mut conn = store.conn().await.unwrap();
    conn.admins()
        .create(&NewAdmin {
            email: email.into(),
            password_hash: "hash".into(),
            role: AdminRole::Support,
            must_change_password: false,
        })
        .await
        .unwrap()
        .id
}

async fn ticket(store: &Store, ai: bool) -> TicketId {
    let client = testing::client(store).await;
    let mut conn = store.conn().await.unwrap();
    conn.tickets()
        .open(&NewTicket {
            client_id: client,
            subscription_id: None,
            channel: TicketChannel::Bot,
            subject: Some("Не работает".into()),
            body: "Помогите".into(),
            ai,
        })
        .await
        .unwrap()
}

async fn write(store: &Store, ticket: TicketId, author: MessageAuthor, admin: Option<AdminId>) {
    let mut conn = store.conn().await.unwrap();
    conn.tickets()
        .reply(&NewReply {
            ticket_id: ticket,
            author,
            admin_id: admin,
            body: "сообщение".into(),
            attachments: Vec::new(),
            close: false,
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn взять_себе_перехватить_и_отпустить() {
    let Some(db) = test_store().await else { return };
    let anna = admin(&db.store, "anna@example.test").await;
    let oleg = admin(&db.store, "oleg@example.test").await;
    let id = ticket(&db.store, false).await;
    let mut tx = db.store.begin().await.unwrap();
    assert_eq!(
        store::claim(&mut tx, id, anna, false).await.unwrap(),
        Claimed::Taken
    );
    assert_eq!(
        store::claim(&mut tx, id, anna, true).await.unwrap(),
        Claimed::Already
    );
    let Claimed::Busy(busy) = store::claim(&mut tx, id, oleg, false).await.unwrap() else {
        panic!("занятое обращение не взять без перехвата");
    };
    assert_eq!(busy.admin_id, anna);
    assert_eq!(busy.email, "anna@example.test");
    let Claimed::TakenOver(previous) = store::claim(&mut tx, id, oleg, true).await.unwrap() else {
        panic!("перехват не прошёл");
    };
    assert_eq!(previous.admin_id, anna);
    tx.commit().await.unwrap();
    let mut conn = db.store.conn().await.unwrap();
    let claims = store::claims(&mut conn, &[id, TicketId(id.0 + 1000)])
        .await
        .unwrap();
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0].0, id);
    assert_eq!(claims[0].1.admin_id, oleg);
    assert_eq!(store::mine(&mut conn, oleg).await.unwrap(), 1);
    assert_eq!(store::mine(&mut conn, anna).await.unwrap(), 0);
    assert!(!store::release(&mut conn, id, anna).await.unwrap());
    assert!(store::release(&mut conn, id, oleg).await.unwrap());
    assert_eq!(store::claim_of(&mut conn, id).await.unwrap(), None);
    assert!(store::claims(&mut conn, &[]).await.unwrap().is_empty());

    let err = store::claim(&mut conn, TicketId(id.0 + 1000), anna, false)
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::NotFound(_)), "{err}");
    conn.tickets().close(id).await.unwrap();
    let err = store::claim(&mut conn, id, anna, false).await.unwrap_err();
    assert!(matches!(err, StoreError::Invalid(_)), "{err}");
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn назначение_уходит_вместе_с_обращением() {
    let Some(db) = test_store().await else { return };
    let anna = admin(&db.store, "anna@example.test").await;
    let id = ticket(&db.store, false).await;
    let mut conn = db.store.conn().await.unwrap();
    store::claim(&mut conn, id, anna, false).await.unwrap();
    store::mark(&mut conn, id.0, 1, true).await.unwrap();
    assert!(conn.tickets().delete(id).await.unwrap());
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM support_claims) + (SELECT count(*) FROM support_sla_alerts)",
    )
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(left, 0);
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn ожидание_отмечается_один_раз_на_каждое_новое_сообщение() {
    let Some(db) = test_store().await else { return };
    let anna = admin(&db.store, "anna@example.test").await;
    let plain = ticket(&db.store, false).await;
    let robot = ticket(&db.store, true).await;
    let answered = ticket(&db.store, false).await;
    write(&db.store, answered, MessageAuthor::Support, Some(anna)).await;
    let mut conn = db.store.conn().await.unwrap();
    store::claim(&mut conn, plain, anna, false).await.unwrap();
    let now: DateTime<Utc> = sqlx::query_scalar("SELECT now()")
        .fetch_one(conn.conn())
        .await
        .unwrap();
    let later = now + Duration::minutes(1);
    let ids = |rows: &[store::Waiting]| rows.iter().map(|r| r.ticket_id).collect::<Vec<_>>();

    let early = store::unmarked(&mut conn, false, now - Duration::hours(1), 50)
        .await
        .unwrap();
    assert!(early.is_empty());
    let all = store::unmarked(&mut conn, false, later, 50).await.unwrap();
    assert_eq!(ids(&all), vec![plain.0, robot.0]);
    assert_eq!(all[0].claimed_by.as_deref(), Some("anna@example.test"));
    assert_eq!(all[0].body, "Помогите");
    let people = store::unmarked(&mut conn, true, later, 50).await.unwrap();
    assert_eq!(ids(&people), vec![plain.0]);

    store::mark(&mut conn, plain.0, people[0].waiting_key, true)
        .await
        .unwrap();
    assert!(
        store::unmarked(&mut conn, true, later, 50)
            .await
            .unwrap()
            .is_empty()
    );
    drop(conn);

    write(&db.store, plain, MessageAuthor::Support, Some(anna)).await;
    let mut conn = db.store.conn().await.unwrap();
    assert!(
        store::unmarked(&mut conn, true, later, 50)
            .await
            .unwrap()
            .is_empty()
    );
    drop(conn);
    write(&db.store, plain, MessageAuthor::Client, None).await;
    let mut conn = db.store.conn().await.unwrap();
    let again = store::unmarked(&mut conn, true, later + Duration::minutes(1), 50)
        .await
        .unwrap();
    assert_eq!(ids(&again), vec![plain.0]);
    assert_ne!(again[0].waiting_key, people[0].waiting_key);
    drop(conn);
    db.cleanup().await;
}
