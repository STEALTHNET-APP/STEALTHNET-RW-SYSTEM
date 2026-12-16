use super::model::{
    Action, Condition, Conditions, Facts, Field, Match, Op, RuleInput, Step, Trigger, validate,
};
use super::store::{self, MeasureKind, Rule};
use super::*;
use crate::catalog::testing::{client, order, paid_payment};
use crate::context::{
    BalanceChange, CoreApi, Lifted, ModuleContext, Notification, Restricted, TrafficRestriction,
};
use crate::registry::ModuleRegistry;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_domain::access::{AdminPrincipal, AdminRole};
use sn_domain::ids::{ClientId, PeriodId, SubscriptionId, TariffId};
use sn_domain::jobs::JobPayload;
use sn_domain::money::{Amount, Currency, Money, PayCurrency};
use sn_domain::order::{OrderKind, PurchaseIntent};
use sn_domain::pricing::{Quote, QuoteLine, QuoteLineKind};
use sn_store::Store;
use sn_store::testing::test_store;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use uuid::Uuid;

#[derive(Default)]
struct Seen {
    restrict: Vec<(i64, &'static str)>,
    lift: Vec<(i64, &'static str)>,
    notify: usize,
    jobs: usize,
}

struct Core {
    now: Mutex<DateTime<Utc>>,
    paused: AtomicBool,
    seen: Mutex<Seen>,
}

impl Core {
    fn new(now: DateTime<Utc>) -> Arc<Core> {
        Arc::new(Core {
            now: Mutex::new(now),
            paused: AtomicBool::new(false),
            seen: Mutex::new(Seen::default()),
        })
    }

    fn at(&self, now: DateTime<Utc>) {
        *self.now.lock().unwrap() = now;
    }

    fn restricts(&self) -> Vec<(i64, &'static str)> {
        self.seen.lock().unwrap().restrict.clone()
    }

    fn lifts(&self) -> Vec<(i64, &'static str)> {
        self.seen.lock().unwrap().lift.clone()
    }

    fn quiet(&self) -> bool {
        let seen = self.seen.lock().unwrap();
        seen.restrict.is_empty() && seen.lift.is_empty() && seen.notify == 0 && seen.jobs == 0
    }
}

fn kind_of(restriction: &TrafficRestriction) -> &'static str {
    match restriction {
        TrafficRestriction::Disable => "disable",
        TrafficRestriction::Squad { .. } => "squad",
    }
}

#[async_trait]
impl CoreApi for Core {
    async fn change_balance(&self, _change: BalanceChange) -> Result<Money, ModuleError> {
        Err(ModuleError::Core("модулю деньги не положены".into()))
    }

    async fn add_days(
        &self,
        _subscription_id: SubscriptionId,
        _days: u32,
        _reason: &str,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::Core("модулю дни не положены".into()))
    }

    async fn notify(
        &self,
        _client_id: ClientId,
        _notification: Notification,
    ) -> Result<(), ModuleError> {
        self.seen.lock().unwrap().notify += 1;
        Ok(())
    }

    async fn enqueue(&self, _job: JobPayload) -> Result<(), ModuleError> {
        self.seen.lock().unwrap().jobs += 1;
        Ok(())
    }

    fn now(&self) -> DateTime<Utc> {
        *self.now.lock().unwrap()
    }

    fn paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    async fn restrict_traffic(
        &self,
        subscription_id: SubscriptionId,
        restriction: &TrafficRestriction,
    ) -> Result<Restricted, ModuleError> {
        self.seen
            .lock()
            .unwrap()
            .restrict
            .push((subscription_id.0, kind_of(restriction)));
        Ok(Restricted::Applied {
            previous_squads: match restriction {
                TrafficRestriction::Squad { .. } => vec![Uuid::from_u128(7)],
                TrafficRestriction::Disable => Vec::new(),
            },
        })
    }

    async fn lift_traffic(
        &self,
        subscription_id: SubscriptionId,
        restriction: &TrafficRestriction,
    ) -> Result<Lifted, ModuleError> {
        self.seen
            .lock()
            .unwrap()
            .lift
            .push((subscription_id.0, kind_of(restriction)));
        Ok(Lifted::Restored)
    }
}

fn context(store: &Store, core: &Arc<Core>) -> ModuleContext {
    ModuleContext {
        store: store.clone(),
        core: core.clone(),
        currency: Currency::Usd,
    }
}

async fn db_now(store: &Store) -> DateTime<Utc> {
    let mut conn = store.conn().await.unwrap();
    crate::catalog::db_now(&mut conn).await.unwrap()
}

async fn switch_module(store: &Store, enabled: bool, config: serde_json::Value) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO module_states (module, enabled, config) VALUES ('automations', $1, $2) \
         ON CONFLICT (module) DO UPDATE SET enabled = EXCLUDED.enabled, config = EXCLUDED.config",
    )
    .bind(enabled)
    .bind(config)
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn subscription(store: &Store, client_id: ClientId, expire_at: DateTime<Utc>) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(
        "INSERT INTO subscriptions (client_id, kind, status, expire_at, first_connected_at, online_at, synced_at) \
         VALUES ($1, 'paid', 'active', $2, now(), now(), now()) RETURNING id",
    )
    .bind(client_id.0)
    .bind(expire_at)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

async fn count(store: &Store, sql: &str) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(sql)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn snapshot(store: &Store) -> Vec<i64> {
    let mut out = Vec::new();
    for sql in [
        "SELECT count(*) FROM automation_rules",
        "SELECT count(*) FROM automation_fires",
        "SELECT count(*) FROM automation_steps",
        "SELECT count(*) FROM automation_steps WHERE state = 'waiting'",
        "SELECT count(*) FROM automation_measures",
        "SELECT count(*) FROM automation_notices",
        "SELECT count(*) FROM audit_log",
        "SELECT count(*) FROM jobs",
        "SELECT count(*) FROM subscriptions WHERE status = 'active'",
    ] {
        out.push(count(store, sql).await);
    }
    out
}

fn step(delay_hours: u32, action: Action) -> Step {
    Step {
        delay_hours,
        action,
    }
}

fn notify() -> Action {
    Action::Notify { note: None }
}

fn expiring(steps: Vec<Step>) -> RuleInput {
    RuleInput {
        name: "Скоро закончится".into(),
        trigger: Trigger::Expiring { days: 3 },
        conditions: Conditions::default(),
        steps,
        cooldown_hours: 24,
        run_limit: 20,
        stop_if_paid: true,
        stop_if_support: true,
    }
}

async fn rule(store: &Store, input: &RuleInput, enabled: bool) -> Rule {
    let input = validate(input).unwrap();
    let mut conn = store.conn().await.unwrap();
    let created = store::insert_rule(&mut conn, &input, None, None)
        .await
        .unwrap()
        .unwrap();
    if enabled {
        store::switch_rule(&mut conn, created.id, true, None)
            .await
            .unwrap()
            .unwrap()
    } else {
        created
    }
}

async fn clients_expiring(store: &Store, now: DateTime<Utc>, n: usize) -> Vec<(ClientId, i64)> {
    let mut out = Vec::new();
    for _ in 0..n {
        let who = client(store).await;
        let sub = subscription(store, who, now + chrono::Duration::hours(60)).await;
        out.push((who, sub));
    }
    out
}

fn quote(total: Money) -> Quote {
    Quote {
        currency: total.currency,
        lines: vec![QuoteLine {
            kind: QuoteLineKind::Period {
                tariff_id: TariffId(1),
                period_id: PeriodId(1),
                days: 30,
                months: 1,
            },
            label: "Стандарт · 30 дней".into(),
            amount: total,
            stars: None,
        }],
        subtotal: total,
        discount: Money::zero(total.currency),
        total,
        stars: None,
        days: 30,
        extra_devices: 0,
    }
}

async fn pay(store: &Store, payer: ClientId) {
    let total = Money::new(500, Currency::Usd);
    let created = order(
        store,
        payer,
        OrderKind::New,
        PurchaseIntent::Subscription {
            tariff_id: TariffId(1),
            period_id: PeriodId(1),
            extra_devices: 0,
            target: None,
        },
        quote(total),
    )
    .await;
    paid_payment(
        store,
        created.id,
        payer,
        "yookassa",
        Amount::new(500, PayCurrency::Usd),
    )
    .await;
}

fn owner() -> AdminPrincipal {
    AdminPrincipal {
        admin_id: sn_domain::ids::AdminId(1),
        role: AdminRole::Owner,
        permissions: Vec::new(),
        session_id: 1,
        api_key: None,
        utm_links: None,
        utm_sums: false,
        utm_sources: None,
        module_pages: Default::default(),
    }
}

async fn add_owner(store: &Store) {
    let mut conn = store.conn().await.unwrap();
    conn.admins()
        .create(&sn_store::NewAdmin {
            email: "owner@example.com".into(),
            password_hash: "x".into(),
            role: AdminRole::Owner,
            must_change_password: false,
        })
        .await
        .unwrap();
}

fn call(method: &str, uri: &str, body: Option<serde_json::Value>) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(format!("/automations{uri}"))
        .extension(owner());
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    request
        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
        .unwrap()
}

async fn json_of(response: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn row(enabled: bool) -> sn_store::ModuleStateRow {
    sn_store::ModuleStateRow {
        module: "automations".into(),
        enabled,
        config: serde_json::json!({}),
        updated_at: Utc::now(),
    }
}

#[test]
fn модуль_выключен_по_умолчанию_и_без_фоновых_задач() {
    let registry = ModuleRegistry::new(crate::catalog::all()).unwrap();
    assert!(!ModuleId::Automations.info().enabled_by_default);
    assert!(!registry.is_enabled(ModuleId::Automations));
    assert!(
        registry
            .enabled()
            .iter()
            .all(|m| m.id() != ModuleId::Automations)
    );
    assert!(!registry.recipients().contains(&ModuleId::Automations));
    assert!(
        registry
            .menu()
            .iter()
            .all(|item| item.module != ModuleId::Automations)
    );
    let module = registry.get(ModuleId::Automations);
    assert!(module.cleanup_tasks().is_empty());
    assert_eq!(
        module.tasks().iter().map(|t| t.name).collect::<Vec<_>>(),
        [SCAN_TASK, TICK_TASK]
    );
    registry.apply_rows(&[row(true)]);
    assert!(
        registry
            .enabled()
            .iter()
            .any(|m| m.id() == ModuleId::Automations)
    );
}

#[test]
fn настройки_тихих_часов_и_списка_проверяются() {
    let parse = |value: serde_json::Value| Settings::parse(&ModuleConfig::from_value(&value));
    let ok = parse(serde_json::json!({
        "quiet_from": 23, "quiet_to": "8", "skip": "12, 15\n№20 #21"
    }))
    .unwrap();
    assert_eq!(ok.quiet, Some((23, 8)));
    assert_eq!(ok.skip, HashSet::from([12, 15, 20, 21]));
    assert_eq!(parse(serde_json::json!({})).unwrap(), Settings::default());
    for bad in [
        serde_json::json!({ "quiet_from": 24, "quiet_to": 8 }),
        serde_json::json!({ "quiet_from": 8, "quiet_to": 8 }),
        serde_json::json!({ "quiet_from": 8 }),
        serde_json::json!({ "skip": "12, клиент" }),
        serde_json::json!({ "skip": "-5" }),
    ] {
        assert!(parse(bad.clone()).is_err(), "{bad}");
    }
    let lenient = Settings::lenient(&ModuleConfig::from_value(
        &serde_json::json!({ "quiet_from": 99, "skip": "7, x 9" }),
    ));
    assert_eq!(lenient.quiet, None);
    assert_eq!(lenient.skip, HashSet::from([7, 9]));
}

#[test]
fn тихие_часы_считаются_по_часам_панели() {
    let settings = Settings {
        quiet: Some((23, 8)),
        skip: HashSet::new(),
    };
    let at = |h: u32, m: u32| Utc.with_ymd_and_hms(2026, 12, 9, h, m, 0).unwrap();
    assert_eq!(
        settings.quiet_until(at(21, 30), 180),
        Some(Utc.with_ymd_and_hms(2026, 12, 10, 5, 0, 0).unwrap())
    );
    assert_eq!(settings.quiet_until(at(2, 0), 180), Some(at(5, 0)));
    assert_eq!(settings.quiet_until(at(5, 0), 180), None);
    assert_eq!(settings.quiet_until(at(19, 59), 180), None);
    let day = Settings {
        quiet: Some((13, 15)),
        skip: HashSet::new(),
    };
    assert_eq!(day.quiet_until(at(13, 10), 0), Some(at(15, 0)));
    assert_eq!(day.quiet_until(at(15, 0), 0), None);
    assert_eq!(Settings::default().quiet_until(at(3, 0), 0), None);
}

#[test]
fn правило_проверяется_перед_сохранением() {
    assert!(validate(&expiring(vec![step(0, notify())])).is_ok());
    let squad = Action::Squad {
        squad: Uuid::from_u128(5),
        squad_name: Some("Резерв".into()),
    };
    for bad in [
        expiring(Vec::new()),
        expiring(vec![step(0, notify()); 6]),
        expiring(vec![step(24, notify()), step(2, notify())]),
        expiring(vec![step(0, Action::Disable), step(24, Action::Enable)]),
        expiring(vec![step(0, squad.clone()), step(24, Action::Unsquad)]),
        expiring(vec![step(
            0,
            Action::Squad {
                squad: Uuid::nil(),
                squad_name: None,
            },
        )]),
        expiring(vec![step(721, notify())]),
        RuleInput {
            trigger: Trigger::ClientRegistered,
            ..expiring(vec![step(0, Action::Disable)])
        },
        RuleInput {
            conditions: Conditions {
                mode: Match::All,
                items: vec![Condition {
                    field: Field::Amount,
                    op: Op::Gt,
                    value: serde_json::json!(0),
                }],
            },
            ..expiring(vec![step(0, notify())])
        },
        RuleInput {
            name: "  ".into(),
            ..expiring(vec![step(0, notify())])
        },
        RuleInput {
            run_limit: 0,
            ..expiring(vec![step(0, notify())])
        },
    ] {
        assert!(validate(&bad).is_err(), "{bad:?}");
    }
    assert!(validate(&expiring(vec![step(0, squad), step(48, notify())])).is_ok());
}

#[test]
fn шаблоны_проходят_проверку() {
    for template in model::TEMPLATES {
        let input = (template.input)();
        assert!(validate(&input).is_ok(), "{}", template.key);
        assert_eq!(
            model::template(template.key).map(|t| t.key),
            Some(template.key)
        );
    }
}

#[test]
fn условия_все_и_любое() {
    let facts = Facts {
        paid_count: 2,
        paid_total: 1500,
        locale: "ru".into(),
        ..Facts::default()
    };
    let paid = Condition {
        field: Field::PaidCount,
        op: Op::Ge,
        value: serde_json::json!(3),
    };
    let rich = Condition {
        field: Field::PaidTotal,
        op: Op::Ge,
        value: serde_json::json!(15),
    };
    let all = Conditions {
        mode: Match::All,
        items: vec![paid.clone(), rich.clone()],
    };
    let any = Conditions {
        mode: Match::Any,
        items: vec![paid, rich],
    };
    assert!(!facts.check(&all));
    assert!(facts.check(&any));
    assert!(facts.check(&Conditions::default()));
}

#[test]
fn сумма_в_описании_условий_без_лишних_нулей() {
    let mut input = expiring(vec![step(0, notify())]);
    input.trigger = Trigger::PaymentPaid;
    input.conditions = Conditions {
        mode: Match::Any,
        items: vec![
            Condition {
                field: Field::Amount,
                op: Op::Gt,
                value: serde_json::json!(0.0),
            },
            Condition {
                field: Field::PaidTotal,
                op: Op::Ge,
                value: serde_json::json!(49.9),
            },
        ],
    };
    assert_eq!(
        input.describe_conditions(&|_| None),
        "Сумма платежа > 0 или Сумма оплат ≥ 49,90"
    );
}

#[tokio::test]
async fn выключенный_модуль_ничего_не_запускает() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let now = db_now(store).await;
    let core = Core::new(now);
    let ctx = context(store, &core);
    let people = clients_expiring(store, now, 2).await;
    rule(store, &expiring(vec![step(0, Action::Disable)]), true).await;
    let mut paid = expiring(vec![step(0, notify())]);
    paid.trigger = Trigger::TicketOpened;
    rule(store, &paid, true).await;
    let before = snapshot(store).await;
    for enabled in [None, Some(false)] {
        if let Some(enabled) = enabled {
            switch_module(store, enabled, serde_json::json!({})).await;
        }
        assert_eq!(scan(&ctx).await.unwrap(), ScanReport::default());
        assert_eq!(tick(&ctx).await.unwrap(), TickReport::default());
        on_event(
            &ctx,
            &DomainEvent::TicketOpened {
                ticket_id: sn_domain::ids::TicketId(1),
                client_id: people[0].0,
            },
        )
        .await
        .unwrap();
        on_event(
            &ctx,
            &DomainEvent::SubscriptionStatusChanged {
                subscription_id: SubscriptionId(people[1].1),
                client_id: people[1].0,
                from: Some(sn_domain::subscription::SubscriptionStatus::Active),
                to: sn_domain::subscription::SubscriptionStatus::Disabled,
            },
        )
        .await
        .unwrap();
    }
    let after = snapshot(store).await;
    assert_eq!(before[1..], after[1..]);
    assert!(core.quiet());
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    registry.load(store).await.unwrap();
    assert!(!registry.is_enabled(ModuleId::Automations));
    let router = registry.admin_router(ctx.clone());
    let closed = router
        .clone()
        .oneshot(call("GET", "/rules", None))
        .await
        .unwrap();
    assert_eq!(closed.status(), StatusCode::NOT_FOUND);
    assert_eq!(json_of(closed).await["error"]["code"], "module.disabled");
    let release = router
        .clone()
        .oneshot(call("GET", "/release", None))
        .await
        .unwrap();
    assert_eq!(release.status(), StatusCode::OK);
    assert_eq!(json_of(release).await["measures"], 0);
    assert!(matches!(
        registry
            .deliver(
                &ctx,
                ModuleId::Automations,
                &DomainEvent::TicketOpened {
                    ticket_id: sn_domain::ids::TicketId(1),
                    client_id: people[0].0,
                },
            )
            .await,
        Err(ModuleError::Disabled(ModuleId::Automations))
    ));
    db.cleanup().await;
}

#[tokio::test]
async fn пробный_прогон_ничего_не_меняет() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let now = db_now(store).await;
    let core = Core::new(now);
    let ctx = context(store, &core);
    switch_module(store, true, serde_json::json!({})).await;
    let people = clients_expiring(store, now, 3).await;
    let later = client(store).await;
    subscription(store, later, now + chrono::Duration::days(20)).await;
    let draft = expiring(vec![step(0, Action::Disable), step(24, notify())]);
    let saved = rule(store, &draft, true).await;
    let before = snapshot(store).await;
    let dry = dry_run(&ctx, &validate(&draft).unwrap(), Some(saved.id))
        .await
        .unwrap();
    assert_eq!(dry.matched, 3);
    assert_eq!(dry.sample.len(), 3);
    assert!(!dry.would_pause);
    let mut seen: Vec<i64> = dry.sample.iter().map(|h| h.client_id).collect();
    seen.sort_unstable();
    let mut expected: Vec<i64> = people.iter().map(|(c, _)| c.0).collect();
    expected.sort_unstable();
    assert_eq!(seen, expected);
    let small = RuleInput {
        run_limit: 2,
        ..draft.clone()
    };
    let over = dry_run(&ctx, &validate(&small).unwrap(), None)
        .await
        .unwrap();
    assert_eq!(over.matched, 3);
    let skip = format!("{}", people[0].0.0);
    switch_module(store, true, serde_json::json!({ "skip": skip })).await;
    let skipped = dry_run(&ctx, &validate(&draft).unwrap(), None)
        .await
        .unwrap();
    assert_eq!(skipped.matched, 2);
    assert_eq!(skipped.skipped.len(), 1);
    switch_module(store, true, serde_json::json!({})).await;
    let mut after = snapshot(store).await;
    after[6] = before[6];
    assert_eq!(before, after);
    assert!(core.quiet());
    db.cleanup().await;
}

#[tokio::test]
async fn цепочка_снимается_если_клиент_оплатил() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let now = db_now(store).await;
    let core = Core::new(now);
    let ctx = context(store, &core);
    switch_module(store, true, serde_json::json!({})).await;
    let people = clients_expiring(store, now, 2).await;
    let saved = rule(
        store,
        &expiring(vec![step(0, notify()), step(24, Action::Disable)]),
        true,
    )
    .await;
    let report = scan(&ctx).await.unwrap();
    assert_eq!(report.fired, 2);
    assert_eq!(tick(&ctx).await.unwrap().done, 2);
    assert_eq!(
        count(
            store,
            "SELECT count(*) FROM automation_notices WHERE kind = 'step'"
        )
        .await,
        2
    );
    assert_eq!(scan(&ctx).await.unwrap().fired, 0);
    pay(store, people[0].0).await;
    core.at(now + chrono::Duration::hours(25));
    let report = tick(&ctx).await.unwrap();
    assert_eq!(report.canceled, 1);
    assert_eq!(report.done, 1);
    assert_eq!(core.restricts(), [(people[1].1, "disable")]);
    let mut conn = store.conn().await.unwrap();
    let note: Option<String> = sqlx::query_scalar(
        "SELECT st.note FROM automation_steps st JOIN automation_fires f ON f.id = st.fire_id \
         WHERE f.client_id = $1 AND st.position = 2",
    )
    .bind(people[0].0.0)
    .fetch_one(sn_store::Db::conn(&mut conn))
    .await
    .unwrap();
    assert_eq!(note.as_deref(), Some("клиент оплатил"));
    let measures = store::active_measures(&mut conn, 10).await.unwrap();
    assert_eq!(measures.len(), 1);
    assert_eq!(measures[0].subscription_id, people[1].1);
    assert_eq!(measures[0].rule_id, Some(saved.id));
    db.cleanup().await;
}

#[tokio::test]
async fn предел_срабатываний_за_прогон_соблюдается() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let now = db_now(store).await;
    let core = Core::new(now);
    let ctx = context(store, &core);
    switch_module(store, true, serde_json::json!({})).await;
    clients_expiring(store, now, 3).await;
    let harsh = rule(
        store,
        &RuleInput {
            run_limit: 2,
            ..expiring(vec![step(0, Action::Disable)])
        },
        true,
    )
    .await;
    let soft = rule(
        store,
        &RuleInput {
            run_limit: 2,
            name: "Только уведомить".into(),
            ..expiring(vec![step(0, notify())])
        },
        true,
    )
    .await;
    let report = scan(&ctx).await.unwrap();
    assert_eq!(report.paused, 1);
    assert_eq!(report.fired, 2);
    let fires = |id: i64| {
        let sql = format!("SELECT count(*) FROM automation_fires WHERE rule_id = {id}");
        async move { count(store, &sql).await }
    };
    assert_eq!(fires(harsh.id).await, 0);
    assert_eq!(fires(soft.id).await, 2);
    let mut conn = store.conn().await.unwrap();
    let paused = store::rule(&mut conn, harsh.id).await.unwrap().unwrap();
    assert!(paused.enabled && paused.paused_at.is_some());
    assert!(!paused.active());
    drop(conn);
    assert_eq!(
        count(
            store,
            "SELECT count(*) FROM automation_notices WHERE kind = 'paused'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            store,
            "SELECT count(*) FROM audit_log WHERE action = 'automation.rule_paused'"
        )
        .await,
        1
    );
    let report = scan(&ctx).await.unwrap();
    assert_eq!((report.fired, report.paused), (1, 0));
    assert_eq!(fires(soft.id).await, 3);
    assert_eq!(scan(&ctx).await.unwrap().fired, 0);
    tick(&ctx).await.unwrap();
    assert!(core.restricts().is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn шаг_снятия_меры_не_отменяется_выключением_правила() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let now = db_now(store).await;
    let core = Core::new(now);
    let ctx = context(store, &core);
    switch_module(store, true, serde_json::json!({})).await;
    let people = clients_expiring(store, now, 1).await;
    rule(
        store,
        &expiring(vec![step(
            0,
            Action::Squad {
                squad: Uuid::from_u128(42),
                squad_name: Some("Резерв".into()),
            },
        )]),
        true,
    )
    .await;
    let back = rule(
        store,
        &RuleInput {
            name: "Вернуть через двое суток".into(),
            ..expiring(vec![step(0, notify()), step(48, Action::Unsquad)])
        },
        true,
    )
    .await;
    assert_eq!(scan(&ctx).await.unwrap().fired, 2);
    assert_eq!(tick(&ctx).await.unwrap().done, 2);
    assert_eq!(core.restricts(), [(people[0].1, "squad")]);
    let mut conn = store.conn().await.unwrap();
    store::switch_rule(&mut conn, back.id, false, None)
        .await
        .unwrap();
    let canceled = store::cancel_rule_steps(&mut conn, back.id, "правило выключили", now)
        .await
        .unwrap();
    assert_eq!(canceled, 0);
    drop(conn);
    core.at(now + chrono::Duration::hours(49));
    let report = tick(&ctx).await.unwrap();
    assert_eq!(report.done, 1);
    assert_eq!(core.lifts(), [(people[0].1, "squad")]);
    let mut conn = store.conn().await.unwrap();
    assert!(
        store::active_measure(&mut conn, people[0].1, MeasureKind::Squad)
            .await
            .unwrap()
            .is_none()
    );
    db.cleanup().await;
}

#[tokio::test]
async fn своё_выключение_не_запускает_правило_на_выключение() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let now = db_now(store).await;
    let core = Core::new(now);
    let ctx = context(store, &core);
    switch_module(store, true, serde_json::json!({})).await;
    let people = clients_expiring(store, now, 1).await;
    rule(store, &expiring(vec![step(0, Action::Disable)]), true).await;
    let mut watcher = expiring(vec![step(0, notify())]);
    watcher.trigger = Trigger::StatusChanged {
        status: sn_domain::subscription::SubscriptionStatus::Disabled,
    };
    let watcher = rule(store, &watcher, true).await;
    scan(&ctx).await.unwrap();
    tick(&ctx).await.unwrap();
    assert_eq!(core.restricts().len(), 1);
    on_event(
        &ctx,
        &DomainEvent::SubscriptionStatusChanged {
            subscription_id: SubscriptionId(people[0].1),
            client_id: people[0].0,
            from: Some(sn_domain::subscription::SubscriptionStatus::Active),
            to: sn_domain::subscription::SubscriptionStatus::Disabled,
        },
    )
    .await
    .unwrap();
    let sql = format!(
        "SELECT count(*) FROM automation_fires WHERE rule_id = {}",
        watcher.id
    );
    assert_eq!(count(store, &sql).await, 0);
    db.cleanup().await;
}

#[tokio::test]
async fn снять_все_меры_можно_при_выключенном_модуле() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    add_owner(store).await;
    let now = db_now(store).await;
    let core = Core::new(now);
    let ctx = context(store, &core);
    switch_module(store, true, serde_json::json!({})).await;
    let people = clients_expiring(store, now, 2).await;
    rule(
        store,
        &expiring(vec![step(0, Action::Disable), step(24, notify())]),
        true,
    )
    .await;
    scan(&ctx).await.unwrap();
    tick(&ctx).await.unwrap();
    assert_eq!(core.restricts().len(), 2);
    switch_module(store, false, serde_json::json!({})).await;
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    registry.load(store).await.unwrap();
    let router = registry.admin_router(ctx.clone());
    let info = router
        .clone()
        .oneshot(call("GET", "/release", None))
        .await
        .unwrap();
    let info = json_of(info).await;
    assert_eq!(
        (info["measures"].as_i64(), info["waiting"].as_i64()),
        (Some(2), Some(2))
    );
    let released = router
        .clone()
        .oneshot(call("POST", "/release", None))
        .await
        .unwrap();
    assert_eq!(released.status(), StatusCode::OK);
    let released = json_of(released).await;
    assert_eq!(released["lifted"], 2);
    assert_eq!(released["left"], 0);
    assert_eq!(released["canceled"], 2);
    let mut lifted: Vec<i64> = core.lifts().into_iter().map(|(sub, _)| sub).collect();
    lifted.sort_unstable();
    let mut expected: Vec<i64> = people.iter().map(|(_, sub)| *sub).collect();
    expected.sort_unstable();
    assert_eq!(lifted, expected);
    assert_eq!(
        count(
            store,
            "SELECT count(*) FROM audit_log WHERE action = 'automation.released'"
        )
        .await,
        1
    );
    db.cleanup().await;
}

#[tokio::test]
async fn включение_правила_с_мерами_требует_подтверждения() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    add_owner(store).await;
    let now = db_now(store).await;
    let core = Core::new(now);
    let ctx = context(store, &core);
    switch_module(store, true, serde_json::json!({})).await;
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    registry.load(store).await.unwrap();
    let router = registry.admin_router(ctx.clone());
    let created = router
        .clone()
        .oneshot(call(
            "POST",
            "/templates/refund_disable",
            Some(serde_json::json!({})),
        ))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::OK);
    let created = json_of(created).await;
    assert_eq!(created["enabled"], false);
    assert_eq!(created["measures_in_steps"], true);
    let id = created["id"].as_i64().unwrap();
    for confirm in [
        serde_json::json!(null),
        serde_json::json!({ "dry_run": true, "measures": true }),
    ] {
        let refused = router
            .clone()
            .oneshot(call(
                "POST",
                &format!("/rules/{id}/switch"),
                Some(serde_json::json!({ "enabled": true, "confirm": confirm })),
            ))
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::CONFLICT);
        assert_eq!(
            json_of(refused).await["error"]["code"],
            "automation.confirm_required"
        );
    }
    let armed = router
        .clone()
        .oneshot(call(
            "POST",
            &format!("/rules/{id}/switch"),
            Some(serde_json::json!({
                "enabled": true,
                "confirm": { "dry_run": true, "measures": true, "release": true }
            })),
        ))
        .await
        .unwrap();
    assert_eq!(armed.status(), StatusCode::OK);
    let armed = json_of(armed).await;
    assert_eq!(armed["enabled"], true);
    assert!(armed["armed_at"].is_string());
    let mut input = armed.clone();
    input["cooldown_hours"] = serde_json::json!(48);
    let refused = router
        .clone()
        .oneshot(call("PUT", &format!("/rules/{id}"), Some(input.clone())))
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    let mut renamed = armed.clone();
    renamed["name"] = serde_json::json!("Возврат — выключить");
    let renamed = router
        .clone()
        .oneshot(call("PUT", &format!("/rules/{id}"), Some(renamed)))
        .await
        .unwrap();
    assert_eq!(renamed.status(), StatusCode::OK);
    let templates = router
        .clone()
        .oneshot(call("GET", "/templates", None))
        .await
        .unwrap();
    assert_eq!(
        json_of(templates).await.as_array().map(Vec::len),
        Some(model::TEMPLATES.len())
    );
    for (code, n) in [
        ("automation.rule_created", 1),
        ("automation.rule_enabled", 1),
        ("automation.rule_updated", 1),
    ] {
        let sql = format!("SELECT count(*) FROM audit_log WHERE action = '{code}'");
        assert_eq!(count(store, &sql).await, n, "{code}");
    }
    assert!(core.quiet());
    db.cleanup().await;
}

async fn torrent_reports(store: &Store, who: (ClientId, i64), n: i32, from: DateTime<Utc>) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO torrent_reports (client_id, subscription_id, remna_user_id, node_uuid, node_name, \
             address, blocked, happened_at) \
         SELECT $1, $2, $2, '00000000-0000-0000-0000-000000000002', 'NL-2', '203.0.113.7', true, \
                $4 + k * interval '1 minute' FROM generate_series(1, $3) k",
    )
    .bind(who.0.0)
    .bind(who.1)
    .bind(n)
    .bind(from)
    .execute(conn.conn())
    .await
    .unwrap();
}

#[tokio::test]
async fn правило_о_торрентах_срабатывает_один_раз_на_свои_отчёты() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let now = db_now(store).await;
    let core = Core::new(now);
    let ctx = context(store, &core);
    switch_module(store, true, serde_json::json!({})).await;
    let mut people = Vec::new();
    for _ in 0..2 {
        let who = client(store).await;
        let sub = subscription(store, who, now + chrono::Duration::days(30)).await;
        people.push((who, sub));
    }
    rule(
        store,
        &RuleInput {
            name: "Торренты".into(),
            trigger: Trigger::Torrents { reports: 3 },
            ..expiring(vec![step(0, notify())])
        },
        true,
    )
    .await;
    torrent_reports(store, people[0], 3, now - chrono::Duration::hours(2)).await;
    torrent_reports(store, people[1], 2, now - chrono::Duration::hours(2)).await;
    torrent_reports(store, people[1], 4, now - chrono::Duration::days(8)).await;
    assert_eq!(
        scan(&ctx).await.unwrap().fired,
        0,
        "без модуля «Торренты» правило молчит"
    );
    {
        let mut conn = store.conn().await.unwrap();
        conn.modules()
            .set_enabled(ModuleId::Torrents.as_str(), true, None)
            .await
            .unwrap();
    }
    assert_eq!(scan(&ctx).await.unwrap().fired, 1);
    assert_eq!(scan(&ctx).await.unwrap().fired, 0);
    let fired: Vec<i64> = {
        let mut conn = store.conn().await.unwrap();
        sqlx::query_scalar("SELECT client_id FROM automation_fires ORDER BY id")
            .fetch_all(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(fired, [people[0].0.0]);
    core.at(now + chrono::Duration::hours(30));
    assert_eq!(
        scan(&ctx).await.unwrap().fired,
        0,
        "те же отчёты второй раз не считаются"
    );
    torrent_reports(store, people[0], 3, now + chrono::Duration::hours(29)).await;
    assert_eq!(scan(&ctx).await.unwrap().fired, 1);
    assert_eq!(scan(&ctx).await.unwrap().fired, 0);
    db.cleanup().await;
}

#[test]
fn правило_о_торрентах_проверяет_порог() {
    for (reports, ok) in [(0, false), (1, true), (1_000, true), (1_001, false)] {
        let input = RuleInput {
            trigger: Trigger::Torrents { reports },
            ..expiring(vec![step(0, notify())])
        };
        assert_eq!(validate(&input).is_ok(), ok, "{reports}");
    }
    assert_eq!(
        Trigger::Torrents { reports: 3 }.describe(),
        "За 7 дней 3\u{a0}отчёта о торрентах"
    );
    let read: Trigger =
        serde_json::from_value(serde_json::json!({"kind": "torrents", "reports": 5})).unwrap();
    assert_eq!(read, Trigger::Torrents { reports: 5 });
}

async fn suspicion(store: &Store, sub: i64, score: i32, at: DateTime<Utc>) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO antishare_cases (subscription_id, score, first_at, last_at) \
         VALUES ($1, $2, $3, $3) ON CONFLICT (subscription_id) DO UPDATE \
         SET score = EXCLUDED.score, last_at = EXCLUDED.last_at",
    )
    .bind(sub)
    .bind(score)
    .bind(at)
    .execute(conn.conn())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO antishare_episodes (subscription_id, kind, started_at, ended_at) \
         VALUES ($1, 'networks', $2, $2)",
    )
    .bind(sub)
    .bind(at)
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn evidence(store: &Store, sub: i64, kind: &str, details: &str, at: DateTime<Utc>) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO antishare_episodes (subscription_id, kind, details, started_at, ended_at) \
         VALUES ($1, $2, $3::jsonb, $4, $4)",
    )
    .bind(sub)
    .bind(kind)
    .bind(details)
    .bind(at)
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn antishare(store: &Store, enabled: bool) {
    let mut conn = store.conn().await.unwrap();
    conn.modules()
        .set_enabled(ModuleId::Antishare.as_str(), enabled, None)
        .await
        .unwrap();
}

async fn sharing_rule(store: &Store, steps: Vec<Step>) -> Rule {
    rule(
        store,
        &RuleInput {
            name: "Шаринг".into(),
            trigger: Trigger::Sharing { score: 70 },
            ..expiring(steps)
        },
        true,
    )
    .await
}

#[tokio::test]
async fn правило_о_шаринге_срабатывает_один_раз_на_нарушение() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let now = db_now(store).await;
    let core = Core::new(now);
    let ctx = context(store, &core);
    switch_module(store, true, serde_json::json!({})).await;
    let mut people = Vec::new();
    for _ in 0..6 {
        let who = client(store).await;
        let sub = subscription(store, who, now + chrono::Duration::days(30)).await;
        people.push((who, sub));
    }
    let hour = chrono::Duration::hours(1);
    sharing_rule(store, vec![step(0, notify())]).await;
    suspicion(store, people[0].1, 85, now - hour).await;
    suspicion(store, people[1].1, 69, now - hour).await;
    suspicion(store, people[2].1, 95, now - hour * 25).await;
    for (n, sub) in [
        (
            2,
            "UPDATE antishare_cases SET decision = 'dismissed', decided_at = now() WHERE subscription_id = $1",
        ),
        (
            3,
            "INSERT INTO antishare_skips (client_id) SELECT client_id FROM subscriptions WHERE id = $1",
        ),
        (
            4,
            "UPDATE subscriptions SET status = 'disabled' WHERE id = $1",
        ),
    ] {
        suspicion(store, people[n].1, 95, now - hour).await;
        let mut conn = store.conn().await.unwrap();
        sqlx::query(sub)
            .bind(people[n].1)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    suspicion(store, people[5].1, 99, now - hour * 25).await;
    assert_eq!(
        scan(&ctx).await.unwrap().fired,
        0,
        "без модуля «Анти-шаринг» правило молчит"
    );
    antishare(store, true).await;
    assert_eq!(scan(&ctx).await.unwrap().fired, 1);
    assert_eq!(scan(&ctx).await.unwrap().fired, 0);
    let fired: Vec<i64> = {
        let mut conn = store.conn().await.unwrap();
        sqlx::query_scalar("SELECT client_id FROM automation_fires ORDER BY id")
            .fetch_all(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(fired, [people[0].0.0]);
    core.at(now + hour * 20);
    suspicion(store, people[0].1, 90, now + hour * 19).await;
    assert_eq!(
        scan(&ctx).await.unwrap().fired,
        0,
        "то же нарушение второй раз не считается"
    );
    core.at(now + hour * 30);
    {
        let mut conn = store.conn().await.unwrap();
        sqlx::query("UPDATE antishare_episodes SET ended_at = $2 WHERE subscription_id = $1")
            .bind(people[0].1)
            .bind(now + hour * 29)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    assert_eq!(
        scan(&ctx).await.unwrap().fired,
        0,
        "то же нарушение тянется вторые сутки"
    );
    suspicion(store, people[0].1, 90, now + hour * 29).await;
    assert_eq!(scan(&ctx).await.unwrap().fired, 1);
    assert_eq!(scan(&ctx).await.unwrap().fired, 0);
    db.cleanup().await;
}

#[tokio::test]
async fn шаги_правила_о_шаринге_не_идут_после_отметки_не_нарушение() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let now = db_now(store).await;
    let core = Core::new(now);
    let ctx = context(store, &core);
    switch_module(store, true, serde_json::json!({})).await;
    antishare(store, true).await;
    let mut people = Vec::new();
    for _ in 0..2 {
        let who = client(store).await;
        let sub = subscription(store, who, now + chrono::Duration::days(30)).await;
        suspicion(store, sub, 85, now).await;
        people.push((who, sub));
    }
    sharing_rule(store, vec![step(0, notify()), step(1, Action::Disable)]).await;
    assert_eq!(scan(&ctx).await.unwrap().fired, 2);
    assert_eq!(tick(&ctx).await.unwrap().done, 2);
    {
        let mut conn = store.conn().await.unwrap();
        sqlx::query(
            "UPDATE antishare_cases SET decision = 'dismissed', decided_at = now() \
             WHERE subscription_id = $1",
        )
        .bind(people[0].1)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    core.at(now + chrono::Duration::hours(2));
    let report = tick(&ctx).await.unwrap();
    assert_eq!((report.canceled, report.done), (1, 1));
    assert_eq!(core.restricts(), [(people[1].1, "disable")]);
    assert_eq!(
        count(
            store,
            "SELECT count(*) FROM automation_steps WHERE note = 'подозрение на шаринг снято'"
        )
        .await,
        1
    );
    db.cleanup().await;
}

#[tokio::test]
async fn одно_общее_устройство_правило_о_шаринге_не_запускает() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let now = db_now(store).await;
    let core = Core::new(now);
    let ctx = context(store, &core);
    switch_module(store, true, serde_json::json!({})).await;
    antishare(store, true).await;
    sharing_rule(store, vec![step(0, notify())]).await;
    let (hour, day) = (chrono::Duration::hours(1), chrono::Duration::days(1));
    let mut people = Vec::new();
    for _ in 0..6 {
        let who = client(store).await;
        people.push((who, subscription(store, who, now + day * 60).await));
    }
    let [only_device, old_networks, pair, passing, travel, networks] = people[..] else {
        unreachable!()
    };
    for (_, sub) in &people {
        suspicion(store, *sub, 95, now - hour).await;
        let mut conn = store.conn().await.unwrap();
        sqlx::query("DELETE FROM antishare_episodes WHERE subscription_id = $1")
            .bind(sub)
            .execute(conn.conn())
            .await
            .unwrap();
        drop(conn);
        evidence(store, *sub, "device", r#"{"clients": 5}"#, now - hour).await;
    }
    evidence(store, old_networks.1, "networks", "{}", now - hour * 25).await;
    evidence(
        store,
        pair.1,
        "countries",
        r#"{"over": true}"#,
        now - hour * 2,
    )
    .await;
    evidence(store, passing.1, "countries", "{}", now - hour * 2).await;
    evidence(store, travel.1, "travel", r#"{"limit": 1}"#, now - hour * 2).await;
    evidence(store, networks.1, "networks", "{}", now - hour * 23).await;
    assert_eq!(scan(&ctx).await.unwrap().fired, 2);
    let fired: Vec<i64> = {
        let mut conn = store.conn().await.unwrap();
        sqlx::query_scalar("SELECT subscription_id FROM automation_fires ORDER BY subscription_id")
            .fetch_all(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(fired, [pair.1, networks.1]);
    core.at(now + hour * 30);
    for sub in [only_device.1, networks.1] {
        evidence(store, sub, "device", r#"{"clients": 5}"#, now + hour * 29).await;
    }
    assert_eq!(scan(&ctx).await.unwrap().fired, 0);
    evidence(store, networks.1, "networks", "{}", now + hour * 29).await;
    assert_eq!(scan(&ctx).await.unwrap().fired, 1);
    db.cleanup().await;
}

#[tokio::test]
async fn шаги_начатые_из_за_одного_устройства_отменяются() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let now = db_now(store).await;
    let core = Core::new(now);
    let ctx = context(store, &core);
    switch_module(store, true, serde_json::json!({})).await;
    antishare(store, true).await;
    let mut people = Vec::new();
    for _ in 0..3 {
        let who = client(store).await;
        let sub = subscription(store, who, now + chrono::Duration::days(30)).await;
        suspicion(store, sub, 90, now).await;
        people.push(sub);
    }
    sharing_rule(store, vec![step(0, notify()), step(1, Action::Disable)]).await;
    assert_eq!(scan(&ctx).await.unwrap().fired, 3);
    assert_eq!(tick(&ctx).await.unwrap().done, 3);
    {
        let mut conn = store.conn().await.unwrap();
        sqlx::query("DELETE FROM antishare_episodes WHERE subscription_id = ANY($1)")
            .bind(&people[..2])
            .execute(conn.conn())
            .await
            .unwrap();
    }
    evidence(store, people[0], "device", r#"{"clients": 5}"#, now).await;
    let long_ago = now - chrono::Duration::days(3);
    evidence(store, people[1], "networks", "{}", long_ago).await;
    core.at(now + chrono::Duration::hours(2));
    let report = tick(&ctx).await.unwrap();
    assert_eq!((report.canceled, report.done), (2, 1));
    assert_eq!(core.restricts(), [(people[2], "disable")]);
    db.cleanup().await;
}

#[test]
fn правило_о_шаринге_проверяет_порог() {
    for (score, ok) in [(19, false), (20, true), (95, true), (96, false)] {
        let input = RuleInput {
            trigger: Trigger::Sharing { score },
            ..expiring(vec![step(0, notify())])
        };
        assert_eq!(validate(&input).is_ok(), ok, "{score}");
    }
    assert_eq!(
        Trigger::Sharing { score: 80 }.describe(),
        "Подозрение на шаринг: балл 80 и выше"
    );
    let read: Trigger =
        serde_json::from_value(serde_json::json!({"kind": "sharing", "score": 75})).unwrap();
    assert_eq!(read, Trigger::Sharing { score: 75 });
}
