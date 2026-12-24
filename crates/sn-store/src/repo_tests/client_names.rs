use super::fixtures::*;
use crate::testing::test_store;
use crate::*;
use chrono::Utc;
use serde_json::{Value, json};
use sn_domain::client::{IdentityKind, NewIdentity};
use sn_domain::ids::{ClientId, TariffId};
use sn_domain::money::Currency;
use sn_domain::paging::PageRequest;
use sn_domain::subscription::SubscriptionKind;
use sn_domain::support::{TicketChannel, TicketFilter, TicketOrder};
use std::collections::HashMap;

struct Login {
    kind: IdentityKind,
    value: &'static str,
    meta: Value,
}

fn yandex(value: &'static str, meta: Value) -> Login {
    Login {
        kind: IdentityKind::Yandex,
        value,
        meta,
    }
}

async fn signed(conn: &mut Conn, person: Person<'_>, logins: &[Login]) -> ClientId {
    let id = client(conn, &person).await;
    for login in logins {
        let mut identity = NewIdentity::new(login.kind, login.value, true).unwrap();
        identity.meta = login.meta.clone();
        conn.clients().add_identity(id, &identity).await.unwrap();
    }
    id
}

async fn cases(conn: &mut Conn) -> Vec<(ClientId, Option<&'static str>)> {
    let mut out = Vec::new();
    for (person, logins, name) in [
        (
            Person::NOBODY,
            vec![yandex(
                "id:101",
                json!({"email": "ivan.petrov@example.com", "login": "vanya-77"}),
            )],
            Some("ivan.petrov"),
        ),
        (
            Person::NOBODY,
            vec![yandex("id:102", json!({"login": "olga-login"}))],
            Some("olga-login"),
        ),
        (
            Person::NOBODY,
            vec![yandex("id:103", json!({"namespace": "id"}))],
            None,
        ),
        (
            Person::NOBODY,
            vec![yandex("id:104", json!({"email": " ", "login": null}))],
            None,
        ),
        (
            Person::NOBODY,
            vec![Login {
                kind: IdentityKind::Google,
                value: "g-105",
                meta: json!({"email": "boss@example.org", "email_verified": false, "private_email": false, "name": " Пётр Ёлкин ", "first_name": "Пётр", "last_name": "Ёлкин"}),
            }],
            Some("Пётр Ёлкин"),
        ),
        (
            Person::NOBODY,
            vec![Login {
                kind: IdentityKind::Google,
                value: "g-106",
                meta: json!({"email": "noname@example.org", "email_verified": false, "private_email": false, "name": null}),
            }],
            Some("noname"),
        ),
        (
            Person::NOBODY,
            vec![Login {
                kind: IdentityKind::Apple,
                value: "a-107",
                meta: json!({"email": "x7hidden@privaterelay.appleid.com", "private_email": true, "name": null}),
            }],
            None,
        ),
        (
            Person::NOBODY,
            vec![Login {
                kind: IdentityKind::Clerk,
                value: "user_108",
                meta: json!({"email": "y8hidden@privaterelay.appleid.com", "private_email": false, "login": "clerk-nick"}),
            }],
            Some("clerk-nick"),
        ),
        (
            Person::NOBODY,
            vec![
                yandex("id:109", json!({"email": "first@example.com"})),
                Login {
                    kind: IdentityKind::Google,
                    value: "g-109",
                    meta: json!({"email": "second@example.com", "name": "Мария Синицына"}),
                },
            ],
            Some("Мария Синицына"),
        ),
        (
            Person {
                telegram: Some(5_110),
                first_name: Some("Анна"),
                ..Person::NOBODY
            },
            vec![yandex("id:110", json!({"email": "anna.ya@example.com"}))],
            Some("Анна"),
        ),
        (
            Person {
                telegram: Some(5_111),
                ..Person::NOBODY
            },
            vec![yandex("id:111", json!({"email": "silent@example.com"}))],
            None,
        ),
        (
            Person {
                email: Some("bound@example.com"),
                ..Person::NOBODY
            },
            vec![
                yandex("id:112", json!({"email": "other@example.com"})),
                Login {
                    kind: IdentityKind::Google,
                    value: "g-112",
                    meta: json!({"name": "Другое Имя"}),
                },
            ],
            None,
        ),
    ] {
        out.push((signed(conn, person, &logins).await, name));
    }
    out
}

async fn ticket(conn: &mut Conn, client: ClientId) {
    conn.tickets()
        .open(&NewTicket {
            client_id: client,
            subscription_id: None,
            channel: TicketChannel::Cabinet,
            subject: None,
            body: "Не подключается".into(),
            ai: false,
        })
        .await
        .unwrap();
}

fn named(expected: &[(ClientId, Option<&'static str>)]) -> HashMap<ClientId, Option<String>> {
    expected
        .iter()
        .map(|(id, name)| (*id, name.map(str::to_string)))
        .collect()
}

#[tokio::test]
async fn клиент_сервиса_входа_назван_одинаково_во_всех_списках() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let expected = cases(&mut conn).await;
    let want = named(&expected);
    let ids: Vec<ClientId> = expected.iter().map(|(id, _)| *id).collect();
    let emails: HashMap<ClientId, Option<String>> = ids
        .iter()
        .map(|id| {
            let bound = Some(*id) == ids.last().copied();
            (*id, bound.then(|| "bound@example.com".to_string()))
        })
        .collect();

    let people = conn.clients().people(&ids).await.unwrap();
    assert_eq!(
        people
            .iter()
            .map(|(id, p)| (*id, p.name.clone()))
            .collect::<HashMap<_, _>>(),
        want
    );
    assert_eq!(
        people
            .into_iter()
            .map(|(id, p)| (id, p.email))
            .collect::<HashMap<_, _>>(),
        emails
    );

    let list = conn
        .clients()
        .search_at(
            &ClientFilter::default(),
            PageRequest::default(),
            Utc::now(),
            Currency::Usd,
        )
        .await
        .unwrap()
        .items;
    assert_eq!(
        list.iter()
            .map(|item| (item.client.id, item.name.clone()))
            .collect::<HashMap<_, _>>(),
        want
    );
    assert_eq!(
        list.into_iter()
            .map(|item| (item.client.id, item.email))
            .collect::<HashMap<_, _>>(),
        emails
    );

    let shelf = category(&mut conn, "Основные").await;
    let plan: TariffId = conn
        .tariffs()
        .create(&tariff(shelf, vec![period(30, 500, 45_000, 250)], &[1]))
        .await
        .unwrap()
        .id;
    for id in &ids {
        let sub = subscription(
            &mut conn,
            *id,
            Sub {
                kind: SubscriptionKind::Paid,
                status: None,
                expire_at: None,
                connected: false,
            },
        )
        .await;
        sqlx::query("UPDATE subscriptions SET tariff_id = $2 WHERE id = $1")
            .bind(sub.0)
            .bind(plan.0)
            .execute(conn.conn())
            .await
            .unwrap();
        ticket(&mut conn, *id).await;
    }
    let subscriptions = conn
        .subscriptions()
        .list_page(
            &SubscriptionFilter::default(),
            SubscriptionOrder::default(),
            None,
            50,
            Utc::now(),
        )
        .await
        .unwrap()
        .items;
    assert_eq!(
        subscriptions
            .into_iter()
            .map(|item| (item.client_id, item.name))
            .collect::<HashMap<_, _>>(),
        want
    );
    let holders = conn
        .tariffs()
        .usage(plan, Utc::now(), 50)
        .await
        .unwrap()
        .holders;
    assert_eq!(
        holders
            .into_iter()
            .map(|holder| (holder.client_id, holder.name))
            .collect::<HashMap<_, _>>(),
        want
    );
    let tickets = conn
        .tickets()
        .list_view(
            TicketFilter::Waiting,
            TicketOrder::Recent,
            PageRequest::default(),
            None,
            None,
        )
        .await
        .unwrap()
        .items;
    assert_eq!(
        tickets
            .into_iter()
            .map(|item| (item.ticket.client_id, item.client_name))
            .collect::<HashMap<_, _>>(),
        want
    );
    db.cleanup().await;
}

#[tokio::test]
async fn имя_для_карточки_есть_только_без_telegram_и_почты() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let expected = cases(&mut conn).await;
    for (n, (id, name)) in expected.iter().enumerate() {
        let name = name.filter(|_| n < 9);
        assert_eq!(
            conn.clients().login_name(*id).await.unwrap().as_deref(),
            name,
            "{n}"
        );
    }
    let (referrer, friend) = (expected[0].0, expected[1].0);
    let mut tx = db.store.begin().await.unwrap();
    sqlx::query("INSERT INTO referral_links (client_id, referrer_id) VALUES ($1, $2)")
        .bind(friend.0)
        .bind(referrer.0)
        .execute(tx.conn())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let stats = conn
        .clients()
        .card_stats(friend, Currency::Usd)
        .await
        .unwrap();
    let person = stats.referrer.unwrap();
    assert_eq!(person.client_id, referrer);
    assert_eq!(person.name.as_deref(), Some("ivan.petrov"));
    assert_eq!((person.email, person.telegram_username), (None, None));
    assert_eq!(
        conn.clients()
            .card_stats(referrer, Currency::Usd)
            .await
            .unwrap()
            .referrer,
        None
    );
    db.cleanup().await;
}

async fn clients_by(conn: &mut Conn, query: &str) -> Vec<ClientId> {
    let mut ids: Vec<ClientId> = conn
        .clients()
        .search_at(
            &ClientFilter {
                query: Some(query.into()),
                ..ClientFilter::default()
            },
            PageRequest::default(),
            Utc::now(),
            Currency::Usd,
        )
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.client.id)
        .collect();
    ids.sort_unstable();
    ids
}

async fn tickets_by(conn: &mut Conn, query: &str) -> Vec<ClientId> {
    let mut ids: Vec<ClientId> = conn
        .tickets()
        .list_view(
            TicketFilter::Waiting,
            TicketOrder::Recent,
            PageRequest::default(),
            None,
            Some(query),
        )
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.ticket.client_id)
        .collect();
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn клиент_сервиса_входа_находится_по_почте_её_началу_и_логину() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let expected = cases(&mut conn).await;
    let id = |n: usize| vec![expected[n].0];
    let digits = signed(
        &mut conn,
        Person::NOBODY,
        &[yandex(
            "id:120",
            json!({"email": "79990001122@example.com"}),
        )],
    )
    .await;
    for (query, want) in [
        ("ivan.petrov@example.com", id(0)),
        ("Ivan.Petrov@Example.com", id(0)),
        ("ivan.petrov@", id(0)),
        ("ivan.petrov", id(0)),
        ("IVAN", id(0)),
        ("vanya-77", id(0)),
        ("olga-login", id(1)),
        ("boss@example.org", id(4)),
        ("елкин петр", id(4)),
        ("noname", id(5)),
        ("clerk-nick", id(7)),
        ("anna.ya@example.com", id(9)),
        ("bound@example.com", id(11)),
        ("79990001122", vec![digits]),
        ("7999000112", vec![]),
        ("x7hidden", vec![]),
        ("x7hidden@privaterelay.appleid.com", vec![]),
        ("y8hidden", vec![]),
        ("ivan_petrov", vec![]),
        ("никого", vec![]),
    ] {
        assert_eq!(clients_by(&mut conn, query).await, want, "{query}");
    }
    for (id, _) in &expected {
        ticket(&mut conn, *id).await;
    }
    for (query, want) in [
        ("ivan.petrov@example.com", id(0)),
        ("Ivan.Petrov", id(0)),
        ("olga-login", id(1)),
        ("bound@example.com", id(11)),
        ("x7hidden", vec![]),
    ] {
        assert_eq!(tickets_by(&mut conn, query).await, want, "{query}");
    }
    db.cleanup().await;
}

async fn guest(conn: &mut Conn, email: &str, paid: bool, number: u8) -> ClientId {
    let id = client(conn, &Person::NOBODY).await;
    let purchase = conn
        .guest_purchases()
        .create(id, &[number; 32], Utc::now())
        .await
        .unwrap();
    conn.guest_purchases()
        .fill(
            purchase.id,
            &GuestDraft {
                email: Some(email),
                start_param: None,
                referral: None,
                accepted: &[],
            },
        )
        .await
        .unwrap();
    if paid {
        sqlx::query("UPDATE guest_purchases SET paid_at = now() WHERE id = $1")
            .bind(purchase.id)
            .execute(conn.conn())
            .await
            .unwrap();
        sqlx::query("UPDATE clients SET awaiting_payment = false WHERE id = $1")
            .bind(id.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    id
}

async fn listed(conn: &mut Conn, query: Option<&str>) -> Vec<(ClientId, Option<String>)> {
    conn.clients()
        .search_at(
            &ClientFilter {
                query: query.map(str::to_string),
                ..ClientFilter::default()
            },
            PageRequest::default(),
            Utc::now(),
            Currency::Usd,
        )
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|item| (item.client.id, item.name))
        .collect()
}

#[tokio::test]
async fn покупатель_без_регистрации_назван_по_почте_покупки() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let paid = guest(&mut conn, "anna.guest@example.com", true, 1).await;
    let waiting = guest(&mut conn, "waiting@example.com", false, 2).await;
    let nobody = client(&mut conn, &Person::NOBODY).await;
    let name = Some("anna.guest".to_string());
    assert_eq!(conn.clients().login_name(paid).await.unwrap(), name);
    assert_eq!(conn.clients().login_name(waiting).await.unwrap(), None);
    assert_eq!(conn.clients().login_name(nobody).await.unwrap(), None);
    let people = conn.clients().people(&[paid]).await.unwrap();
    assert_eq!((&people[&paid].name, &people[&paid].email), (&name, &None));
    let all: HashMap<_, _> = listed(&mut conn, None).await.into_iter().collect();
    assert_eq!(all, HashMap::from([(paid, name.clone()), (nobody, None)]));
    for query in ["anna", "GUEST anna", "anna.guest@example.com"] {
        assert_eq!(
            listed(&mut conn, Some(query)).await,
            vec![(paid, name.clone())],
            "{query}"
        );
    }
    assert!(listed(&mut conn, Some("waiting")).await.is_empty());
    conn.clients()
        .add_identity(
            paid,
            &NewIdentity::new(IdentityKind::Email, "entered@example.com", true).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(conn.clients().login_name(paid).await.unwrap(), None);
    db.cleanup().await;
}
