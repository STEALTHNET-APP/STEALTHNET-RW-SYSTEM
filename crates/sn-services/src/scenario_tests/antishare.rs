use super::*;
use crate::alerts::{Alert, AlertsUpdate, RouteInput};
use crate::ip_book::Source;
use sn_domain::alerts::AlertKind;
use sn_domain::ids::{RemnaUserId, SubscriptionId};
use sn_modules::catalog::antishare::measures::{
    self, MeasuresInput, SETTINGS_KEY, TEMPLATE_RESUMED, TEMPLATE_SUSPENDED, TEMPLATE_WARNING,
};
use sn_modules::catalog::antishare::{
    AntishareModule, DEVICES_TASK, LIFT_TASK, NETWORKS_TASK, PAGE_PATH, PRUNE_TASK, ROUND_TASK,
    Settings,
};
use sn_remnawave::UserStatus;
use sn_remnawave::fake::{Fault, sample_device, sample_node};
use sn_remnawave::models::{ConnectionIp, HwidDevice, NodeUserIps};
use std::io::Write;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const TABLE: &str = "192.0.2.0\t192.0.2.255\t64500\tRU\tHOME-AS PJSC Rostelecom\n\
198.51.100.0\t198.51.100.255\t64501\tRU\tSECOND-AS Example Home Ltd\n\
203.0.113.0\t203.0.113.255\t64502\tRU\tTHIRD-AS Example Town Net\n";
const SHARED: &[&str] = &["192.0.2.10", "198.51.100.77", "203.0.113.200"];
const OWN_NODE: &str = "198.51.100.10";

fn node(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

struct Stand {
    env: Env,
    admin: AdminId,
    client: ClientId,
    subscription: SubscriptionId,
    user: RemnaUserId,
    book: MockServer,
}

async fn stand() -> Option<Stand> {
    let modules =
        ModuleRegistry::new(vec![Arc::new(AntishareModule::default()) as Arc<dyn Module>]).unwrap();
    let env = env_with(modules).await?;
    let book = MockServer::start().await;
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    packed.write_all(TABLE.as_bytes()).unwrap();
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(packed.finish().unwrap()))
        .mount(&book)
        .await;
    env.services.set_ip_book_source(Source {
        url: format!("{}/ip.tsv.gz", book.uri()),
        min_ranges: 3,
    });
    env.remna.set_nodes(vec![
        sample_node(node(1), "Амстердам", "NL"),
        sample_node(node(2), "Варшава", "PL"),
    ]);
    let admin = owner(&env.services).await;
    let client = telegram_client(&env.services, 7_405).await;
    let user = remna_subscription(&env, client, 41, "morozov_a").await;
    let mut conn = env.services.store().conn().await.unwrap();
    let id: i64 = sqlx::query_scalar(
        "UPDATE subscriptions SET status = 'active', hwid_limit = 1, \
             expire_at = now() + interval '90 days' WHERE remna_user_id = $1 RETURNING id",
    )
    .bind(user.0)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    drop(conn);
    Some(Stand {
        env,
        admin,
        client,
        subscription: SubscriptionId(id),
        user,
        book,
    })
}

impl Stand {
    async fn module(&self, on: bool) {
        self.env
            .services
            .settings_ops()
            .toggle_module(ModuleId::Antishare, on, self.admin)
            .await
            .unwrap();
    }

    async fn task(&self, name: &str) {
        let services = &self.env.services;
        services
            .modules()
            .get(ModuleId::Antishare)
            .run_task(&services.module_context(), name)
            .await
            .unwrap();
    }

    async fn rounds(&self, times: usize) {
        for _ in 0..times {
            self.env
                .clock
                .set(self.env.clock.now() + Duration::minutes(5));
            let seen = self.env.clock.now().to_rfc3339();
            self.env.remna.set_connections(
                node(1),
                vec![NodeUserIps {
                    user_id: self.user,
                    ips: SHARED
                        .iter()
                        .chain(&[OWN_NODE, "10.0.0.7"])
                        .map(|ip| ConnectionIp {
                            ip: (*ip).to_string(),
                            last_seen: seen.clone(),
                        })
                        .collect(),
                }],
            );
            self.task(ROUND_TASK).await;
        }
    }

    async fn alerts(&self) -> Vec<Alert> {
        self.env
            .services
            .alerts()
            .collect()
            .await
            .unwrap()
            .into_iter()
            .filter(|alert| alert.kind == AlertKind::Antishare)
            .collect()
    }

    async fn route(&self, on: bool) {
        self.env
            .services
            .alerts()
            .update(
                &AlertsUpdate {
                    routes: vec![RouteInput {
                        kind: AlertKind::Antishare,
                        on,
                        topic: None,
                    }],
                },
                self.admin,
            )
            .await
            .unwrap();
    }

    async fn measures(&self, warn: bool, drop: bool, suspend: bool) {
        let services = &self.env.services;
        let settings = Settings::from_config(&services.modules().config(ModuleId::Antishare));
        let input = MeasuresInput {
            score: 65,
            warn,
            drop,
            suspend,
            hours: 24,
            pause_hours: 24,
            spare_paying: false,
            hourly: 20,
            confirmed: true,
        };
        let mut tx = services.store().begin().await.unwrap();
        measures::change(&mut tx, &settings, &input, self.admin, self.env.clock.now())
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    fn later(&self, hours: i64) {
        self.env
            .clock
            .set(self.env.clock.now() + Duration::hours(hours));
    }

    fn status(&self) -> UserStatus {
        self.env.remna.user(self.user).unwrap().status
    }

    fn dropped(&self) -> usize {
        self.env.remna.calls_of("drop_connections").len()
    }

    async fn told(&self) -> Vec<String> {
        let mut conn = self.env.services.store().conn().await.unwrap();
        sqlx::query_scalar(
            "SELECT payload ->> 'template' FROM jobs WHERE kind = 'notify' \
                 AND (payload ->> 'client_id')::bigint = $1 ORDER BY id",
        )
        .bind(self.client.0)
        .fetch_all(conn.conn())
        .await
        .unwrap()
    }

    async fn text(&self, sql: &str) -> String {
        let mut conn = self.env.services.store().conn().await.unwrap();
        sqlx::query_scalar(sql)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn выключенный_анти_шаринг_никуда_не_ходит() {
    let Some(stand) = stand().await else { return };
    let services = &stand.env.services;
    assert!(!services.modules().is_enabled(ModuleId::Antishare));
    let before = stand.env.remna.calls().len();
    for task in [
        ROUND_TASK,
        DEVICES_TASK,
        NETWORKS_TASK,
        PRUNE_TASK,
        LIFT_TASK,
    ] {
        stand.task(task).await;
    }
    assert_eq!(stand.env.remna.calls().len(), before);
    assert!(stand.book.received_requests().await.unwrap().is_empty());
    assert!(!services.alerts().kinds().contains(&AlertKind::Antishare));
    let view = services.alerts().view().await.unwrap();
    assert!(view.kinds.iter().all(|k| k.kind != AlertKind::Antishare));
    stand.env.db.cleanup().await;
}

#[tokio::test]
async fn подозрение_доходит_от_нод_до_группы_без_адресов() {
    let Some(stand) = stand().await else { return };
    let services = &stand.env.services;
    stand.module(true).await;
    stand.task(NETWORKS_TASK).await;
    assert_eq!(stand.book.received_requests().await.unwrap().len(), 1);
    assert!(services.ip_book().state().await.unwrap().ready);
    assert!(services.alerts().kinds().contains(&AlertKind::Antishare));
    let view = services.alerts().view().await.unwrap();
    let kind = view
        .kinds
        .iter()
        .find(|k| k.kind == AlertKind::Antishare)
        .unwrap();
    assert!(!kind.on);
    assert_eq!(kind.topic.as_deref(), Some("Анти-шаринг"));

    stand.rounds(3).await;
    assert!(stand.alerts().await.is_empty());
    stand.route(true).await;
    assert!(stand.alerts().await.is_empty());

    let case = "SELECT reasons::text FROM antishare_cases";
    let reasons = stand.text(case).await;
    assert!(reasons.contains("3 сети одновременно"), "{reasons}");

    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query("UPDATE antishare_cases SET notice_at = $1")
            .bind(stand.env.clock.now())
            .execute(conn.conn())
            .await
            .unwrap();
        sqlx::query(
            "UPDATE client_identities SET meta = meta || '{\"first_name\": \"<b>Артём</b>\"}' \
             WHERE client_id = $1",
        )
        .bind(stand.client.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let alerts = stand.alerts().await;
    assert_eq!(alerts.len(), 1);
    assert_eq!(
        alerts[0].html,
        "<b>Похоже, подпиской пользуются посторонние</b>\n\
         Клиент: &lt;b&gt;Артём&lt;/b&gt; (@morozov_a)\n\
         Причина: 3 сети одновременно, а устройство в тарифе одно\n\
         Балл: 65 из 100"
    );
    assert_eq!(
        alerts[0].path,
        format!("/admin/clients/antishare/{}", stand.subscription.0)
    );
    assert!(stand.alerts().await.is_empty());

    let hidden = |text: &str| {
        ["192.0.2.", "198.51.100.", "203.0.113.", "10.0.0.7"]
            .iter()
            .all(|part| !text.contains(part))
    };
    for table in [
        "audit_log",
        "domain_events",
        "jobs",
        "antishare_cases",
        "antishare_episodes",
        "antishare_watch",
        "antishare_state",
        "bot_state",
    ] {
        let sql = format!("SELECT COALESCE(string_agg(t::text, ' '), '') FROM {table} t");
        let text = stand.text(&sql).await;
        assert!(hidden(&text), "{table}: {text}");
    }
    assert_eq!(
        stand
            .text("SELECT string_agg(host(ip), ' ' ORDER BY ip) FROM client_ips")
            .await,
        SHARED.join(" ")
    );

    stand.module(false).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query("UPDATE antishare_cases SET notice_at = $1")
            .bind(stand.env.clock.now())
            .execute(conn.conn())
            .await
            .unwrap();
    }
    assert!(!services.alerts().kinds().contains(&AlertKind::Antishare));
    assert!(stand.alerts().await.is_empty());
    stand.env.db.cleanup().await;
}

#[tokio::test]
async fn меры_идут_по_очереди_и_доступ_возвращается_сам() {
    let Some(stand) = stand().await else { return };
    stand.module(true).await;
    stand.task(NETWORKS_TASK).await;
    stand.rounds(4).await;
    assert!(stand.told().await.is_empty());
    assert_eq!((stand.status(), stand.dropped()), (UserStatus::Active, 0));

    stand.measures(true, true, true).await;
    stand.rounds(1).await;
    assert_eq!(stand.told().await, [TEMPLATE_WARNING]);
    assert_eq!((stand.status(), stand.dropped()), (UserStatus::Active, 0));

    stand.later(24);
    stand.rounds(4).await;
    assert_eq!((stand.status(), stand.dropped()), (UserStatus::Active, 1));
    stand.later(24);
    stand.rounds(4).await;
    assert_eq!(stand.status(), UserStatus::Disabled);
    assert_eq!(stand.told().await, [TEMPLATE_WARNING, TEMPLATE_SUSPENDED]);

    stand.later(23);
    stand.task(LIFT_TASK).await;
    assert_eq!(stand.status(), UserStatus::Disabled);
    stand.later(1);
    stand.task(LIFT_TASK).await;
    assert_eq!(stand.status(), UserStatus::Active);
    assert_eq!(
        stand.told().await,
        [TEMPLATE_WARNING, TEMPLATE_SUSPENDED, TEMPLATE_RESUMED]
    );
    let journal = "SELECT string_agg(action || ' ' || actor_kind, ', ' ORDER BY id) FROM audit_log \
         WHERE action LIKE 'subscription.%'";
    assert_eq!(
        stand.text(journal).await,
        "subscription.drop_connections system, subscription.sharing_off system, \
         subscription.sharing_on system"
    );
    stand.env.db.cleanup().await;
}

#[tokio::test]
async fn группа_узнаёт_что_панель_сделала_с_подпиской() {
    let Some(stand) = stand().await else { return };
    stand.module(true).await;
    stand.task(NETWORKS_TASK).await;
    stand.route(true).await;
    stand.measures(false, false, true).await;
    stand.rounds(3).await;
    assert_eq!(stand.status(), UserStatus::Disabled);
    let alerts = stand.alerts().await;
    assert_eq!(alerts.len(), 1);
    let lines: Vec<&str> = alerts[0].html.lines().collect();
    assert_eq!(lines[0], "<b>Похоже, подпиской пользуются посторонние</b>");
    assert_eq!(lines[3], "Балл: 65 из 100");
    assert!(
        lines[4].starts_with("Панель выключила подписку до "),
        "{}",
        lines[4]
    );
    assert!(stand.alerts().await.is_empty());

    let stop = async |told: bool| {
        let mut conn = stand.env.services.store().conn().await.unwrap();
        sqlx::query("UPDATE settings SET value = value || $2 WHERE key = $1")
            .bind(SETTINGS_KEY)
            .bind(serde_json::json!({ "halted": { "at": stand.env.clock.now(), "told": told } }))
            .execute(conn.conn())
            .await
            .unwrap();
    };
    stop(false).await;
    let alerts = stand.alerts().await;
    assert_eq!(alerts.len(), 1);
    assert_eq!(
        alerts[0].html,
        "<b>Анти-шаринг: меры на паузе</b>\n\
         За час набралось больше 20 новых нарушителей, и панель остановилась. \
         Проверьте список и нажмите «Продолжить»"
    );
    assert_eq!(alerts[0].path, PAGE_PATH);
    assert!(stand.alerts().await.is_empty());
    stand.route(false).await;
    stop(false).await;
    assert!(stand.alerts().await.is_empty());
    stand.route(true).await;
    assert!(
        stand.alerts().await.is_empty(),
        "о паузе до включения уведомлений группа не узнаёт"
    );
    stand.env.db.cleanup().await;
}

#[tokio::test]
async fn выключенный_модуль_возвращает_подписку_молча() {
    let Some(stand) = stand().await else { return };
    stand.module(true).await;
    stand.task(NETWORKS_TASK).await;
    stand.measures(false, false, true).await;
    stand.rounds(3).await;
    assert_eq!(stand.status(), UserStatus::Disabled);
    stand.module(false).await;
    stand.task(LIFT_TASK).await;
    assert_eq!(stand.status(), UserStatus::Active);
    assert_eq!(stand.told().await, [TEMPLATE_SUSPENDED]);
    stand.module(true).await;
    stand.later(48);
    stand.rounds(4).await;
    assert_eq!(
        stand.status(),
        UserStatus::Active,
        "после повторного включения модуля меры выключены"
    );
    stand.env.db.cleanup().await;
}

#[tokio::test]
async fn сбой_remnawave_виден_оператору_и_не_повторяется_до_срока() {
    let Some(stand) = stand().await else { return };
    stand.module(true).await;
    stand.env.remna.fail_on("nodes", Fault::ServerError);
    stand.task(ROUND_TASK).await;
    let problem = "SELECT COALESCE(problem, '') FROM antishare_state";
    assert!(!stand.text(problem).await.is_empty());
    let calls = stand.env.remna.calls().len();
    for _ in 0..4 {
        stand
            .env
            .clock
            .set(stand.env.clock.now() + Duration::minutes(1));
        stand.task(ROUND_TASK).await;
    }
    assert_eq!(stand.env.remna.calls().len(), calls);
    stand
        .env
        .clock
        .set(stand.env.clock.now() + Duration::minutes(1));
    stand.task(ROUND_TASK).await;
    assert!(stand.env.remna.calls().len() > calls);
    assert!(stand.text(problem).await.is_empty());

    stand.env.remna.forget_connections_method();
    stand.rounds(1).await;
    let text = stand.text(problem).await;
    assert!(text.contains("3.4"), "{text}");
    stand.env.db.cleanup().await;
}

#[tokio::test]
async fn устройства_и_сброс_подключений_идут_через_remnawave() {
    let Some(stand) = stand().await else { return };
    let services = &stand.env.services;
    stand.module(true).await;
    let other = telegram_client(services, 7_406).await;
    let second = remna_subscription(&stand.env, other, 42, "second").await;
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query("UPDATE subscriptions SET status = 'active', hwid_limit = 1")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let scores = "SELECT COALESCE(string_agg(score::text, ' '), '') FROM antishare_cases";
    let at = stand.env.clock.now();
    for user in [stand.user, second] {
        stand
            .env
            .remna
            .add_device(sample_device(user, "shared-device-0001", at));
    }
    stand.task(NETWORKS_TASK).await;
    stand.task(DEVICES_TASK).await;
    assert_eq!(stand.text(scores).await, "", "одного HWID мало");
    for user in [stand.user, second] {
        stand.env.remna.add_device(HwidDevice {
            request_ip: Some("192.0.2.10".into()),
            ..sample_device(user, "shared-device-0002", at)
        });
    }
    stand.later(6);
    stand.task(DEVICES_TASK).await;
    assert_eq!(stand.text(scores).await, "40 40");
    let stored = stand
        .text(
            "SELECT (SELECT string_agg(d::text, ' ') FROM antishare_devices d) \
                 || (SELECT string_agg(c::text, ' ') FROM antishare_cases c) \
                 || (SELECT string_agg(e::text, ' ') FROM antishare_episodes e)",
        )
        .await;
    assert!(stored.contains("shar…0002"), "{stored}");
    for hidden in ["shared-device", "192.0.2.10"] {
        assert!(!stored.contains(hidden), "{stored}");
    }

    let core = services.module_context().core;
    core.drop_connections(stand.subscription, Some(stand.admin))
        .await
        .unwrap();
    assert_eq!(stand.env.remna.calls_of("drop_connections").len(), 1);
    let journal = stand
        .text("SELECT string_agg(action, ' ') FROM audit_log")
        .await;
    assert!(
        journal.contains("subscription.drop_connections"),
        "{journal}"
    );
    stand
        .env
        .remna
        .fail_on("drop_connections", Fault::Unauthorized);
    assert!(
        core.drop_connections(stand.subscription, Some(stand.admin))
            .await
            .is_err()
    );
    assert!(
        core.message_client(stand.client, "Проверьте доступ", stand.admin)
            .await
            .is_err()
    );
    stand.env.db.cleanup().await;
}
