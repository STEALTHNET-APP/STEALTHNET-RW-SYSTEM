use super::*;
use sn_modules::catalog::leaving::surveys::{Occasion, body::templates, store};

async fn surveys_env() -> Option<Env> {
    let env = env_with(ModuleRegistry::new(sn_modules::catalog::all()).unwrap()).await?;
    env.services
        .modules()
        .set_enabled(env.services.store(), ModuleId::Leaving, true, None)
        .await
        .unwrap();
    let body = templates().remove(0).body;
    let mut conn = env.services.store().conn().await.unwrap();
    for occasion in [Occasion::TicketClosed, Occasion::RenewalOff] {
        let id = store::create(&mut conn, "Опрос", occasion, 30, &body)
            .await
            .unwrap();
        store::enable(&mut conn, id).await.unwrap();
    }
    drop(conn);
    Some(env)
}

async fn invites(services: &Services, client: ClientId) -> i64 {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT count(*) FROM survey_invites WHERE client_id = $1")
        .bind(client.0)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn опрос_назначается_когда_обращение_закрыли_но_не_второй_раз() {
    let Some(env) = surveys_env().await else {
        return;
    };
    let services = &env.services;
    let admin = owner(services).await;
    let client = telegram_client(services, 7_198).await;
    let ticket = services
        .support()
        .open(
            client,
            &OpenTicket {
                subscription_id: None,
                channel: TicketChannel::Bot,
                subject: None,
                body: "Не подключается".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(invites(services, client).await, 0);
    services
        .support()
        .reply(
            ticket,
            &ReplyRequest {
                body: "Обновите подписку".into(),
                close: true,
            },
            Actor::Admin(admin),
        )
        .await
        .unwrap();
    assert_eq!(invites(services, client).await, 1);
    services
        .support()
        .close(ticket, Actor::Client(client))
        .await
        .unwrap();
    assert_eq!(invites(services, client).await, 1);
    env.db.cleanup().await;
}

#[tokio::test]
async fn опрос_назначается_только_если_автопродление_отключил_сам_клиент() {
    let Some(env) = surveys_env().await else {
        return;
    };
    let services = &env.services;
    let admin = owner(services).await;
    let client = telegram_client(services, 7_199).await;
    remna_subscription(&env, client, 198, "sn_survey").await;
    let id = {
        let mut conn = services.store().conn().await.unwrap();
        let id: i64 = sqlx::query_scalar("SELECT id FROM subscriptions WHERE client_id = $1")
            .bind(client.0)
            .fetch_one(conn.conn())
            .await
            .unwrap();
        sn_domain::ids::SubscriptionId(id)
    };
    let ops = services.subscriptions();
    for (actor, wanted) in [(Actor::Admin(admin), 0), (Actor::Client(client), 1)] {
        ops.set_autorenew(id, true, None, Actor::Admin(admin))
            .await
            .unwrap();
        ops.set_autorenew(id, false, None, actor).await.unwrap();
        assert_eq!(invites(services, client).await, wanted);
    }
    env.db.cleanup().await;
}
