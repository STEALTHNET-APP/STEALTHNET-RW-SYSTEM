use super::*;
use crate::alerts::{AlertsUpdate, RouteInput};
use crate::support::{AUTO_CLOSED_AUDIT, AutoClosed, Scope};
use sn_domain::alerts::AlertKind;
use sn_domain::ids::TicketId;
use sn_domain::paging::PageRequest;
use sn_domain::support::{TicketOrder, TicketStatus};
use sn_modules::catalog::support_queue::store as claims;

async fn queue_env() -> Option<Env> {
    env_with(ModuleRegistry::new(sn_modules::catalog::all()).unwrap()).await
}

async fn switch(services: &Services, on: bool) {
    services
        .modules()
        .set_enabled(services.store(), ModuleId::SupportQueue, on, None)
        .await
        .unwrap();
}

async fn route(services: &Services, admin: AdminId, on: bool) {
    services
        .alerts()
        .update(
            &AlertsUpdate {
                routes: vec![RouteInput {
                    kind: AlertKind::SupportLate,
                    on,
                    topic: None,
                }],
            },
            admin,
        )
        .await
        .unwrap();
}

async fn asked(services: &Services, client: ClientId, body: &str) -> TicketId {
    services
        .support()
        .open(
            client,
            &OpenTicket {
                subscription_id: None,
                channel: TicketChannel::Bot,
                subject: Some("Не подключается".into()),
                body: body.into(),
            },
        )
        .await
        .unwrap()
}

async fn answer(services: &Services, admin: AdminId, ticket: TicketId) {
    services
        .support()
        .reply(
            ticket,
            &ReplyRequest {
                body: "Обновите подписку в приложении".into(),
                close: false,
            },
            Actor::Admin(admin),
        )
        .await
        .unwrap();
}

async fn late(services: &Services) -> Vec<String> {
    services
        .alerts()
        .collect()
        .await
        .unwrap()
        .into_iter()
        .filter(|alert| alert.kind == AlertKind::SupportLate)
        .map(|alert| alert.html)
        .collect()
}

async fn count(services: &Services, sql: &str) -> i64 {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar(sql)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn shift(services: &Services, ticket: TicketId, minutes: i32) {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query(
        "UPDATE ticket_messages SET created_at = created_at - make_interval(mins => $2) WHERE ticket_id = $1",
    )
    .bind(ticket.0)
    .bind(minutes)
    .execute(conn.conn())
    .await
    .unwrap();
}

#[tokio::test]
async fn выключенная_очередь_ничего_не_добавляет_и_не_шлёт() {
    let Some(env) = queue_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    let client = telegram_client(services, 7_301).await;
    let ticket = asked(services, client, "Не открывается сайт").await;
    shift(services, ticket, 600).await;
    env.clock.set(Utc::now());
    assert!(!services.support().queue_on());
    assert!(!services.alerts().kinds().contains(&AlertKind::SupportLate));
    route(services, admin, true).await;
    assert!(late(services).await.is_empty());
    assert_eq!(
        count(services, "SELECT count(*) FROM support_sla_alerts").await,
        0
    );
    let thread = services
        .support()
        .thread(ticket, Actor::Admin(admin))
        .await
        .unwrap();
    assert_eq!(thread.queue, None);
    let shown = serde_json::to_value(&thread).unwrap();
    assert!(shown.get("queue").is_none(), "{shown}");
    let (page, counts) = services
        .support()
        .list_view(
            TicketFilter::Waiting,
            TicketOrder::Recent,
            PageRequest::default(),
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(counts.mine, None);
    assert!(page.items.iter().all(|item| item.queue.is_none()));
    let shown = serde_json::to_value(&page.items[0]).unwrap();
    assert!(shown.get("queue").is_none(), "{shown}");
    env.db.cleanup().await;
}

#[tokio::test]
async fn просрочка_уходит_в_группу_один_раз_на_каждое_ожидание() {
    let Some(env) = queue_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    switch(services, true).await;
    assert!(services.alerts().kinds().contains(&AlertKind::SupportLate));
    let client = telegram_client(services, 7_302).await;
    let stale = asked(services, client, "Давно жду").await;
    shift(services, stale, 300).await;
    let ticket = asked(services, client, "Не подключается на телефоне").await;
    route(services, admin, true).await;

    env.clock.set(Utc::now() + Duration::minutes(30));
    assert!(late(services).await.is_empty());
    assert_eq!(
        count(
            services,
            "SELECT count(*) FROM support_sla_alerts WHERE alerted"
        )
        .await,
        0
    );
    assert_eq!(
        count(services, "SELECT count(*) FROM support_sla_alerts").await,
        1
    );

    env.clock.set(Utc::now() + Duration::minutes(61));
    let sent = late(services).await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(
        sent[0].contains(&format!("Обращение №{} ждёт ответа дольше срока", ticket.0)),
        "{}",
        sent[0]
    );
    assert!(sent[0].contains("срок — 1 ч"), "{}", sent[0]);
    assert!(sent[0].contains("Никто не взял в работу"), "{}", sent[0]);
    assert!(
        sent[0].contains("«Не подключается на телефоне»"),
        "{}",
        sent[0]
    );
    assert!(late(services).await.is_empty(), "второй раз не шлём");

    answer(services, admin, ticket).await;
    services
        .support()
        .reply(
            ticket,
            &ReplyRequest {
                body: "Всё равно не работает".into(),
                close: false,
            },
            Actor::Client(client),
        )
        .await
        .unwrap();
    {
        let mut tx = services.store().begin().await.unwrap();
        claims::claim(&mut tx, ticket, admin, false).await.unwrap();
        tx.commit().await.unwrap();
    }
    env.clock.set(Utc::now() + Duration::minutes(30));
    assert!(
        late(services).await.is_empty(),
        "новое ожидание ещё не просрочено"
    );
    env.clock.set(Utc::now() + Duration::minutes(62));
    let again = late(services).await;
    assert_eq!(again.len(), 1, "{again:?}");
    assert!(
        again[0].contains("В работе у owner@example.com"),
        "{}",
        again[0]
    );
    assert!(again[0].contains("«Всё равно не работает»"), "{}", again[0]);
    assert_eq!(
        count(services, "SELECT count(*) FROM support_sla_alerts").await,
        2
    );
    env.db.cleanup().await;
}

#[tokio::test]
async fn при_выключенном_виде_просрочки_отмечаются_молча() {
    let Some(env) = queue_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    switch(services, true).await;
    let client = telegram_client(services, 7_303).await;
    let ticket = asked(services, client, "Где мой ключ").await;
    env.clock.set(Utc::now() + Duration::minutes(61));
    assert!(late(services).await.is_empty());
    assert_eq!(
        count(
            services,
            "SELECT count(*) FROM support_sla_alerts WHERE NOT alerted"
        )
        .await,
        1
    );
    route(services, admin, true).await;
    assert!(late(services).await.is_empty(), "старое не догоняет");
    let mut conn = services.store().conn().await.unwrap();
    assert_eq!(claims::claim_of(&mut conn, ticket).await.unwrap(), None);
    drop(conn);
    env.db.cleanup().await;
}

#[tokio::test]
async fn автозакрытие_при_включённой_очереди_работает_как_раньше() {
    let Some(env) = queue_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    switch(services, true).await;
    let client = telegram_client(services, 7_304).await;
    env.clock.set(Utc::now());
    services
        .settings_ops()
        .update_core(
            &CoreUpdate {
                support_auto_close: Some(crate::settings::AutoCloseUpdate {
                    days: 3,
                    text: None,
                }),
                ..CoreUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
    let quiet = asked(services, client, "Не приходит код").await;
    answer(services, admin, quiet).await;
    let waiting = asked(services, client, "Жду ответа").await;
    {
        let mut tx = services.store().begin().await.unwrap();
        claims::claim(&mut tx, quiet, admin, false).await.unwrap();
        claims::claim(&mut tx, waiting, admin, false).await.unwrap();
        tx.commit().await.unwrap();
    }
    env.clock.set(Utc::now() + Duration::days(4));
    let report = services.support().auto_close().await.unwrap();
    assert_eq!(
        report,
        AutoClosed {
            quiet: 0,
            notified: 1
        }
    );
    let mut conn = services.store().conn().await.unwrap();
    assert_eq!(
        conn.tickets().get(quiet).await.unwrap().status,
        TicketStatus::Closed
    );
    assert_eq!(
        conn.tickets().get(waiting).await.unwrap().status,
        TicketStatus::Open
    );
    drop(conn);
    assert_eq!(
        count(
            services,
            &format!("SELECT count(*) FROM audit_log WHERE action = '{AUTO_CLOSED_AUDIT}'")
        )
        .await,
        1
    );
    let mine = services
        .support()
        .queue_list(
            Scope::Mine,
            admin,
            TicketOrder::Recent,
            PageRequest::default(),
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        mine.items
            .items
            .iter()
            .map(|i| i.ticket.id)
            .collect::<Vec<_>>(),
        [waiting]
    );
    assert_eq!(mine.counts.mine, Some(1));
    let mark = mine.items.items[0].queue.clone().unwrap();
    assert_eq!(mark.claimed_by.unwrap().email, "owner@example.com");
    assert!(mark.late);
    env.db.cleanup().await;
}

async fn listed(services: &Services, scope: Scope, admin: AdminId) -> crate::support::QueueList {
    services
        .support()
        .queue_list(
            scope,
            admin,
            TicketOrder::Recent,
            PageRequest::default(),
            None,
            None,
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn закрытое_обращение_не_числится_в_работе_а_после_открытия_возвращается() {
    let Some(env) = queue_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    switch(services, true).await;
    let client = telegram_client(services, 7_305).await;
    let ticket = asked(services, client, "Списали дважды").await;
    {
        let mut tx = services.store().begin().await.unwrap();
        claims::claim(&mut tx, ticket, admin, false).await.unwrap();
        tx.commit().await.unwrap();
    }
    assert_eq!(
        listed(services, Scope::Mine, admin).await.counts.mine,
        Some(1)
    );

    services
        .support()
        .close(ticket, Actor::Admin(admin))
        .await
        .unwrap();
    let mine = listed(services, Scope::Mine, admin).await;
    assert!(mine.items.items.is_empty());
    assert_eq!(mine.counts.mine, Some(0));
    let closed = listed(services, Scope::Filter(TicketFilter::Closed), admin).await;
    let mark = closed.items.items[0].queue.clone().unwrap();
    assert_eq!(mark.claimed_by, None);
    assert_eq!(mark.due_at, None);
    let thread = services
        .support()
        .thread(ticket, Actor::Admin(admin))
        .await
        .unwrap();
    assert_eq!(thread.queue.unwrap().claimed_by, None);

    services
        .support()
        .reopen(ticket, Actor::Admin(admin))
        .await
        .unwrap();
    let mine = listed(services, Scope::Mine, admin).await;
    assert_eq!(mine.counts.mine, Some(1));
    assert_eq!(
        mine.items.items[0]
            .queue
            .clone()
            .unwrap()
            .claimed_by
            .unwrap()
            .email,
        "owner@example.com"
    );
    env.db.cleanup().await;
}
