use super::*;
use crate::catalog::testing::{
    TestCore, age_challenge, antibot, antibot_actions, client, context, order, paid_payment,
    pooled, suspect, usd,
};
use sn_domain::ids::{PeriodId, RemnaUserId, TariffId};
use sn_domain::ledger::Wallet;
use sn_domain::money::{Amount, PayCurrency};
use sn_domain::order::PurchaseIntent;
use sn_domain::pricing::{Quote, QuoteLine, QuoteLineKind};
use sn_domain::subscription::{AutoRenewState, RemnaLink, SubscriptionKind};
use sn_store::testing::{DAY, test_store, wait_for_window_room};
use sn_store::{NewSubscription, Store};
use std::time::Duration as StdDuration;

#[test]
fn выбор_приза_по_весам() {
    let weights = [(0, 1), (2, 3)];
    assert_eq!(pick(&weights, 0), Some(0));
    assert_eq!(pick(&weights, 1), Some(2));
    assert_eq!(pick(&weights, 3), Some(2));
    assert_eq!(pick(&weights, 4), Some(0));
    assert_eq!(pick(&[], 5), None);
    assert_eq!(pick(&[(1, 0)], 5), None);
}

fn sector(prize: PrizeDraft, weight: u32) -> SectorDraft {
    SectorDraft {
        prize,
        weight,
        label: None,
    }
}

fn config(sectors: Vec<SectorDraft>) -> ConfigDraft {
    ConfigDraft {
        sectors,
        free_every_days: Some(7),
        free_for: FreeFor::All,
        per_purchase: true,
        purchase_min: None,
        budget: BudgetDraft {
            period: Period::Month,
            balance: None,
            days: None,
            promos: None,
        },
        version: None,
        free_mode: None,
        free_zone: None,
        show_chances: None,
    }
}

#[test]
fn настройки_рулетки_проверяются() {
    let ok = validate(
        &config(vec![
            sector(PrizeDraft::Empty, 3),
            sector(
                PrizeDraft::Balance {
                    amount: "2.50".into(),
                },
                1,
            ),
        ]),
        Currency::Usd,
    )
    .unwrap();
    assert_eq!(ok.sectors.len(), 2);
    let views = sector_views(&ok);
    assert_eq!(views[0].chance, 75.0);
    assert_eq!(views[1].chance, 25.0);
    assert_eq!(views[1].title, "$2.50 на баланс");
    assert!(validate(&config(vec![sector(PrizeDraft::Empty, 1)]), Currency::Usd).is_err());
    assert!(
        validate(
            &config(vec![
                sector(PrizeDraft::Empty, 0),
                sector(PrizeDraft::Empty, 0)
            ]),
            Currency::Usd
        )
        .is_err()
    );
    let mut nothing = config(vec![
        sector(PrizeDraft::Empty, 1),
        sector(PrizeDraft::Empty, 1),
    ]);
    nothing.free_every_days = None;
    nothing.per_purchase = false;
    assert!(validate(&nothing, Currency::Usd).is_err());
    let mut rub = config(vec![
        sector(PrizeDraft::Empty, 1),
        sector(
            PrizeDraft::Balance {
                amount: "10.50".into(),
            },
            1,
        ),
    ]);
    let err = validate(&rub, Currency::Rub).unwrap_err();
    assert!(err.to_string().contains("Приз 2"));
    let custom = config(vec![
        sector(PrizeDraft::Empty, 1),
        sector(
            PrizeDraft::Custom {
                title: "Мерч".into(),
                instruction: None,
            },
            1,
        ),
    ]);
    let err = validate(&custom, Currency::Rub).unwrap_err();
    assert!(err.to_string().contains("только в конкурсах"), "{err}");
    rub.sectors[1].prize = PrizeDraft::Balance {
        amount: "10".into(),
    };
    rub.budget.balance = Some("500".into());
    let saved = validate(&rub, Currency::Rub).unwrap();
    assert_eq!(
        saved.budget.balance,
        Some(Money::new(50_000, Currency::Rub))
    );
    let starter = Config::starter(Currency::Rub);
    assert!(starter.sectors.len() >= SECTORS_MIN);
}

async fn live_sub(store: &Store, owner: ClientId, kind: SubscriptionKind) -> SubscriptionId {
    let mut conn = store.conn().await.unwrap();
    let sub = conn
        .subscriptions()
        .create(&NewSubscription {
            client_id: owner,
            tariff_id: None,
            kind,
            extra_devices: 0,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap();
    conn.subscriptions()
        .link_remna(
            sub.id,
            &RemnaLink {
                user_id: RemnaUserId(sub.id.0 + 7000),
                username: format!("sn_wheel_{}", sub.id),
                short_uuid: None,
            },
        )
        .await
        .unwrap();
    sqlx::query(
        "UPDATE subscriptions SET expire_at = now() + interval '30 days', status = 'active' WHERE id = $1",
    )
    .bind(sub.id.0)
    .execute(conn.conn())
    .await
    .unwrap();
    sub.id
}

async fn balance(store: &Store, owner: ClientId) -> i64 {
    let mut conn = store.conn().await.unwrap();
    conn.ledger()
        .balance(owner, Wallet::Main, Currency::Usd)
        .await
        .unwrap()
        .minor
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
            label: "Подписка · 30 дней".into(),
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

async fn paid(ctx: &ModuleContext, owner: ClientId, total: Money) -> Order {
    let created = order(
        &ctx.store,
        owner,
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
    let payment = paid_payment(
        &ctx.store,
        created.id,
        owner,
        "balance",
        Amount::new(total.minor, PayCurrency::Usd),
    )
    .await;
    let mut tx = ctx.store.begin().await.unwrap();
    RouletteModule
        .on_order_paid(ctx, &mut tx, &created, &payment)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    created
}

#[tokio::test]
async fn сервер_решает_исход_выдаёт_приз_и_не_повторяет_вращение() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let player = client(&db.store).await;
    assert!(!ready(&ctx).await.unwrap());
    let unset = state(&ctx, player).await.unwrap();
    assert!(!unset.ready);
    assert!(!unset.spins.free_ready);
    let refused = spin(&ctx, player, Uuid::new_v4(), None).await.unwrap_err();
    assert!(matches!(
        refused,
        RouletteError::Rejected {
            code: "roulette.not_ready",
            ..
        }
    ));
    let mut draft = config(vec![
        sector(PrizeDraft::Empty, 0),
        sector(PrizeDraft::Balance { amount: "3".into() }, 5),
    ]);
    draft.version = Some(0);
    let saved = save(&ctx, &draft, None).await.unwrap();
    assert_eq!(saved.version, 1);
    assert!(ready(&ctx).await.unwrap());
    assert!(save(&ctx, &draft, None).await.is_err());
    let before = state(&ctx, player).await.unwrap();
    assert!(before.spins.free_ready);
    assert_eq!(before.spins.total, 1);
    let request = Uuid::new_v4();
    let first = spin(&ctx, player, request, None).await.unwrap();
    assert_eq!(first.spin.sector, 1);
    assert_eq!(first.spin.state, "issued");
    assert_eq!(first.spin.note.as_deref(), Some("Деньги уже на балансе"));
    assert_eq!(balance(&db.store, player).await, 300);
    assert!(!first.state.spins.free_ready);
    assert!(first.state.spins.free_next_at.is_some());
    let repeated = spin(&ctx, player, request, None).await.unwrap();
    assert_eq!(repeated.spin.id, first.spin.id);
    assert_eq!(balance(&db.store, player).await, 300);
    let none = spin(&ctx, player, Uuid::new_v4(), None).await.unwrap_err();
    assert!(matches!(
        none,
        RouletteError::Rejected {
            code: "roulette.no_spins",
            ..
        }
    ));
    let history = state(&ctx, player).await.unwrap().history;
    assert_eq!(history.len(), 1);
    let view = settings(&ctx).await.unwrap();
    assert_eq!(view.tally.spins, 1);
    assert_eq!(view.spent.balance.minor, 300);
    let listed = spins(&ctx, PageRequest::default()).await.unwrap();
    assert_eq!(listed.items[0].client_id, player);
    db.cleanup().await;
}

#[tokio::test]
async fn вращение_за_покупку_сгорает_при_возврате() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let buyer = client(&db.store).await;
    let mut draft = config(vec![
        sector(PrizeDraft::Empty, 1),
        sector(PrizeDraft::Empty, 1),
    ]);
    draft.free_every_days = None;
    draft.purchase_min = Some("2".into());
    save(&ctx, &draft, None).await.unwrap();
    paid(&ctx, buyer, usd(150)).await;
    assert_eq!(state(&ctx, buyer).await.unwrap().spins.purchase, 0);
    let first = paid(&ctx, buyer, usd(500)).await;
    let second = paid(&ctx, buyer, usd(700)).await;
    let mut tx = db.store.begin().await.unwrap();
    assert!(!grant_for_order(&mut tx, &first).await.unwrap());
    tx.commit().await.unwrap();
    assert_eq!(state(&ctx, buyer).await.unwrap().spins.purchase, 2);
    let spun = spin(&ctx, buyer, Uuid::new_v4(), None).await.unwrap();
    assert_eq!(spun.spin.state, "empty");
    assert_eq!(spun.state.spins.purchase, 1);
    RouletteModule
        .on_event(
            &ctx,
            &DomainEvent::PaymentRefunded {
                payment_id: sn_domain::ids::PaymentId(0),
                order_id: second.id,
                client_id: buyer,
                amount: Amount::new(700, PayCurrency::Usd),
            },
        )
        .await
        .unwrap();
    assert_eq!(state(&ctx, buyer).await.unwrap().spins.purchase, 0);
    assert!(spin(&ctx, buyer, Uuid::new_v4(), None).await.is_err());
    db.cleanup().await;
}

#[tokio::test]
async fn бюджет_и_подписка_ограничивают_призы() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let plain = client(&db.store).await;
    let wheel = |empty: u32| {
        let mut draft = config(vec![
            sector(PrizeDraft::Days { days: 5 }, 100),
            sector(PrizeDraft::Balance { amount: "4".into() }, 100),
            sector(PrizeDraft::Empty, empty),
        ]);
        draft.budget.balance = Some("4".into());
        draft.free_every_days = Some(1);
        draft
    };
    save(&ctx, &wheel(0), None).await.unwrap();
    let won = spin(&ctx, plain, Uuid::new_v4(), None).await.unwrap();
    assert_eq!(won.spin.sector, 1);
    assert!(core.days().is_empty());
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query(
            "UPDATE roulette_spins SET created_at = now() - interval '2 days' WHERE client_id = $1",
        )
        .bind(plain.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let dry = spin(&ctx, plain, Uuid::new_v4(), None).await.unwrap_err();
    assert!(matches!(
        dry,
        RouletteError::Rejected {
            code: "roulette.empty",
            ..
        }
    ));
    save(&ctx, &wheel(1), None).await.unwrap();
    let empty = spin(&ctx, plain, Uuid::new_v4(), None).await.unwrap();
    assert_eq!(empty.spin.sector, 2);
    assert_eq!(empty.spin.state, "empty");
    save(&ctx, &wheel(0), None).await.unwrap();
    let owner = client(&db.store).await;
    let sub = live_sub(&db.store, owner, SubscriptionKind::Paid).await;
    let days = spin(&ctx, owner, Uuid::new_v4(), Some(sub)).await.unwrap();
    assert_eq!(days.spin.sector, 0);
    assert_eq!(days.spin.state, "issued");
    assert_eq!(core.days(), vec![(sub, 5, "рулетка".to_string())]);
    db.cleanup().await;
}

#[tokio::test]
async fn бесплатное_вращение_только_тем_кому_разрешено() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let mut draft = config(vec![
        sector(PrizeDraft::Empty, 1),
        sector(PrizeDraft::Empty, 1),
    ]);
    draft.free_for = FreeFor::Paid;
    save(&ctx, &draft, None).await.unwrap();
    let trial = client(&db.store).await;
    live_sub(&db.store, trial, SubscriptionKind::Trial).await;
    let seen = state(&ctx, trial).await.unwrap();
    assert!(!seen.spins.free_ready);
    assert_eq!(
        seen.spins.free_blocked.as_deref(),
        Some("Бесплатно крутить можно клиентам с купленной или подаренной подпиской")
    );
    assert!(spin(&ctx, trial, Uuid::new_v4(), None).await.is_err());
    let payer = client(&db.store).await;
    live_sub(&db.store, payer, SubscriptionKind::Paid).await;
    assert!(state(&ctx, payer).await.unwrap().spins.free_ready);
    let blocked = client(&db.store).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query("UPDATE clients SET status = 'blocked' WHERE id = $1")
            .bind(blocked.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let refused = spin(&ctx, blocked, Uuid::new_v4(), None).await.unwrap_err();
    assert!(matches!(
        refused,
        RouletteError::Rejected {
            code: "roulette.blocked",
            ..
        }
    ));
    db.cleanup().await;
}

#[tokio::test]
async fn два_одновременных_вращения_тратят_одну_попытку() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = pooled(&db, 6, StdDuration::from_secs(5)).await;
    let core = TestCore::new(&store);
    let ctx = context(&store, &core, Currency::Usd);
    save(
        &ctx,
        &config(vec![
            sector(PrizeDraft::Balance { amount: "1".into() }, 1),
            sector(PrizeDraft::Empty, 0),
        ]),
        None,
    )
    .await
    .unwrap();
    let player = client(&store).await;
    let (a, b) = tokio::join!(
        spin(&ctx, player, Uuid::new_v4(), None),
        spin(&ctx, player, Uuid::new_v4(), None)
    );
    assert_eq!(u8::from(a.is_ok()) + u8::from(b.is_ok()), 1);
    assert_eq!(balance(&store, player).await, 100);
    store.close().await;
    db.cleanup().await;
}

#[tokio::test]
async fn промокод_в_рулетке_требует_модуль_промокодов() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.modules()
            .ensure_defaults(&[("promo", true)])
            .await
            .unwrap();
        sqlx::query("UPDATE module_states SET enabled = false WHERE module = 'promo'")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let draft = config(vec![
        sector(
            PrizeDraft::Promo {
                percent: 15,
                valid_days: 5,
            },
            1,
        ),
        sector(PrizeDraft::Empty, 1),
    ]);
    assert!(save(&ctx, &draft, None).await.is_err());
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query("UPDATE module_states SET enabled = true WHERE module = 'promo'")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let mut only = draft.clone();
    only.sectors[1].weight = 0;
    save(&ctx, &only, None).await.unwrap();
    let player = client(&db.store).await;
    let won = spin(&ctx, player, Uuid::new_v4(), None).await.unwrap();
    let code = won.spin.code.unwrap();
    assert!(code.starts_with("WIN-"));
    assert_eq!(
        won.spin.note.as_deref(),
        Some("Промокод действует 5\u{a0}дней")
    );
    db.cleanup().await;
}

async fn json_of(response: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
}

#[tokio::test]
async fn рулетка_настраивается_и_крутится_через_маршруты() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use sn_domain::access::{AdminPrincipal, AdminRole, ClientChannel, ClientPrincipal};
    use std::sync::Arc;
    use tower::ServiceExt;
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let registry = Arc::new(crate::registry::ModuleRegistry::new(crate::catalog::all()).unwrap());
    registry
        .set_enabled(&db.store, ModuleId::Roulette, true, None)
        .await
        .unwrap();
    let admin_id = {
        let mut conn = db.store.conn().await.unwrap();
        conn.admins()
            .create(&sn_store::NewAdmin {
                email: "owner@example.com".into(),
                password_hash: "x".into(),
                role: AdminRole::Owner,
                must_change_password: false,
            })
            .await
            .unwrap()
            .id
    };
    let admin = AdminPrincipal {
        admin_id,
        role: AdminRole::Admin,
        permissions: Vec::new(),
        session_id: 1,
        api_key: None,
        utm_links: None,
        utm_sums: false,
        utm_sources: None,
        module_pages: Default::default(),
    };
    let admin_router = registry.admin_router(ctx.clone());
    let saved = admin_router
        .clone()
        .oneshot(
            Request::put("/roulette/settings")
                .header("content-type", "application/json")
                .extension(admin.clone())
                .body(Body::from(
                    serde_json::json!({
                        "sectors": [
                            {"prize": {"kind": "balance", "amount": "1.25"}, "weight": 3},
                            {"prize": {"kind": "empty"}, "weight": 0, "label": "Мимо"}
                        ],
                        "free_every_days": 3,
                        "free_for": "all",
                        "per_purchase": false,
                        "budget": {"period": "week", "balance": "10"}
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(saved.status(), StatusCode::OK);
    let saved = json_of(saved).await;
    assert_eq!(saved["version"], 1);
    assert_eq!(saved["sectors"][1]["title"], "Мимо");
    assert_eq!(saved["sectors"][1]["custom"], true);
    let player = client(&db.store).await;
    let principal = |full: bool| ClientPrincipal {
        client_id: player,
        channel: ClientChannel::Miniapp,
        full_access: full,
        session_id: Some(1),
    };
    let client_router = registry.client_router(ctx);
    let spin = |full: bool, request: Uuid| {
        Request::post("/roulette/spin")
            .header("content-type", "application/json")
            .extension(principal(full))
            .body(Body::from(
                serde_json::json!({ "request_id": request }).to_string(),
            ))
            .unwrap()
    };
    let limited = client_router
        .clone()
        .oneshot(spin(false, Uuid::new_v4()))
        .await
        .unwrap();
    assert_eq!(limited.status(), StatusCode::FORBIDDEN);
    let state = json_of(
        client_router
            .clone()
            .oneshot(
                Request::get("/roulette/state")
                    .extension(principal(false))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(state["ready"], true);
    assert_eq!(state["spins"]["total"], 1);
    let won = client_router
        .clone()
        .oneshot(spin(true, Uuid::new_v4()))
        .await
        .unwrap();
    assert_eq!(won.status(), StatusCode::OK);
    let won = json_of(won).await;
    assert_eq!(won["spin"]["sector"], 0);
    assert_eq!(won["state"]["spins"]["total"], 0);
    assert!(won["state"]["spins"]["free_next_at"].is_string());
    let empty = client_router
        .oneshot(spin(true, Uuid::new_v4()))
        .await
        .unwrap();
    assert_eq!(empty.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json_of(empty).await["error"]["code"], "roulette.no_spins");
    assert_eq!(balance(&db.store, player).await, 125);
    db.cleanup().await;
}

async fn sources(store: &Store, owner: ClientId) -> Vec<String> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar("SELECT source FROM roulette_spins WHERE client_id = $1 ORDER BY id")
        .bind(owner.0)
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

fn wheel() -> ConfigDraft {
    config(vec![
        sector(PrizeDraft::Balance { amount: "1".into() }, 1),
        sector(PrizeDraft::Empty, 0),
    ])
}

#[tokio::test]
async fn антибот_в_режиме_запрета_не_даёт_бесплатных_вращений_а_покупные_остаются() {
    let Some(db) = test_store().await else {
        return;
    };
    wait_for_window_room(&db.store, DAY).await;
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    save(&ctx, &wheel(), None).await.unwrap();
    antibot(&db.store, serde_json::json!({ "mode": "block" })).await;
    let bot = client(&db.store).await;
    let honest = client(&db.store).await;
    suspect(&db.store, bot).await;
    let seen = state(&ctx, bot).await.unwrap();
    assert!(!seen.spins.free_ready);
    assert_eq!(seen.spins.total, 0);
    assert_eq!(seen.spins.free_next_at, None);
    assert_eq!(seen.spins.free_blocked.as_deref(), Some(FREE_DENIED));
    let refused = spin(&ctx, bot, Uuid::new_v4(), None).await.unwrap_err();
    assert!(matches!(
        refused,
        RouletteError::Rejected {
            code: "roulette.no_spins",
            ..
        }
    ));
    assert!(state(&ctx, honest).await.unwrap().spins.free_ready);
    paid(&ctx, bot, usd(500)).await;
    let bought = state(&ctx, bot).await.unwrap();
    assert_eq!(bought.spins.purchase, 1);
    assert_eq!(bought.spins.total, 1);
    let spun = spin(&ctx, bot, Uuid::new_v4(), None).await.unwrap();
    assert_eq!(spun.state.spins.total, 0);
    assert_eq!(sources(&db.store, bot).await, ["purchase"]);
    assert_eq!(balance(&db.store, bot).await, 100);
    assert_eq!(antibot_actions(&db.store, bot).await, ["roulette_denied"]);

    crate::catalog::antibot::clear(&ctx, bot, None)
        .await
        .unwrap();
    let cleared = state(&ctx, bot).await.unwrap();
    assert!(cleared.spins.free_ready);
    assert_eq!(cleared.spins.free_blocked, None);
    spin(&ctx, bot, Uuid::new_v4(), None).await.unwrap();
    assert_eq!(sources(&db.store, bot).await, ["purchase", "free"]);
    assert_eq!(
        antibot_actions(&db.store, bot).await,
        ["roulette_denied", "cleared"]
    );

    let other = client(&db.store).await;
    suspect(&db.store, other).await;
    assert!(!state(&ctx, other).await.unwrap().spins.free_ready);
    antibot(
        &db.store,
        serde_json::json!({ "mode": "block", "roulette_guard": false }),
    )
    .await;
    assert!(state(&ctx, other).await.unwrap().spins.free_ready);
    spin(&ctx, other, Uuid::new_v4(), None).await.unwrap();
    db.cleanup().await;
}

#[tokio::test]
async fn отказ_антибота_в_рулетке_не_берёт_второе_соединение_с_базой() {
    let Some(db) = test_store().await else {
        return;
    };
    let single = pooled(&db, 1, StdDuration::from_secs(2)).await;
    let core = TestCore::new(&single);
    let ctx = context(&single, &core, Currency::Usd);
    save(
        &ctx,
        &config(vec![
            sector(PrizeDraft::Balance { amount: "1".into() }, 1),
            sector(PrizeDraft::Empty, 1),
        ]),
        None,
    )
    .await
    .unwrap();
    antibot(&single, serde_json::json!({ "mode": "block" })).await;
    let player = client(&single).await;
    suspect(&single, player).await;
    let refused = spin(&ctx, player, Uuid::new_v4(), None).await;
    assert!(
        matches!(
            refused,
            Err(RouletteError::Rejected {
                code: "roulette.no_spins",
                ..
            })
        ),
        "{refused:?}"
    );
    assert_eq!(antibot_actions(&single, player).await, ["roulette_denied"]);
    let shown = state(&ctx, player).await.unwrap();
    assert!(!shown.spins.free_ready);
    assert_eq!(antibot_actions(&single, player).await, ["roulette_denied"]);
    single.close().await;
    db.cleanup().await;
}

#[tokio::test]
async fn антибот_просит_подтвердить_перед_бесплатным_вращением() {
    let Some(db) = test_store().await else {
        return;
    };
    wait_for_window_room(&db.store, DAY).await;
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    save(&ctx, &wheel(), None).await.unwrap();
    antibot(&db.store, serde_json::json!({ "mode": "confirm" })).await;
    let player = client(&db.store).await;
    suspect(&db.store, player).await;
    assert!(state(&ctx, player).await.unwrap().spins.free_ready);
    let asked = spin(&ctx, player, Uuid::new_v4(), None).await.unwrap_err();
    assert!(matches!(
        asked,
        RouletteError::Rejected {
            code: crate::catalog::antibot::CONFIRM_CODE,
            ..
        }
    ));
    assert_eq!(balance(&db.store, player).await, 0);
    let challenge = crate::catalog::antibot::challenge(
        &ctx,
        player,
        "roulette",
        crate::catalog::antibot::Surface::Web,
    )
    .await
    .unwrap();
    assert_eq!(
        challenge.check,
        crate::catalog::antibot::Check::Work {
            bits: crate::catalog::antibot::checks::WORK_BITS
        }
    );
    let hurried = spin_confirmed(&ctx, player, Uuid::new_v4(), None, &challenge.token, None)
        .await
        .unwrap_err();
    assert!(matches!(
        hurried,
        RouletteError::Rejected {
            code: crate::catalog::antibot::CONFIRM_CODE,
            ..
        }
    ));
    age_challenge(&db.store, player).await;
    let echoed = spin_confirmed(&ctx, player, Uuid::new_v4(), None, &challenge.token, None)
        .await
        .unwrap_err();
    assert!(matches!(
        echoed,
        RouletteError::Rejected {
            code: crate::catalog::antibot::CONFIRM_CODE,
            ..
        }
    ));
    assert_eq!(balance(&db.store, player).await, 0);
    let token = crate::catalog::antibot::challenge(
        &ctx,
        player,
        "roulette",
        crate::catalog::antibot::Surface::Web,
    )
    .await
    .unwrap()
    .token;
    age_challenge(&db.store, player).await;
    let proof = crate::catalog::antibot::checks::solve(&token, 4);
    let won = spin_confirmed(&ctx, player, Uuid::new_v4(), None, &token, Some(&proof))
        .await
        .unwrap();
    assert_eq!(won.spin.state, "issued");
    assert_eq!(balance(&db.store, player).await, 100);
    assert_eq!(
        antibot_actions(&db.store, player).await,
        ["roulette_asked", "confirmed"]
    );
    {
        let mut conn = db.store.conn().await.unwrap();
        let target: Option<String> = sqlx::query_scalar(
            "SELECT details->>'target' FROM antibot_events WHERE client_id = $1 AND action = 'confirmed'",
        )
        .bind(player.0)
        .fetch_one(conn.conn())
        .await
        .unwrap();
        assert_eq!(target.as_deref(), Some("roulette"));
        sqlx::query(
            "UPDATE roulette_spins SET created_at = now() - interval '8 days' WHERE client_id = $1",
        )
        .bind(player.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    spin(&ctx, player, Uuid::new_v4(), None).await.unwrap();
    assert_eq!(balance(&db.store, player).await, 200);
    db.cleanup().await;
}

#[tokio::test]
async fn антибот_в_режиме_отметки_пускает_и_пишет_бесплатное_вращение_в_журнал() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    save(&ctx, &wheel(), None).await.unwrap();
    antibot(&db.store, serde_json::json!({ "mode": "mark" })).await;
    let player = client(&db.store).await;
    suspect(&db.store, player).await;
    let free = spin(&ctx, player, Uuid::new_v4(), None).await.unwrap();
    paid(&ctx, player, usd(500)).await;
    spin(&ctx, player, Uuid::new_v4(), None).await.unwrap();
    assert_eq!(sources(&db.store, player).await, ["free", "purchase"]);
    assert_eq!(balance(&db.store, player).await, 200);
    let mut conn = db.store.conn().await.unwrap();
    let journal = crate::catalog::antibot::store::journal(
        &mut conn,
        crate::catalog::antibot::JournalFilter::Roulette,
        Some(player),
        PageRequest::default(),
    )
    .await
    .unwrap();
    assert_eq!(journal.items.len(), 1);
    assert_eq!(
        journal.items[0].action,
        crate::catalog::antibot::Action::RouletteNoted
    );
    assert_eq!(journal.items[0].details["spin_id"], free.spin.id);
    assert_eq!(
        journal.items[0].reasons[0].code,
        crate::catalog::antibot::signals::Signal::DisposableEmail
    );
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn кнопка_я_не_робот_в_рулетке_через_маршрут() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use sn_domain::access::{ClientChannel, ClientPrincipal};
    use std::sync::Arc;
    use tower::ServiceExt;
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let registry = Arc::new(crate::registry::ModuleRegistry::new(crate::catalog::all()).unwrap());
    registry
        .set_enabled(&db.store, ModuleId::Roulette, true, None)
        .await
        .unwrap();
    save(&ctx, &wheel(), None).await.unwrap();
    antibot(&db.store, serde_json::json!({ "mode": "confirm" })).await;
    let player = client(&db.store).await;
    suspect(&db.store, player).await;
    let router = registry.client_router(ctx);
    let call = |body: serde_json::Value| {
        Request::post("/roulette/spin")
            .header("content-type", "application/json")
            .extension(ClientPrincipal {
                client_id: player,
                channel: ClientChannel::Miniapp,
                full_access: true,
                session_id: Some(1),
            })
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let first = router
        .clone()
        .oneshot(call(serde_json::json!({ "request_id": Uuid::new_v4() })))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let first = json_of(first).await;
    assert_eq!(first["confirm"]["text"], CONFIRM_TEXT);
    assert_eq!(first["confirm"]["check"]["kind"], "work");
    let token = first["confirm"]["token"].as_str().unwrap().to_string();
    assert!(first.get("spin").is_none());
    age_challenge(&db.store, player).await;
    let echoed = router
        .clone()
        .oneshot(call(
            serde_json::json!({ "request_id": Uuid::new_v4(), "confirm": token }),
        ))
        .await
        .unwrap();
    assert_eq!(echoed.status(), StatusCode::OK);
    let echoed = json_of(echoed).await;
    assert!(echoed.get("spin").is_none(), "{echoed}");
    let token = echoed["confirm"]["token"].as_str().unwrap().to_string();
    assert_eq!(balance(&db.store, player).await, 0);
    age_challenge(&db.store, player).await;
    let proof = crate::catalog::antibot::checks::solve(&token, 4);
    let spun = router
        .oneshot(call(serde_json::json!({
            "request_id": Uuid::new_v4(),
            "confirm": token,
            "proof": proof,
        })))
        .await
        .unwrap();
    assert_eq!(spun.status(), StatusCode::OK);
    let spun = json_of(spun).await;
    assert_eq!(spun["spin"]["sector"], 0);
    assert_eq!(spun["state"]["spins"]["total"], 0);
    assert_eq!(balance(&db.store, player).await, 100);
    db.cleanup().await;
}

#[tokio::test]
async fn вращение_за_покупку_ждёт_решения_по_возврату() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let buyer = client(&db.store).await;
    let mut draft = config(vec![
        sector(PrizeDraft::Balance { amount: "1".into() }, 1),
        sector(PrizeDraft::Balance { amount: "2".into() }, 1),
    ]);
    draft.free_every_days = None;
    save(&ctx, &draft, None).await.unwrap();
    let bought = paid(&ctx, buyer, usd(500)).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query(
            "INSERT INTO provider_refunds (payment_id, amount_minor, currency, subscription_action) \
             SELECT id, amount_minor, currency, 'keep' FROM payments WHERE order_id = $1",
        )
        .bind(bought.id.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    assert!(spin(&ctx, buyer, Uuid::new_v4(), None).await.is_err());
    let mut conn = db.store.conn().await.unwrap();
    let balance = conn
        .ledger()
        .balance(buyer, Wallet::Main, Currency::Usd)
        .await
        .unwrap();
    assert_eq!(balance.minor, 0);
    db.cleanup().await;
}

#[tokio::test]
async fn оборванное_вращение_доводит_приз_днями_до_конца() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let player = client(&db.store).await;
    let sub = live_sub(&db.store, player, SubscriptionKind::Paid).await;
    let draft = config(vec![
        sector(PrizeDraft::Days { days: 5 }, 1),
        sector(PrizeDraft::Days { days: 7 }, 1),
    ]);
    save(&ctx, &draft, None).await.unwrap();
    core.slow_days_ms
        .store(400, std::sync::atomic::Ordering::SeqCst);
    let dropped = tokio::time::timeout(
        StdDuration::from_millis(150),
        spin(&ctx, player, Uuid::new_v4(), None),
    )
    .await;
    assert!(dropped.is_err());
    core.slow_days_ms
        .store(0, std::sync::atomic::Ordering::SeqCst);
    let mut state = String::new();
    for _ in 0..100 {
        let mut conn = db.store.conn().await.unwrap();
        state = sqlx::query_scalar("SELECT state FROM roulette_spins WHERE client_id = $1")
            .bind(player.0)
            .fetch_one(conn.conn())
            .await
            .unwrap();
        drop(conn);
        if state != "issuing" {
            break;
        }
        tokio::time::sleep(StdDuration::from_millis(20)).await;
    }
    assert_eq!(state, "issued");
    assert!(core.days().iter().any(|(s, _, _)| *s == sub));
    db.cleanup().await;
}

#[tokio::test]
async fn подписка_по_промо_ссылке_не_считается_оплаченной() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let mut draft = config(vec![
        sector(PrizeDraft::Balance { amount: "1".into() }, 1),
        sector(PrizeDraft::Empty, 1),
    ]);
    draft.free_for = FreeFor::Paid;
    save(&ctx, &draft, None).await.unwrap();
    let mut ready = Vec::new();
    for kind in [
        SubscriptionKind::Paid,
        SubscriptionKind::Gift,
        SubscriptionKind::Promo,
        SubscriptionKind::Manual,
        SubscriptionKind::Custom,
        SubscriptionKind::Trial,
    ] {
        let holder = client(&db.store).await;
        live_sub(&db.store, holder, kind).await;
        ready.push(state(&ctx, holder).await.unwrap().spins.free_ready);
    }
    assert_eq!(ready, [true, true, false, false, false, false]);
    db.cleanup().await;
}

fn utc(raw: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(raw)
        .unwrap()
        .with_timezone(&Utc)
}

fn daily(zone: &str) -> ConfigDraft {
    ConfigDraft {
        free_every_days: Some(1),
        free_mode: Some(FreeMode::Daily),
        free_zone: Some(zone.into()),
        ..wheel()
    }
}

async fn spun_at(store: &Store, owner: ClientId, at: &str) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query("UPDATE roulette_spins SET created_at = $2 WHERE client_id = $1")
        .bind(owner.0)
        .bind(utc(at))
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn next_after(ctx: &ModuleContext, at: &str, version: i32) -> DateTime<Utc> {
    let mut conn = ctx.store.conn().await.unwrap();
    let (config, ..) = load(&mut conn).await.unwrap();
    let last = store::LastFree {
        created_at: utc(at),
        config_version: version,
    };
    free_again(&mut conn, &config, config.every_days().unwrap(), &last)
        .await
        .unwrap()
}

#[tokio::test]
async fn новые_сутки_начинаются_в_полночь_выбранного_пояса() {
    let Some(db) = test_store().await else {
        return;
    };
    let mut conn = db.store.conn().await.unwrap();
    for (zone, last, next) in [
        (
            "Europe/Moscow",
            "2026-12-17T20:55:00Z",
            "2026-12-17T21:00:00Z",
        ),
        (
            "Europe/Moscow",
            "2026-12-17T21:00:00Z",
            "2026-12-18T21:00:00Z",
        ),
        (
            "Europe/Moscow",
            "2026-12-17T21:01:00Z",
            "2026-12-18T21:00:00Z",
        ),
        (
            "Asia/Vladivostok",
            "2026-12-17T13:59:59Z",
            "2026-12-17T14:00:00Z",
        ),
        (
            "Asia/Kolkata",
            "2026-12-17T18:00:00Z",
            "2026-12-17T18:30:00Z",
        ),
        (
            "Europe/Berlin",
            "2026-03-28T22:30:00Z",
            "2026-03-28T23:00:00Z",
        ),
        (
            "Europe/Berlin",
            "2026-03-28T23:30:00Z",
            "2026-03-29T22:00:00Z",
        ),
        (
            "Europe/Berlin",
            "2026-10-24T22:30:00Z",
            "2026-10-25T23:00:00Z",
        ),
        (
            "America/Havana",
            "2026-03-07T17:00:00Z",
            "2026-03-08T05:00:00Z",
        ),
        (
            "America/Havana",
            "2025-11-01T16:00:00Z",
            "2025-11-02T04:00:00Z",
        ),
        (
            "America/Havana",
            "2025-11-02T04:30:00Z",
            "2025-11-03T05:00:00Z",
        ),
    ] {
        assert_eq!(
            store::next_midnight(&mut conn, utc(last), &[zone])
                .await
                .unwrap(),
            Some(utc(next)),
            "{zone} после {last}"
        );
    }
    assert!(
        store::zone_exists(&mut conn, "Europe/Moscow")
            .await
            .unwrap()
    );
    assert!(
        !store::zone_exists(&mut conn, "Europe/Nowhere")
            .await
            .unwrap()
    );
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn смена_режима_и_пояса_не_даёт_вторую_попытку_за_те_же_сутки() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let late = "2026-12-17T20:55:00Z";
    let early = "2026-12-17T21:30:00Z";
    save(&ctx, &wheel(), None).await.unwrap();
    assert_eq!(
        next_after(&ctx, late, 1).await,
        utc(late) + Duration::days(7)
    );
    save(&ctx, &daily("Europe/Moscow"), None).await.unwrap();
    assert_eq!(next_after(&ctx, late, 1).await, utc("2026-12-17T21:00:00Z"));
    assert_eq!(
        next_after(&ctx, early, 2).await,
        utc("2026-12-18T21:00:00Z")
    );
    let moved = save(&ctx, &daily("UTC"), None).await.unwrap();
    assert_eq!(moved.config.past_zones.len(), 1);
    assert_eq!(moved.config.past_zones[0].zone, "Europe/Moscow");
    assert_eq!(
        next_after(&ctx, early, 1).await,
        utc("2026-12-18T21:00:00Z")
    );
    assert_eq!(
        next_after(&ctx, early, 2).await,
        utc("2026-12-18T21:00:00Z")
    );
    assert_eq!(
        next_after(&ctx, early, 3).await,
        utc("2026-12-18T00:00:00Z")
    );
    save(&ctx, &daily("America/New_York"), None).await.unwrap();
    save(&ctx, &daily("UTC"), None).await.unwrap();
    assert_eq!(
        next_after(&ctx, early, 2).await,
        utc("2026-12-18T21:00:00Z")
    );
    let mut every_day = wheel();
    every_day.free_every_days = Some(1);
    every_day.free_mode = Some(FreeMode::Interval);
    save(&ctx, &every_day, None).await.unwrap();
    assert_eq!(
        next_after(&ctx, early, 2).await,
        utc(early) + Duration::days(1)
    );
    let long_day = "2026-10-24T22:30:00Z";
    save(&ctx, &daily("Europe/Berlin"), None).await.unwrap();
    save(&ctx, &every_day, None).await.unwrap();
    assert_eq!(
        next_after(&ctx, long_day, 7).await,
        utc("2026-10-25T23:00:00Z")
    );
    db.cleanup().await;
}

#[tokio::test]
async fn режим_раз_в_сутки_помнит_прежний_интервал() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let player = client(&db.store).await;
    let mut draft = daily("Europe/Moscow");
    draft.free_every_days = Some(7);
    let saved = save(&ctx, &draft, None).await.unwrap();
    assert_eq!(saved.config.free_every_days, Some(7));
    let shown = state(&ctx, player).await.unwrap();
    assert_eq!(shown.free_every_days, Some(1));
    spin(&ctx, player, Uuid::new_v4(), None).await.unwrap();
    spun_at(&db.store, player, "2026-12-01T20:59:00Z").await;
    assert!(state(&ctx, player).await.unwrap().spins.free_ready);
    draft.free_every_days = Some(FREE_EVERY_MAX + 1);
    let saved = save(&ctx, &draft, None).await.unwrap();
    assert_eq!(saved.config.free_every_days, Some(FREE_EVERY_MAX));
    db.cleanup().await;
}

#[tokio::test]
async fn ежедневное_вращение_одно_на_сутки_даже_при_одновременных_запросах() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let player = client(&db.store).await;
    save(&ctx, &daily("Europe/Moscow"), None).await.unwrap();
    let before = state(&ctx, player).await.unwrap();
    assert_eq!(before.free_mode, FreeMode::Daily);
    assert_eq!(before.free_zone.as_deref(), Some("Europe/Moscow"));
    assert_eq!(before.free_every_days, Some(1));
    let (one, two) = tokio::join!(
        spin(&ctx, player, Uuid::new_v4(), None),
        spin(&ctx, player, Uuid::new_v4(), None)
    );
    assert_eq!(usize::from(one.is_ok()) + usize::from(two.is_ok()), 1);
    let after = state(&ctx, player).await.unwrap();
    assert!(!after.spins.free_ready);
    let mut conn = db.store.conn().await.unwrap();
    let last = store::last_free(&mut conn, player).await.unwrap().unwrap();
    let midnight = store::next_midnight(&mut conn, last.created_at, &["Europe/Moscow"])
        .await
        .unwrap();
    drop(conn);
    assert_eq!(after.spins.free_next_at, midnight);
    spun_at(&db.store, player, "2026-12-01T20:59:00Z").await;
    assert!(state(&ctx, player).await.unwrap().spins.free_ready);
    db.cleanup().await;
}

#[tokio::test]
async fn шансы_скрываются_только_по_настройке_и_не_уходят_клиенту() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let player = client(&db.store).await;
    let mut draft = wheel();
    let open = save(&ctx, &draft, None).await.unwrap();
    assert!(open.config.show_chances);
    assert_eq!(open.config.free_mode, FreeMode::Interval);
    let seen = serde_json::to_value(state(&ctx, player).await.unwrap()).unwrap();
    assert!(seen["sectors"][0]["chance"].is_number());
    assert!(seen["sectors"][0]["weight"].is_number());
    draft.show_chances = Some(false);
    let hidden = save(&ctx, &draft, None).await.unwrap();
    assert!(hidden.sectors.iter().any(|s| s.chance > 0.0));
    assert_eq!(hidden.config.sectors, open.config.sectors);
    let spun = spin(&ctx, player, Uuid::new_v4(), None).await.unwrap();
    for shown in [
        serde_json::to_value(state(&ctx, player).await.unwrap()).unwrap(),
        serde_json::to_value(&spun).unwrap()["state"].clone(),
    ] {
        for sector in shown["sectors"].as_array().unwrap() {
            assert!(sector["chance"].is_null(), "{sector}");
            assert!(sector["weight"].is_null(), "{sector}");
        }
    }
    draft.show_chances = None;
    let kept = save(&ctx, &draft, None).await.unwrap();
    assert!(!kept.config.show_chances);
    db.cleanup().await;
}

#[tokio::test]
async fn прежние_настройки_рулетки_работают_без_новых_полей() {
    let Some(db) = test_store().await else {
        return;
    };
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Usd);
    let player = client(&db.store).await;
    let mut conn = db.store.conn().await.unwrap();
    store::save_config(
        &mut conn,
        &serde_json::json!({
            "sectors": [
                { "prize": { "kind": "empty" }, "weight": 1 },
                { "prize": { "kind": "empty" }, "weight": 3 }
            ],
            "free_every_days": 5,
            "free_for": "all",
            "per_purchase": false,
            "purchase_min": null,
            "budget": { "period": "month", "balance": null, "days": null, "promos": null }
        }),
        None,
    )
    .await
    .unwrap();
    drop(conn);
    let first = spin(&ctx, player, Uuid::new_v4(), None).await.unwrap();
    assert_eq!(first.state.free_mode, FreeMode::Interval);
    assert_eq!(first.state.free_zone, None);
    assert_eq!(first.state.sectors[1].chance, Some(75.0));
    assert_eq!(
        first.state.spins.free_next_at,
        Some(first.spin.at + Duration::days(5))
    );
    let unknown = save(&ctx, &daily("Europe/Nowhere"), None)
        .await
        .unwrap_err();
    assert!(unknown.to_string().contains("часового пояса"), "{unknown}");
    let mut nowhere = daily("UTC");
    nowhere.free_zone = None;
    let missing = save(&ctx, &nowhere, None).await.unwrap_err();
    assert!(missing.to_string().contains("часовой пояс"), "{missing}");
    db.cleanup().await;
}
