use super::tests::{ADMIN, Env, env};
use super::*;
use chrono::Utc;
use sn_domain::ids::ClientId;
use sn_remnawave::fake::{Fault, sample_device, sample_user};

async fn several(env: &Env, client: ClientId, first: i64, count: i64) -> Vec<Subscription> {
    let mut out = Vec::new();
    for n in 0..count {
        let id = first + n;
        let user = sample_user(id, &format!("user_{id}"));
        env.fake
            .add_device(sample_device(user.id, &format!("hwid-{id}"), Utc::now()));
        out.push(env.linked(client, user).await);
    }
    out
}

async fn targets(env: &Env, client: ClientId) -> Vec<LinkTarget> {
    env.services
        .subscriptions()
        .links_for_reissue(client)
        .await
        .unwrap()
        .into_iter()
        .filter_map(|row| {
            Some(LinkTarget {
                id: row.id,
                current: row.current?,
            })
        })
        .collect()
}

async fn go(env: &Env, client: ClientId, targets: &[LinkTarget], notify: bool) -> Vec<LinkOutcome> {
    env.services
        .subscriptions()
        .reissue_links(client, targets, notify, ADMIN)
        .await
        .unwrap()
}

fn statuses(outcome: &[LinkOutcome]) -> Vec<LinkStatus> {
    outcome.iter().map(|row| row.status).collect()
}

async fn sent(env: &Env) -> Vec<(i64, String)> {
    let mut conn = env.db.store.conn().await.unwrap();
    sqlx::query_as(
        "SELECT (payload -> 'params' ->> 'subscription_id')::bigint, payload -> 'params' ->> 'url' \
         FROM jobs WHERE payload ->> 'template' = 'subscription_link' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

#[tokio::test]
async fn ссылки_меняются_у_всех_подписок_а_повтор_ничего_не_меняет() {
    let Some(env) = env().await else { return };
    let client = env.client().await;
    let subs = several(&env, client.id, 501, 3).await;
    let stranger = env.client().await;
    let other = several(&env, stranger.id, 601, 1).await;
    let asked = targets(&env, client.id).await;
    assert_eq!(
        asked.iter().map(|t| t.id).collect::<Vec<_>>(),
        subs.iter().map(|s| s.id).collect::<Vec<_>>()
    );

    let outcome = go(&env, client.id, &asked, false).await;
    assert_eq!(statuses(&outcome), vec![LinkStatus::Changed; 3]);
    for (row, target) in outcome.iter().zip(&asked) {
        let fresh = env.subscription(row.id).await.remna.unwrap().short_uuid;
        assert_ne!(fresh.as_deref(), Some(target.current.as_str()));
        assert!(row.url.as_deref().unwrap().contains(&fresh.unwrap()));
        assert_eq!(env.audit("subscription", row.id.0).await.len(), 1);
    }
    assert!(sent(&env).await.is_empty(), "без галочки клиенту не пишем");
    assert_eq!(
        env.subscription(other[0].id).await.remna,
        other[0].remna,
        "чужая подписка не тронута"
    );

    let revoked = env.fake.calls_of("revoke_user").len();
    let again = go(&env, client.id, &asked, true).await;
    assert_eq!(statuses(&again), vec![LinkStatus::Already; 3]);
    assert_eq!(
        again.iter().map(|row| &row.url).collect::<Vec<_>>(),
        outcome.iter().map(|row| &row.url).collect::<Vec<_>>()
    );
    assert_eq!(env.fake.calls_of("revoke_user").len(), revoked);
    assert!(sent(&env).await.is_empty());
    env.finish().await;
}

#[tokio::test]
async fn remnawave_замолчала_посередине_повторяем_только_оставшиеся() {
    let Some(env) = env().await else { return };
    let client = env.client().await;
    let subs = several(&env, client.id, 511, 4).await;
    let asked = targets(&env, client.id).await;
    env.fake.fail_after("revoke_user", 1, Fault::Timeout);

    let outcome = go(&env, client.id, &asked, true).await;
    assert_eq!(
        statuses(&outcome),
        vec![
            LinkStatus::Changed,
            LinkStatus::Failed,
            LinkStatus::Skipped,
            LinkStatus::Skipped
        ]
    );
    assert!(
        outcome[2]
            .problem
            .as_deref()
            .unwrap()
            .starts_with("не меняли")
    );
    assert_eq!(env.fake.calls_of("revoke_user").len(), 2);
    assert_eq!(
        sent(&env).await,
        vec![(subs[0].id.0, outcome[0].url.clone().unwrap())]
    );
    for sub in &subs[1..4] {
        assert_eq!(env.subscription(sub.id).await.remna, sub.remna);
    }

    let rest: Vec<LinkTarget> = asked[1..].to_vec();
    let again = go(&env, client.id, &rest, true).await;
    assert_eq!(statuses(&again), vec![LinkStatus::Changed; 3]);
    assert_eq!(sent(&env).await.len(), 4);
    env.finish().await;
}

#[tokio::test]
async fn ответ_потерялся_но_ссылка_сменилась() {
    let Some(env) = env().await else { return };
    let client = env.client().await;
    several(&env, client.id, 521, 2).await;
    let asked = targets(&env, client.id).await;
    env.fake.fail_on("revoke_user", Fault::TimeoutAfterApply);
    let outcome = go(&env, client.id, &asked, false).await;
    assert_eq!(statuses(&outcome), vec![LinkStatus::Changed; 2]);
    env.finish().await;
}

#[tokio::test]
async fn устройства_не_отключились_ссылка_всё_равно_новая() {
    let Some(env) = env().await else { return };
    let client = env.client().await;
    let subs = several(&env, client.id, 531, 2).await;
    let asked = targets(&env, client.id).await;
    env.fake
        .fail_on("delete_all_user_devices", Fault::ServerError);
    let outcome = go(&env, client.id, &asked, true).await;
    assert_eq!(
        statuses(&outcome),
        vec![LinkStatus::ChangedPartly, LinkStatus::Changed]
    );
    assert!(outcome[0].problem.is_some());
    assert!(outcome[0].sent);
    assert_ne!(
        env.subscription(subs[0].id).await.remna,
        subs[0].remna,
        "новая ссылка записана"
    );
    env.finish().await;
}

#[tokio::test]
async fn список_отмечает_подписки_без_remnawave_и_чужие_не_берёт() {
    let Some(env) = env().await else { return };
    let client = env.client().await;
    let subs = several(&env, client.id, 541, 2).await;
    let stranger = env.client().await;
    let other = several(&env, stranger.id, 641, 1).await;
    env.fake.fail_on("get_user", Fault::ServerError);
    let rows = env
        .services
        .subscriptions()
        .links_for_reissue(client.id)
        .await
        .unwrap();
    assert!(rows[0].current.is_none() && rows[0].problem.is_some());
    assert_eq!(rows[1].current.as_deref(), Some("short542"));

    let foreign = [LinkTarget {
        id: other[0].id,
        current: "short641".into(),
    }];
    let ops = env.services.subscriptions();
    let err = ops
        .reissue_links(client.id, &foreign, false, ADMIN)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "subscription.ended");
    let own = [LinkTarget {
        id: subs[0].id,
        current: "short541".into(),
    }];
    assert!(
        ops.reissue_links(client.id, &own, false, Actor::Client(client.id))
            .await
            .is_err()
    );
    let err = ops
        .reissue_links(client.id, &[], false, ADMIN)
        .await
        .unwrap_err();
    assert_eq!(err.code(), REISSUE_LIMIT);
    assert!(env.fake.calls_of("revoke_user").is_empty());
    env.finish().await;
}
