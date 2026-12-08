use super::*;
use crate::settings::AutoCloseUpdate;
use crate::support::{AUTO_CLOSED_AUDIT, AutoClosed};
use sn_domain::ids::TicketId;
use sn_domain::settings::{AUTO_CLOSE_TEXT, AutoClose};
use sn_domain::support::{MessageAuthor, TicketStatus};

const CLOSED_TEXT: &str =
    "Обращение закрыто: от вас не было ответа 3\u{a0}дня. Если вопрос остался, напишите нам снова.";

async fn asked(services: &Services, client: ClientId, body: &str) -> TicketId {
    services
        .support()
        .open(
            client,
            &OpenTicket {
                subscription_id: None,
                channel: TicketChannel::Bot,
                subject: None,
                body: body.into(),
            },
        )
        .await
        .unwrap()
}

async fn answered(services: &Services, admin: AdminId, client: ClientId, body: &str) -> TicketId {
    let ticket = asked(services, client, body).await;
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
    ticket
}

async fn auto_close(
    services: &Services,
    admin: AdminId,
    days: u32,
    text: Option<&str>,
) -> ServiceResult<AutoClose> {
    services
        .settings_ops()
        .update_core(
            &CoreUpdate {
                support_auto_close: Some(AutoCloseUpdate {
                    days,
                    text: text.map(str::to_string),
                }),
                ..CoreUpdate::default()
            },
            admin,
        )
        .await
        .map(|view| view.settings.support_auto_close)
}

async fn replies(services: &Services) -> Vec<serde_json::Value> {
    let mut conn = services.store().conn().await.unwrap();
    conn.jobs()
        .claim(50, std::time::Duration::from_secs(30))
        .await
        .unwrap()
        .iter()
        .filter_map(|job| job.typed().ok())
        .filter_map(|payload| match payload {
            JobPayload::Notify {
                template, params, ..
            } if template == crate::support::REPLY_TEMPLATE => Some(params),
            _ => None,
        })
        .collect()
}

async fn status(services: &Services, ticket: TicketId) -> TicketStatus {
    let mut conn = services.store().conn().await.unwrap();
    conn.tickets().get(ticket).await.unwrap().status
}

async fn audits(services: &Services) -> Vec<serde_json::Value> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT details FROM audit_log WHERE action = $1 ORDER BY id")
        .bind(AUTO_CLOSED_AUDIT)
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn без_настройки_обращения_не_закрываются_сами() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    let client = telegram_client(services, 6_201).await;
    env.clock.set(Utc::now());
    let ticket = answered(services, admin, client, "Не подключается").await;
    replies(services).await;
    env.clock.set(Utc::now() + Duration::days(400));
    let report = services.support().auto_close().await.unwrap();
    assert_eq!(report, AutoClosed::default());
    assert_eq!(status(services, ticket).await, TicketStatus::Open);
    assert!(replies(services).await.is_empty());
    assert!(audits(services).await.is_empty());
    env.db.cleanup().await;
}

#[tokio::test]
async fn молчащие_после_ответа_закрываются_с_сообщением_а_старые_молча() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    let client = telegram_client(services, 6_202).await;
    env.clock.set(Utc::now());
    let old = answered(services, admin, client, "Старый вопрос").await;
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query(
            "UPDATE tickets SET last_message_at = last_message_at - interval '10 days' WHERE id = $1",
        )
        .bind(old.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let setting = auto_close(services, admin, 3, None).await.unwrap();
    assert_eq!(setting.days, 3);
    assert_eq!(setting.text, None);
    assert!(setting.since.is_some());

    let fresh = answered(services, admin, client, "Новый вопрос").await;
    let waiting = asked(services, client, "Жду ответа").await;
    replies(services).await;
    assert_eq!(
        services.support().auto_close().await.unwrap(),
        AutoClosed::default(),
        "срок ещё не прошёл"
    );

    env.clock.set(Utc::now() + Duration::days(4));
    let report = services.support().auto_close().await.unwrap();
    assert_eq!(
        report,
        AutoClosed {
            quiet: 1,
            notified: 1
        }
    );
    assert_eq!(status(services, old).await, TicketStatus::Closed);
    assert_eq!(status(services, fresh).await, TicketStatus::Closed);
    assert_eq!(status(services, waiting).await, TicketStatus::Open);
    {
        let mut conn = services.store().conn().await.unwrap();
        let quiet = conn.tickets().messages(old).await.unwrap();
        assert!(quiet.iter().all(|m| m.author != MessageAuthor::System));
    }
    let sent = replies(services).await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["ticket_id"], fresh.0);
    assert_eq!(sent[0]["body"], CLOSED_TEXT);
    assert_eq!(sent[0]["closed"], true);

    let thread = services
        .support()
        .client_thread(fresh, client, false)
        .await
        .unwrap();
    let last = thread.messages.last().unwrap();
    assert_eq!(last.author, MessageAuthor::System);
    assert_eq!(last.body, CLOSED_TEXT);
    assert_eq!(thread.ticket.status, TicketStatus::Closed);

    let logged = audits(services).await;
    assert_eq!(logged.len(), 2, "{logged:?}");
    assert_eq!(logged[0]["notified"], false);
    assert_eq!(logged[0]["tickets"], serde_json::json!([old.0]));
    assert_eq!(logged[1]["notified"], true);
    assert_eq!(logged[1]["tickets"], serde_json::json!([fresh.0]));
    assert_eq!(logged[1]["days"], 3);

    assert_eq!(
        services.support().auto_close().await.unwrap(),
        AutoClosed::default()
    );
    services
        .support()
        .reopen(fresh, Actor::Admin(admin))
        .await
        .unwrap();
    env.clock.set(Utc::now() + Duration::days(30));
    assert_eq!(
        services.support().auto_close().await.unwrap(),
        AutoClosed::default(),
        "открытое заново после автозакрытия само не закрывается"
    );
    assert_eq!(status(services, fresh).await, TicketStatus::Open);

    env.clock.set(Utc::now());
    let later = answered(services, admin, client, "Ещё вопрос").await;
    auto_close(services, admin, 0, None).await.unwrap();
    env.clock.set(Utc::now() + Duration::days(30));
    assert_eq!(
        services.support().auto_close().await.unwrap(),
        AutoClosed::default()
    );
    assert_eq!(status(services, later).await, TicketStatus::Open);
    env.db.cleanup().await;
}

#[tokio::test]
async fn срок_и_текст_автозакрытия_проверяются_при_сохранении() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    let first = Utc::now();
    env.clock.set(first);
    assert_eq!(
        code(auto_close(services, admin, 366, None).await),
        "settings.invalid_field"
    );
    let long = "я".repeat(1_001);
    assert_eq!(
        code(auto_close(services, admin, 3, Some(&long)).await),
        "settings.invalid_field"
    );
    let saved = auto_close(services, admin, 3, Some(AUTO_CLOSE_TEXT))
        .await
        .unwrap();
    assert_eq!(saved.text, None);
    assert_eq!(saved.since, Some(first));

    env.clock.set(first + Duration::hours(2));
    let renamed = auto_close(services, admin, 3, Some("  Закрыли после {days}  "))
        .await
        .unwrap();
    assert_eq!(renamed.text.as_deref(), Some("Закрыли после {days}"));
    assert_eq!(
        renamed.since,
        Some(first),
        "смена текста не сдвигает начало"
    );
    assert_eq!(renamed.message(), "Закрыли после 3\u{a0}дня");

    let longer = auto_close(services, admin, 5, Some("Закрыли после {days}"))
        .await
        .unwrap();
    assert_eq!(longer.since, Some(first + Duration::hours(2)));
    let off = auto_close(services, admin, 0, None).await.unwrap();
    assert_eq!(off, AutoClose::default());

    let mut conn = services.store().conn().await.unwrap();
    let changes: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'settings.core' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(changes.len(), 4, "{changes:?}");
    assert_eq!(changes[0]["support_auto_close"], 3);
    assert_eq!(changes[1]["support_auto_close_text"], true);
    assert!(changes[1].get("support_auto_close").is_none());
    assert_eq!(changes[3]["support_auto_close"], 0);
    drop(conn);
    env.db.cleanup().await;
}
