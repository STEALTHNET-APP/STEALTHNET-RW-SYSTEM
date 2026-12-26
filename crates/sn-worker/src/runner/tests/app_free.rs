use super::*;
use chrono::Utc;
use sn_domain::module::ModuleId;
use sn_modules::ModuleConfig;
use sn_remnawave::UserStatus;

#[tokio::test]
async fn обслуживание_обновляет_бесплатный_трафик_приложения() {
    let Some(setup) = setup(vec![Arc::new(sn_modules::catalog::app_api::AppApiModule)]).await
    else {
        return;
    };
    let services = &setup.services;
    let modules = services.modules();
    modules
        .set_enabled(services.store(), ModuleId::AppApi, true, None)
        .await
        .unwrap();
    modules
        .set_config(
            services.store(),
            ModuleId::AppApi,
            ModuleConfig::from_value(
                &serde_json::json!({ "free": true, "free_squad": squad().0.to_string() }),
            ),
            None,
        )
        .await
        .unwrap();
    let worker = Worker::new(services.clone(), WorkerConfig::default());
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query(
            "INSERT INTO app_device_marks (device_hash, network_hash, trial_at, left_at) \
             VALUES ('\\x01', '\\x0a', now() - interval '25 hours', now()), \
                 ('\\x02', '\\x0a', now() - interval '23 hours', now())",
        )
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let quiet = worker.housekeeping().await.unwrap();
    assert_eq!(quiet["forgotten_networks"], 1, "{quiet}");
    assert_eq!(
        quiet["app_free"],
        serde_json::json!({ "settled": 0, "stopped": 0, "failed": 0 })
    );

    let client = client(services, 4_401).await;
    let state = services.app_api().status(client, None).await.unwrap();
    assert_eq!(state.subscription.status, "free");
    let mut user = setup.remna.users().into_iter().next().unwrap();
    user.user_traffic.used_traffic_bytes = user.traffic_limit_bytes;
    user.status = UserStatus::Limited;
    setup.remna.insert_user(user.clone());
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query(
        "UPDATE app_free_access SET entered_at = entered_at - interval '31 days', \
             period_started_at = period_started_at - interval '31 days', \
             refresh_at = refresh_at - interval '31 days' WHERE client_id = $1",
    )
    .bind(client.0)
    .execute(conn.conn())
    .await
    .unwrap();
    drop(conn);
    let report = worker.housekeeping().await.unwrap();
    assert_eq!(report["app_free"]["settled"], 1, "{report}");
    assert_eq!(report["forgotten_networks"], 0, "{report}");
    let fresh = setup.remna.user(user.id).unwrap();
    assert_eq!(fresh.status, UserStatus::Active);
    assert_eq!(fresh.user_traffic.used_traffic_bytes, 0);
    assert!(fresh.expire_at > Utc::now() + chrono::Duration::days(30));
    services.set_remna(None);
    let offline = worker.housekeeping().await.unwrap();
    assert_eq!(offline["app_free"], serde_json::Value::Null);
    setup.db.cleanup().await;
}
