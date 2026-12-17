use super::*;
use crate::checkout::testkit::*;
use sn_domain::paging::PageRequest;
use sn_store::{BalanceItemStatus as Status, BalanceProblem as Problem, balance_audit};

const OWNER: AdminId = AdminId(1);

async fn owner(kit: &Kit) {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query(
        "INSERT INTO admins (id, email, password_hash, role) OVERRIDING SYSTEM VALUE \
         VALUES (1, 'owner@example.com', 'x', 'owner') ON CONFLICT DO NOTHING",
    )
    .execute(conn.conn())
    .await
    .unwrap();
}

fn ask(ids: &[ClientId], minor: i64, notify: bool) -> BulkBalance {
    BulkBalance {
        operation_id: Uuid::new_v4(),
        ids: ids.to_vec(),
        delta: Money::new(minor, Currency::Usd),
        reason: " Компенсация за перебои ".into(),
        notify,
    }
}

async fn run(kit: &Kit, request: &BulkBalance) -> BalanceReport {
    let clients = kit.services.clients();
    clients
        .start_balance_operation(request, OWNER)
        .await
        .unwrap();
    clients
        .run_balance_operation(request.operation_id)
        .await
        .unwrap();
    clients
        .balance_operation(request.operation_id)
        .await
        .unwrap()
}

async fn undo(kit: &Kit, id: Uuid) -> BalanceReport {
    let clients = kit.services.clients();
    clients.undo_balance_operation(id, OWNER).await.unwrap();
    clients.run_balance_operation(id).await.unwrap();
    clients.balance_operation(id).await.unwrap()
}

fn rows(report: &BalanceReport) -> Vec<(ClientId, Status, Option<Problem>, Option<i64>)> {
    report
        .clients
        .as_ref()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row.client.client_id,
                row.status,
                row.problem,
                row.balance.map(|money| money.minor),
            )
        })
        .collect()
}

async fn letters(kit: &Kit) -> Vec<(ClientId, String)> {
    let mut sent: Vec<_> = jobs(&kit.services)
        .await
        .into_iter()
        .filter_map(|job| match job {
            JobPayload::Notify {
                client_id,
                template,
                ..
            } if template.starts_with("balance_admin_") => Some((client_id, template)),
            _ => None,
        })
        .collect();
    sent.sort_by_key(|(client_id, _)| client_id.0);
    sent
}

async fn spend(kit: &Kit, id: ClientId, minor: i64) {
    let mut tx = kit.services.store().begin().await.unwrap();
    tx.ledger()
        .append(&NewLedgerEntry {
            client_id: id,
            wallet: Wallet::Main,
            amount: Money::new(-minor, Currency::Usd),
            kind: LedgerKind::Purchase,
            order_id: None,
            payment_id: None,
            admin_id: None,
            comment: None,
            idempotency_key: Some(format!("test:{}", Uuid::new_v4())),
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn повтор_запроса_и_задачи_начисляет_один_раз() {
    let Some(kit) = kit().await else { return };
    owner(&kit).await;
    let first = client(&kit.services, 8_001).await;
    let second = client(&kit.services, 8_002).await;
    credit(&kit.services, second, 500).await;
    let clients = kit.services.clients();
    let request = ask(&[first, second, first], 1_000, true);

    let started = clients
        .start_balance_operation(&request, OWNER)
        .await
        .unwrap();
    assert!(started.running);
    assert_eq!(started.counts.waiting, 2);
    assert_eq!(started.reason, "Компенсация за перебои");
    assert_eq!(balance(&kit.services, first).await, 0);

    let (one, two) = tokio::join!(
        clients.run_balance_operation(request.operation_id),
        clients.run_balance_operation(request.operation_id),
    );
    one.unwrap();
    two.unwrap();
    let again = run(&kit, &request).await;
    assert!(!again.running);
    assert_eq!(
        rows(&again),
        vec![
            (first, Status::Done, None, Some(1_000)),
            (second, Status::Done, None, Some(1_500)),
        ]
    );
    assert_eq!(balance(&kit.services, first).await, 1_000);
    assert_eq!(balance(&kit.services, second).await, 1_500);
    assert_eq!(
        letters(&kit).await,
        vec![
            (first, TEMPLATE_BALANCE_CREDIT.to_string()),
            (second, TEMPLATE_BALANCE_CREDIT.to_string()),
        ]
    );

    for changed in [
        BulkBalance {
            delta: Money::new(2_000, Currency::Usd),
            ..request.clone()
        },
        BulkBalance {
            ids: vec![first, ClientId(999_999)],
            ..request.clone()
        },
        BulkBalance {
            notify: false,
            ..request.clone()
        },
    ] {
        let err = clients
            .start_balance_operation(&changed, OWNER)
            .await
            .unwrap_err();
        assert_eq!(err.code(), BALANCE_REUSED);
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn одинаковые_запросы_разом_создают_одну_операцию() {
    let Some(kit) = kit().await else { return };
    owner(&kit).await;
    let id = client(&kit.services, 8_011).await;
    let request = ask(&[id], 700, false);
    let clients = kit.services.clients();
    let (a, b, c) = tokio::join!(
        clients.start_balance_operation(&request, OWNER),
        clients.start_balance_operation(&request, OWNER),
        clients.start_balance_operation(&request, OWNER),
    );
    for report in [a, b, c] {
        assert_eq!(report.unwrap().id, request.operation_id);
    }
    clients
        .run_balance_operation(request.operation_id)
        .await
        .unwrap();
    assert_eq!(balance(&kit.services, id).await, 700);
    assert!(letters(&kit).await.is_empty(), "без галочки не пишем");
    assert_eq!(clients.balance_operations().await.unwrap().len(), 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn списание_не_уводит_в_минус_и_отчёт_называет_причину() {
    let Some(kit) = kit().await else { return };
    owner(&kit).await;
    let rich = client(&kit.services, 8_101).await;
    credit(&kit.services, rich, 5_000).await;
    let exact = client(&kit.services, 8_102).await;
    credit(&kit.services, exact, 1_000).await;
    let poor = client(&kit.services, 8_103).await;
    credit(&kit.services, poor, 300).await;
    let empty = client(&kit.services, 8_104).await;
    let left = client(&kit.services, 8_105).await;
    credit(&kit.services, left, 5_000).await;
    let ids = [rich, exact, poor, empty, left, ClientId(999_999)];

    let clients = kit.services.clients();
    let preview = clients
        .balance_preview(&ids, Money::new(-1_000, Currency::Usd))
        .await
        .unwrap();
    assert_eq!(preview.missing, 1);
    assert_eq!(
        preview
            .clients
            .iter()
            .map(|row| (
                row.client.client_id,
                row.balance.minor,
                row.after.map(|after| after.minor),
                row.in_bot
            ))
            .collect::<Vec<_>>(),
        vec![
            (rich, 5_000, Some(4_000), true),
            (exact, 1_000, Some(0), true),
            (poor, 300, None, true),
            (empty, 0, None, true),
            (left, 5_000, Some(4_000), true),
        ]
    );

    let request = ask(&ids, -1_000, true);
    clients
        .start_balance_operation(&request, OWNER)
        .await
        .unwrap();
    clients.delete(left, Actor::Admin(OWNER)).await.unwrap();
    let report = run(&kit, &request).await;
    assert_eq!(
        report.missing, 2,
        "удалённый считается вместе с ненайденным"
    );
    assert_eq!(
        rows(&report),
        vec![
            (rich, Status::Done, None, Some(4_000)),
            (exact, Status::Done, None, Some(0)),
            (poor, Status::Skipped, Some(Problem::NotEnough), Some(300)),
            (empty, Status::Skipped, Some(Problem::NotEnough), Some(0)),
        ]
    );
    assert_eq!(balance(&kit.services, poor).await, 300);
    assert_eq!(
        letters(&kit).await,
        vec![
            (rich, TEMPLATE_BALANCE_DEBIT.to_string()),
            (exact, TEMPLATE_BALANCE_DEBIT.to_string()),
        ]
    );

    let back = undo(&kit, request.operation_id).await;
    assert_eq!(back.counts.undone, 2);
    assert_eq!(back.counts.skipped, 2);
    assert_eq!(balance(&kit.services, rich).await, 5_000);
    assert_eq!(balance(&kit.services, exact).await, 1_000);
    assert_eq!(balance(&kit.services, poor).await, 300);
    assert!(letters(&kit).await.is_empty(), "об отмене клиенту не пишем");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отмена_не_трогает_потратившего_и_повторяется_после_пополнения() {
    let Some(kit) = kit().await else { return };
    owner(&kit).await;
    let saved = client(&kit.services, 8_201).await;
    let spent = client(&kit.services, 8_202).await;
    let request = ask(&[saved, spent], 1_000, false);
    run(&kit, &request).await;
    spend(&kit, spent, 400).await;

    let back = undo(&kit, request.operation_id).await;
    assert!(!back.running);
    assert_eq!(back.undone_by.as_deref(), Some("owner@example.com"));
    assert_eq!(
        rows(&back),
        vec![
            (saved, Status::Undone, None, Some(0)),
            (spent, Status::Stuck, Some(Problem::NotEnough), Some(600)),
        ]
    );
    assert_eq!(balance(&kit.services, spent).await, 600);

    credit(&kit.services, spent, 900).await;
    let again = undo(&kit, request.operation_id).await;
    assert_eq!(
        rows(&again),
        vec![
            (saved, Status::Undone, None, Some(0)),
            (spent, Status::Undone, None, Some(500)),
        ]
    );
    undo(&kit, request.operation_id).await;
    run(&kit, &request).await;
    assert_eq!(balance(&kit.services, saved).await, 0);
    assert_eq!(balance(&kit.services, spent).await, 500);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отмена_до_выполнения_никому_не_начисляет() {
    let Some(kit) = kit().await else { return };
    owner(&kit).await;
    let id = client(&kit.services, 8_301).await;
    let request = ask(&[id], 1_000, true);
    let clients = kit.services.clients();
    clients
        .start_balance_operation(&request, OWNER)
        .await
        .unwrap();
    let back = undo(&kit, request.operation_id).await;
    assert_eq!(rows(&back), vec![(id, Status::Cancelled, None, None)]);
    assert_eq!(balance(&kit.services, id).await, 0);
    assert!(letters(&kit).await.is_empty());
    let err = clients
        .undo_balance_operation(Uuid::new_v4(), OWNER)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "not_found");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn история_показывает_операцию_один_раз_и_только_с_правом_денег() {
    let Some(kit) = kit().await else { return };
    owner(&kit).await;
    let id = client(&kit.services, 8_401).await;
    let request = ask(&[id], 1_000, false);
    run(&kit, &request).await;
    undo(&kit, request.operation_id).await;
    kit.services
        .clients()
        .adjust_balance(
            id,
            Money::new(200, Currency::Usd),
            "вручную",
            OWNER,
            "одиночная",
        )
        .await
        .unwrap();

    let mut conn = kit.services.store().conn().await.unwrap();
    let page = PageRequest {
        after: None,
        limit: 50,
    };
    let seen = |money: bool, items: Vec<sn_store::ClientHistoryItem>| {
        let mut audit = Vec::new();
        let mut balance_events = 0;
        for item in items {
            match item.entry {
                ClientHistoryEntry::Audit(record) => audit.push(record.action),
                ClientHistoryEntry::Event(event)
                    if matches!(event.event, DomainEvent::BalanceChanged { .. }) =>
                {
                    balance_events += 1;
                }
                _ => {}
            }
        }
        audit.retain(|action| balance_audit::ALL.contains(&action.as_str()));
        (money, audit, balance_events)
    };
    let full = conn.clients().history(id, page, true).await.unwrap().items;
    assert_eq!(
        seen(true, full),
        (
            true,
            vec![
                balance_audit::CREDIT_UNDONE.to_string(),
                balance_audit::CREDITED.to_string()
            ],
            1
        )
    );
    let closed = conn.clients().history(id, page, false).await.unwrap().items;
    assert_eq!(seen(false, closed), (false, Vec::new(), 0));
    drop(conn);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn неверные_сумма_причина_и_список_не_запускаются() {
    let Some(kit) = kit().await else { return };
    owner(&kit).await;
    let id = client(&kit.services, 8_501).await;
    let clients = kit.services.clients();
    let good = ask(&[id], 100, false);
    let cases = [
        (
            BulkBalance {
                ids: Vec::new(),
                ..good.clone()
            },
            BULK_LIMIT,
        ),
        (
            BulkBalance {
                ids: (1..=BALANCE_BATCH_MAX as i64 + 1).map(ClientId).collect(),
                ..good.clone()
            },
            BULK_LIMIT,
        ),
        (
            BulkBalance {
                ids: vec![ClientId(999_999)],
                ..good.clone()
            },
            "balance.nobody",
        ),
        (
            BulkBalance {
                delta: Money::zero(Currency::Usd),
                ..good.clone()
            },
            "balance.amount",
        ),
        (
            BulkBalance {
                delta: Money::new(i64::MIN, Currency::Usd),
                ..good.clone()
            },
            "balance.amount",
        ),
        (
            BulkBalance {
                delta: Money::new(100, Currency::Rub),
                ..good.clone()
            },
            "balance.currency",
        ),
        (
            BulkBalance {
                reason: "  ".into(),
                ..good.clone()
            },
            "balance.reason",
        ),
        (
            BulkBalance {
                reason: "я".repeat(301),
                ..good.clone()
            },
            "balance.reason",
        ),
    ];
    for (request, code) in cases {
        let err = clients
            .start_balance_operation(&request, OWNER)
            .await
            .unwrap_err();
        assert_eq!(err.code(), code);
    }
    assert!(clients.balance_operations().await.unwrap().is_empty());
    assert_eq!(balance(&kit.services, id).await, 0);
    kit.db.cleanup().await;
}
