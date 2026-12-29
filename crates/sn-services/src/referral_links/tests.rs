use super::*;
use crate::checkout::testkit::{Kit, kit, kit_with};
use sn_domain::client::{RegistrationSource, TelegramProfile};
use sn_domain::ids::{PaymentId, PeriodId, TariffId};
use sn_domain::money::{Amount, PayCurrency};
use sn_domain::order::{NewOrder, OrderKind, PurchaseIntent};
use sn_domain::payment::{NewPayment, PaymentStatus, ProviderId};
use sn_domain::pricing::{Quote, QuoteLine, QuoteLineKind};
use sn_domain::settings::keys;
use sn_modules::catalog::referral::{self, ReferralModule};
use sn_store::AuditRecord;
use std::sync::Arc;

async fn owner(kit: &Kit) -> Actor {
    Actor::Admin(
        kit.services
            .auth()
            .upsert_owner("owner@example.com", "очень-надёжный-пароль")
            .await
            .unwrap()
            .0,
    )
}

async fn person(kit: &Kit, telegram_id: i64, name: &str, start: Option<&str>) -> ClientId {
    let profile = TelegramProfile {
        id: telegram_id,
        username: Some(format!("u{telegram_id}")),
        first_name: Some(name.into()),
        last_name: None,
        language_code: Some("ru".into()),
        is_premium: false,
    };
    kit.services
        .clients()
        .ensure_telegram(&profile, RegistrationSource::Bot, start)
        .await
        .unwrap()
        .0
        .id
}

async fn referrer_of(kit: &Kit, client: ClientId) -> Option<i64> {
    sqlx::query_scalar("SELECT referrer_id FROM referral_links WHERE client_id = $1")
        .bind(client.0)
        .fetch_optional(kit.services.store().pool())
        .await
        .unwrap()
}

async fn audits(kit: &Kit, client: ClientId) -> Vec<AuditRecord> {
    let mut conn = kit.services.store().conn().await.unwrap();
    let mut found: Vec<AuditRecord> = conn
        .audit()
        .for_entity("client", client.0, 50)
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.action.starts_with("client.referrer_"))
        .collect();
    found.sort_by_key(|r| r.id);
    found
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

async fn paid(kit: &Kit, payer: ClientId, amount: Amount) -> PaymentId {
    let total = amount.as_money().unwrap();
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        let order = conn
            .orders()
            .create(&NewOrder {
                client_id: payer,
                subscription_id: None,
                kind: OrderKind::New,
                intent: PurchaseIntent::Subscription {
                    tariff_id: TariffId(1),
                    period_id: PeriodId(1),
                    extra_devices: 0,
                    target: None,
                },
                quote: quote(total),
                snapshot: None,
            })
            .await
            .unwrap();
        let payment = conn
            .payments()
            .create(&NewPayment {
                order_id: order.id,
                client_id: payer,
                provider: ProviderId::from("testpay"),
                till: Default::default(),
                method: None,
                amount,
                expires_at: None,
            })
            .await
            .unwrap();
        conn.payments()
            .transition(
                payment.id,
                PaymentStatus::Paid,
                Some(&format!("tx-{}", payment.id)),
                None,
            )
            .await
            .unwrap()
            .payment()
            .id
    }
}

async fn pay(kit: &Kit, payer: ClientId, minor: i64) -> PaymentId {
    let amount = Amount::new(minor, PayCurrency::from(kit.services.settings().currency));
    let payment = paid(kit, payer, amount).await;
    referral::accrue(
        &kit.services.module_context(),
        payment,
        payer,
        amount,
        &ProviderId::from("testpay"),
    )
    .await
    .unwrap();
    payment
}

async fn credits(kit: &Kit, referrer: ClientId) -> i64 {
    sqlx::query_scalar(
        "SELECT COALESCE(sum(amount_minor), 0)::bigint FROM referral_credits WHERE referrer_id = $1",
    )
    .bind(referrer.0)
    .fetch_one(kit.services.store().pool())
    .await
    .unwrap()
}

fn code(err: ServiceError) -> &'static str {
    match err {
        ServiceError::Rejected { code, .. } => code,
        other => panic!("ожидался отказ, пришло {other:?}"),
    }
}

#[tokio::test]
async fn назначить_сменить_и_убрать_пригласившего_пишет_журнал() {
    let Some(kit) = kit().await else { return };
    let actor = owner(&kit).await;
    let ops = kit.services.referral_links();
    let alice = person(&kit, 7_100_001, "Алиса", None).await;
    let boris = person(&kit, 7_100_002, "Борис", None).await;
    let client = person(&kit, 7_100_003, "Вера", None).await;

    let set = ops.set_referrer(client, alice, actor).await.unwrap();
    assert!(set.changed);
    assert_eq!(referrer_of(&kit, client).await, Some(alice.0));
    let again = ops.set_referrer(client, alice, actor).await.unwrap();
    assert!(!again.changed);
    assert_eq!(audits(&kit, client).await.len(), 1);

    ops.set_referrer(client, boris, actor).await.unwrap();
    assert_eq!(referrer_of(&kit, client).await, Some(boris.0));
    ops.remove_referrer(client, None, actor).await.unwrap();
    assert_eq!(referrer_of(&kit, client).await, None);
    let gone = ops.remove_referrer(client, None, actor).await.unwrap();
    assert!(!gone.changed);

    let records = audits(&kit, client).await;
    let actions: Vec<&str> = records.iter().map(|r| r.action.as_str()).collect();
    assert_eq!(
        actions,
        [
            "client.referrer_set",
            "client.referrer_set",
            "client.referrer_removed"
        ]
    );
    assert!(records.iter().all(|r| r.actor_kind == "admin"));
    let first = &records[0].details;
    assert!(first["from"]["referrer"].is_null(), "{first}");
    assert_eq!(
        first["to"]["referrer"],
        format!("Алиса · @u7100001 · №{}", alice.0)
    );
    assert_eq!(first["referrer_id"], alice.0);
    assert_eq!(
        first["invitee"],
        format!("Вера · @u7100003 · №{}", client.0)
    );
    let changed = &records[1].details;
    assert_eq!(
        changed["from"]["referrer"],
        format!("Алиса · @u7100001 · №{}", alice.0)
    );
    assert_eq!(
        changed["to"]["referrer"],
        format!("Борис · @u7100002 · №{}", boris.0)
    );
    assert_eq!(changed["previous_referrer_id"], alice.0);
    assert_eq!(
        crate::audit_journal::title_for(&records[1].action, changed),
        "Сменён пригласивший"
    );
    assert_eq!(
        crate::audit_journal::title_for(&records[0].action, first),
        "Назначен пригласивший"
    );
    let removed = &records[2].details;
    assert_eq!(
        removed["from"]["referrer"],
        format!("Борис · @u7100002 · №{}", boris.0)
    );
    assert!(removed["to"]["referrer"].is_null());
    assert_eq!(removed["previous_referrer_id"], boris.0);
}

#[tokio::test]
async fn нельзя_назначить_самого_клиента_круг_и_удалённого() {
    let Some(kit) = kit().await else { return };
    let actor = owner(&kit).await;
    let ops = kit.services.referral_links();
    let ids = [7_200_001, 7_200_002, 7_200_003, 7_200_004, 7_200_005];
    let mut chain = Vec::new();
    for (n, id) in ids.into_iter().enumerate() {
        chain.push(person(&kit, id, &format!("Звено {n}"), None).await);
    }
    for pair in chain.windows(2) {
        ops.set_referrer(pair[1], pair[0], actor).await.unwrap();
    }
    let top = chain[0];
    let bottom = chain[4];

    let itself = ops.set_referrer(top, top, actor).await.unwrap_err();
    assert_eq!(code(itself), SELF);
    let direct = ops.set_referrer(top, chain[1], actor).await.unwrap_err();
    assert_eq!(code(direct), CYCLE);
    let deep = ops.set_referrer(top, bottom, actor).await.unwrap_err();
    assert_eq!(code(deep), CYCLE);
    assert_eq!(referrer_of(&kit, top).await, None);
    ops.set_referrer(bottom, top, actor).await.unwrap();
    assert_eq!(referrer_of(&kit, bottom).await, Some(top.0));

    let ghost = person(&kit, 7_200_009, "Удалённый", None).await;
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.clients().soft_delete(ghost).await.unwrap();
    }
    let deleted = ops.set_referrer(chain[2], ghost, actor).await.unwrap_err();
    assert_eq!(code(deleted), UNKNOWN);
    let missing = ops
        .set_referrer(chain[2], ClientId(9_999_999), actor)
        .await
        .unwrap_err();
    assert_eq!(code(missing), UNKNOWN);
    assert_eq!(referrer_of(&kit, chain[2]).await, Some(chain[1].0));
}

#[tokio::test]
async fn параллельные_правки_не_замыкают_круг() {
    let Some(kit) = kit().await else { return };
    let actor = owner(&kit).await;
    for round in 0..5_i64 {
        let a = person(&kit, 7_300_000 + round * 10, "А", None).await;
        let b = person(&kit, 7_300_001 + round * 10, "Б", None).await;
        let ops = kit.services.referral_links();
        let (first, second) =
            tokio::join!(ops.set_referrer(a, b, actor), ops.set_referrer(b, a, actor));
        let done = [first.is_ok(), second.is_ok()];
        assert_eq!(done.iter().filter(|ok| **ok).count(), 1, "{done:?}");
        let refused = first.err().or(second.err()).unwrap();
        assert_eq!(code(refused), CYCLE);
    }
}

#[tokio::test]
async fn отвязать_можно_только_своего_приглашённого() {
    let Some(kit) = kit().await else { return };
    let actor = owner(&kit).await;
    let ops = kit.services.referral_links();
    let alice = person(&kit, 7_400_001, "Алиса", None).await;
    let boris = person(&kit, 7_400_002, "Борис", None).await;
    let client = person(&kit, 7_400_003, "Вера", None).await;
    ops.set_referrer(client, boris, actor).await.unwrap();

    let foreign = ops
        .remove_referrer(client, Some(alice), actor)
        .await
        .unwrap_err();
    assert_eq!(code(foreign), NOT_INVITED);
    assert_eq!(referrer_of(&kit, client).await, Some(boris.0));

    let done = ops
        .remove_referrer(client, Some(boris), actor)
        .await
        .unwrap();
    assert!(done.changed);
    assert_eq!(referrer_of(&kit, client).await, None);
    let again = ops
        .remove_referrer(client, Some(boris), actor)
        .await
        .unwrap();
    assert!(!again.changed);
    let records = audits(&kit, client).await;
    assert_eq!(records.last().unwrap().action, "client.referrer_removed");
    assert_eq!(
        records.last().unwrap().details["previous_referrer_id"],
        boris.0
    );
}

#[tokio::test]
async fn ручная_привязка_датируется_регистрацией_и_помнит_кто_привязал() {
    let Some(kit) = kit().await else { return };
    let actor = owner(&kit).await;
    let alice = person(&kit, 7_500_001, "Алиса", None).await;
    let client = person(&kit, 7_500_002, "Вера", None).await;
    sqlx::query("UPDATE clients SET created_at = now() - interval '40 days' WHERE id = $1")
        .bind(client.0)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    kit.services
        .referral_links()
        .set_referrer(client, alice, actor)
        .await
        .unwrap();
    let (linked_same, set_recent, set_by): (bool, bool, Option<i64>) = sqlx::query_as(
        "SELECT l.created_at = c.created_at, l.set_at > now() - interval '1 minute', l.set_by \
         FROM referral_links l JOIN clients c ON c.id = l.client_id WHERE l.client_id = $1",
    )
    .bind(client.0)
    .fetch_one(kit.services.store().pool())
    .await
    .unwrap();
    assert!(linked_same);
    assert!(set_recent);
    let Actor::Admin(admin) = actor else {
        unreachable!()
    };
    assert_eq!(set_by, Some(admin.0));

    let section = kit
        .services
        .referral_links()
        .section(client, SectionSees::ALL, None)
        .await
        .unwrap();
    let inviter = section.inviter.unwrap();
    assert_eq!(inviter.client.client_id, alice);
    let manual = inviter.manual.unwrap();
    assert_eq!(manual.by.as_deref(), Some("owner@example.com"));
    assert!(inviter.source.is_none() && inviter.code.is_none());
}

#[tokio::test]
async fn раздел_показывает_пригласившего_приглашённых_итоги_и_прячет_деньги() {
    let Some(kit) = kit_with(vec![Arc::new(ReferralModule)]).await else {
        return;
    };
    let actor = owner(&kit).await;
    let alice = person(&kit, 7_600_001, "Алиса", None).await;
    let invite = {
        let mut conn = kit.services.store().conn().await.unwrap();
        referral::ensure_code(&mut conn, alice).await.unwrap()
    };
    let boris = person(&kit, 7_600_002, "Борис", None).await;
    assert!(
        referral::link_by_start_param(
            &kit.services.module_context(),
            boris,
            &format!("ref_{invite}")
        )
        .await
        .unwrap()
    );
    let start = format!("s_tiktok__ref_{}", invite.to_lowercase());
    let vera = person(&kit, 7_600_003, "Вера", Some(&start)).await;
    assert!(
        referral::link_by_start_param(&kit.services.module_context(), vera, &start)
            .await
            .unwrap()
    );
    let gleb = person(&kit, 7_600_004, "Глеб", None).await;
    kit.services
        .referral_links()
        .set_referrer(gleb, alice, actor)
        .await
        .unwrap();

    let ops = kit.services.referral_links();
    let mine = ops.section(vera, SectionSees::ALL, None).await.unwrap();
    let inviter = mine.inviter.unwrap();
    assert_eq!(inviter.client.client_id, alice);
    assert_eq!(inviter.source.as_deref(), Some("bot"));
    assert_eq!(inviter.code.as_deref(), Some(invite.as_str()));
    assert!(inviter.manual.is_none());
    assert!(!inviter.blocked && !inviter.deleted);

    pay(&kit, vera, 10_000).await;
    pay(&kit, vera, 5_000).await;
    let section = ops.section(alice, SectionSees::ALL, Some(2)).await.unwrap();
    assert!(section.inviter.is_none());
    assert_eq!(section.invited_count, 3);
    let money = section.money.unwrap();
    assert_eq!(money.invited_paid, 1);
    assert_eq!(money.earned.minor, 4_500);
    assert_eq!(money.balance.minor, 4_500);
    assert_eq!(money.withdrawn.minor, 0);
    assert_eq!(section.invited.items.len(), 2);
    assert_eq!(section.invited.items[0].client.client_id, gleb);
    assert!(section.invited.items[0].manual_at.is_some());
    assert_eq!(section.invited.items[1].client.client_id, vera);
    assert_eq!(section.invited.items[1].paid, Some(true));
    assert_eq!(section.invited.items[1].bonus.unwrap().minor, 4_500);
    let next = section.invited.next.unwrap();
    let rest = ops
        .invited(alice, PageRequest::new(Some(2), Some(next)), true)
        .await
        .unwrap();
    assert_eq!(rest.items.len(), 1);
    assert_eq!(rest.items[0].client.client_id, boris);
    assert_eq!(rest.items[0].paid, Some(false));
    assert!(rest.next.is_none());

    let hidden = ops
        .section(alice, SectionSees::default(), None)
        .await
        .unwrap();
    assert!(hidden.money.is_none());
    assert!(
        hidden
            .invited
            .items
            .iter()
            .all(|i| i.paid.is_none() && i.bonus.is_none())
    );
    let json = serde_json::to_value(&hidden).unwrap();
    assert!(json.get("money").is_none(), "{json}");
    assert!(json.get("wallet").is_none(), "{json}");
    assert!(json["invited"]["items"][0].get("bonus").is_none(), "{json}");

    let purse = ops
        .section(
            alice,
            SectionSees {
                money: false,
                wallet: true,
            },
            None,
        )
        .await
        .unwrap();
    assert!(purse.money.is_none() && purse.gifts.is_none() && purse.percent.is_none());
    assert!(
        purse
            .invited
            .items
            .iter()
            .all(|i| i.paid.is_none() && i.bonus.is_none())
    );
    let wallet = purse.wallet.unwrap();
    assert_eq!(
        (
            wallet.balance.minor,
            wallet.free.minor,
            wallet.main_balance.minor
        ),
        (4_500, 4_500, 0)
    );
    let json = serde_json::to_value(&purse).unwrap();
    assert!(json.get("money").is_none(), "{json}");
    assert_eq!(json["wallet"]["balance"]["minor"], 4_500, "{json}");
    assert_eq!(
        ops.section(alice, SectionSees::ALL, None)
            .await
            .unwrap()
            .wallet,
        Some(wallet)
    );
    let json =
        serde_json::to_value(ops.section(alice, SectionSees::ALL, None).await.unwrap()).unwrap();
    assert!(json.get("gifts").is_none(), "{json}");
    assert!(json["invited"]["items"][0].get("gift").is_none(), "{json}");
}

#[tokio::test]
async fn раздел_показывает_подарки_за_друзей() {
    let Some(kit) = kit_with(vec![Arc::new(ReferralModule)]).await else {
        return;
    };
    let actor = owner(&kit).await;
    let alice = person(&kit, 7_610_001, "Алиса", None).await;
    let vera = person(&kit, 7_610_002, "Вера", None).await;
    let gleb = person(&kit, 7_610_003, "Глеб", None).await;
    let ops = kit.services.referral_links();
    for friend in [vera, gleb] {
        ops.set_referrer(friend, alice, actor).await.unwrap();
    }
    let draft = serde_json::from_value(serde_json::json!({
        "model": "gift",
        "gift": { "kind": "days", "days": 30 }
    }))
    .unwrap();
    let mut tx = kit.services.store().begin().await.unwrap();
    referral::terms::save(&mut tx, &draft, None).await.unwrap();
    tx.commit().await.unwrap();

    let empty = ops
        .section(alice, SectionSees::ALL, None)
        .await
        .unwrap()
        .gifts
        .unwrap();
    assert!(empty.on && !empty.counts.any());

    let ctx = kit.services.module_context();
    let amount = Amount::new(10_000, PayCurrency::from(kit.services.settings().currency));
    let payment = paid(&kit, vera, amount).await;
    let terms = {
        let mut conn = kit.services.store().conn().await.unwrap();
        referral::terms::at_payment(&mut conn, payment)
            .await
            .unwrap()
    };
    assert!(
        referral::rewards::earn(&ctx, payment, vera, &terms)
            .await
            .unwrap()
    );
    let section = ops.section(alice, SectionSees::ALL, None).await.unwrap();
    let gifts = section.gifts.unwrap();
    assert_eq!((gifts.counts.waiting, gifts.counts.issued), (1, 0));
    let gift_of = |id: ClientId| {
        let row = section
            .invited
            .items
            .iter()
            .find(|i| i.client.client_id == id)
            .unwrap();
        row.gift.as_ref().map(|g| g.payment_id)
    };
    assert_eq!((gift_of(vera), gift_of(gleb)), (Some(payment), None));
    assert_eq!(section.money.unwrap().earned.minor, 0);

    let hidden = ops
        .section(alice, SectionSees::default(), None)
        .await
        .unwrap();
    assert!(hidden.gifts.is_none());
    assert!(hidden.invited.items.iter().all(|i| i.gift.is_none()));
}

#[tokio::test]
async fn после_смены_старые_бонусы_остаются_а_новые_идут_новому() {
    let Some(kit) = kit_with(vec![Arc::new(ReferralModule)]).await else {
        return;
    };
    let actor = owner(&kit).await;
    let alice = person(&kit, 7_700_001, "Алиса", None).await;
    let boris = person(&kit, 7_700_002, "Борис", None).await;
    let client = person(&kit, 7_700_003, "Вера", None).await;
    let ops = kit.services.referral_links();
    ops.set_referrer(client, alice, actor).await.unwrap();
    pay(&kit, client, 10_000).await;
    assert_eq!(credits(&kit, alice).await, 3_000);

    ops.set_referrer(client, boris, actor).await.unwrap();
    pay(&kit, client, 20_000).await;
    assert_eq!(credits(&kit, alice).await, 3_000);
    assert_eq!(credits(&kit, boris).await, 6_000);
    let alice_view = ops.section(alice, SectionSees::ALL, None).await.unwrap();
    assert_eq!(alice_view.invited_count, 0);
    assert_eq!(alice_view.money.unwrap().earned.minor, 3_000);
    let boris_view = ops.section(boris, SectionSees::ALL, None).await.unwrap();
    assert_eq!(boris_view.invited.items[0].bonus.unwrap().minor, 6_000);

    ops.remove_referrer(client, None, actor).await.unwrap();
    pay(&kit, client, 10_000).await;
    assert_eq!(credits(&kit, alice).await, 3_000);
    assert_eq!(credits(&kit, boris).await, 6_000);
}

#[tokio::test]
async fn история_показывает_правку_всем_трём_клиентам() {
    let Some(kit) = kit().await else { return };
    let actor = owner(&kit).await;
    let ops = kit.services.referral_links();
    let alice = person(&kit, 7_800_001, "Алиса", None).await;
    let boris = person(&kit, 7_800_002, "Борис", None).await;
    let client = person(&kit, 7_800_003, "Вера", None).await;
    let outsider = person(&kit, 7_800_004, "Гость", None).await;
    ops.set_referrer(client, alice, actor).await.unwrap();
    ops.set_referrer(client, boris, actor).await.unwrap();

    assert_eq!(referral_lines(&kit, client).await, 2);
    assert_eq!(referral_lines(&kit, alice).await, 2);
    assert_eq!(referral_lines(&kit, boris).await, 1);
    assert_eq!(referral_lines(&kit, outsider).await, 0);
}

async fn referral_lines(kit: &Kit, id: ClientId) -> usize {
    let page = kit
        .services
        .clients()
        .history(id, PageRequest::new(Some(50), None), true)
        .await
        .unwrap();
    page.items
        .iter()
        .filter(|item| {
            matches!(
                &item.record,
                crate::clients::HistoryRecord::Audit { action, .. } if action.starts_with("client.referrer_")
            )
        })
        .count()
}

#[tokio::test]
async fn кандидаты_отмечают_самого_клиента_круг_и_текущего() {
    let Some(kit) = kit().await else { return };
    let actor = owner(&kit).await;
    let ops = kit.services.referral_links();
    let top = person(&kit, 7_900_001, "Кандидат Верх", None).await;
    let client = person(&kit, 7_900_002, "Кандидат Клиент", None).await;
    let child = person(&kit, 7_900_003, "Кандидат Друг", None).await;
    let grandchild = person(&kit, 7_900_004, "Кандидат Внук", None).await;
    let free = person(&kit, 7_900_005, "Кандидат Свободный", None).await;
    ops.set_referrer(client, top, actor).await.unwrap();
    ops.set_referrer(child, client, actor).await.unwrap();
    ops.set_referrer(grandchild, child, actor).await.unwrap();

    let found = ops.candidates(client, "Кандидат").await.unwrap();
    let refusal = |id: ClientId| {
        found
            .iter()
            .find(|c| c.client.client_id == id)
            .map(|c| c.refusal)
    };
    assert_eq!(refusal(client), Some(Some(Refusal::Itself)));
    assert_eq!(refusal(child), Some(Some(Refusal::Cycle)));
    assert_eq!(refusal(grandchild), Some(Some(Refusal::Cycle)));
    assert_eq!(refusal(top), Some(Some(Refusal::Current)));
    assert_eq!(refusal(free), Some(None));
    assert!(ops.candidates(client, "   ").await.unwrap().is_empty());
    let by_id = ops.candidates(client, &free.0.to_string()).await.unwrap();
    assert!(by_id.iter().any(|c| c.client.client_id == free));
}

#[test]
fn подпись_клиента_для_журнала() {
    let person = ClientPerson {
        client_id: ClientId(12),
        name: Some("Елена Воронова".into()),
        telegram_username: Some("lena_vo".into()),
        telegram_id: Some("5093".into()),
        email: Some("lena@example.com".into()),
    };
    assert_eq!(
        person_label(Some(&person), ClientId(12)),
        "Елена Воронова · @lena_vo · №12"
    );
    let mail_only = ClientPerson {
        telegram_username: None,
        name: None,
        ..person.clone()
    };
    assert_eq!(
        person_label(Some(&mail_only), ClientId(12)),
        "lena@example.com · №12"
    );
    assert_eq!(person_label(None, ClientId(7)), "№7");
    let telegram_only = ClientPerson {
        name: None,
        telegram_username: None,
        email: None,
        ..person
    };
    assert_eq!(
        person_label(Some(&telegram_only), ClientId(12)),
        "id 5093 · №12"
    );
}

#[test]
fn адрес_сайта_для_qr_берётся_без_пути_и_косой_черты() {
    assert_eq!(
        site_url(Some(" https://vpn.example.com/ ")),
        Some("https://vpn.example.com".into())
    );
    assert_eq!(
        site_url(Some("http://localhost:8080")),
        Some("http://localhost:8080".into())
    );
    for bad in [
        None,
        Some(""),
        Some("vpn.example.com"),
        Some("https://"),
        Some("https://vpn.example.com/cabinet"),
        Some("https://vpn.example.com?x=1"),
        Some("ftp://vpn.example.com"),
    ] {
        assert_eq!(site_url(bad), None, "{bad:?}");
    }
}

#[tokio::test]
async fn ссылки_для_qr_совпадают_с_тем_что_видит_клиент() {
    let Some(kit) = kit().await else { return };
    let ops = kit.services.referral_links();
    let alice = person(&kit, 7_300_001, "Алиса", None).await;

    let first = ops.links(alice).await.unwrap();
    assert!(first.code.len() >= 4, "{first:?}");
    assert_eq!(first.bot_link, None);
    assert_eq!(first.brand, kit.services.settings().brand_name);

    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set_as(keys::BOT_USERNAME, &"@vpn_test_bot", None)
            .await
            .unwrap();
    }
    let again = ops.links(alice).await.unwrap();
    assert_eq!(again.code, first.code);
    assert_eq!(
        again.bot_link.as_deref(),
        Some(format!("https://t.me/vpn_test_bot?start=ref_{}", first.code).as_str())
    );

    let seen = referral::overview(&kit.services.module_context(), alice)
        .await
        .unwrap();
    assert_eq!(seen.code, again.code);
    assert_eq!(seen.bot_link, again.bot_link);

    let missing = ops.links(ClientId(987_654_321)).await.unwrap_err();
    assert_eq!(missing.code(), "not_found", "{missing:?}");
}

#[tokio::test]
async fn история_называет_кто_заплатил_и_за_что_начислено() {
    use crate::clients::HistoryRecord;
    let Some(kit) = kit_with(vec![Arc::new(ReferralModule)]).await else {
        return;
    };
    let actor = owner(&kit).await;
    let ops = kit.services.referral_links();
    let top = person(&kit, 7_910_001, "Анна", None).await;
    let partner = person(&kit, 7_910_002, "Борис", None).await;
    let friend = person(&kit, 7_910_003, "Вера", None).await;
    let other = person(&kit, 7_910_004, "Глеб", None).await;
    ops.set_referrer(partner, top, actor).await.unwrap();
    ops.set_referrer(friend, partner, actor).await.unwrap();
    ops.set_referrer(other, partner, actor).await.unwrap();
    let first = pay(&kit, friend, 10_000).await;
    let second = pay(&kit, other, 10_000).await;

    let events = |page: crate::clients::HistoryPage| -> Vec<_> {
        page.items
            .into_iter()
            .filter_map(|item| match item.record {
                HistoryRecord::Event { kind, referral, .. } if kind == "balance_changed" => {
                    Some(referral)
                }
                _ => None,
            })
            .collect()
    };
    let history = async |id: ClientId, money: bool| {
        kit.services
            .clients()
            .history(id, PageRequest::new(Some(50), None), money)
            .await
            .unwrap()
    };
    let found = events(history(partner, true).await);
    assert_eq!(found.len(), 2);
    for (payer, name, payment) in [(friend, "Вера", first), (other, "Глеб", second)] {
        let credit = found
            .iter()
            .flatten()
            .find(|credit| credit.client.client_id == payer)
            .unwrap();
        assert_eq!(credit.payment.number, payment);
        assert_eq!(credit.payment.amount.minor, 10_000);
        assert_eq!((credit.level, credit.percent), (1, 30));
        assert_eq!(credit.client.name.as_deref(), Some(name));
        assert!(credit.paid_at.is_some());
        assert_eq!(credit.order.as_ref().and_then(|o| o.days), Some(30));
    }
    let deeper = events(history(top, true).await);
    assert_eq!(deeper.len(), 2);
    assert!(deeper.iter().flatten().all(|credit| credit.level == 2));
    assert!(events(history(partner, false).await).is_empty());

    sqlx::query("UPDATE balance_entries SET idempotency_key = NULL WHERE payment_id = $1")
        .bind(first.0)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    let old = events(history(partner, true).await);
    assert_eq!(old.len(), 2);
    assert_eq!(old.iter().flatten().count(), 1);
}

#[tokio::test]
async fn раздел_рефералов_отдаёт_процент_только_с_правом_денег() {
    let Some(kit) = kit_with(vec![Arc::new(ReferralModule)]).await else {
        return;
    };
    let Actor::Admin(admin) = owner(&kit).await else {
        panic!("владелец")
    };
    let ops = kit.services.referral_links();
    let partner = person(&kit, 7_920_001, "Партнёр", None).await;
    let percent = ops
        .section(partner, SectionSees::ALL, None)
        .await
        .unwrap()
        .percent;
    assert_eq!(
        percent,
        Some(PersonalPercent {
            personal: None,
            general: 30
        })
    );
    referral::set_percent(&kit.services.module_context(), partner, Some(55), admin)
        .await
        .unwrap();
    let percent = ops
        .section(partner, SectionSees::ALL, None)
        .await
        .unwrap()
        .percent;
    assert_eq!(percent.unwrap().personal, Some(55));
    assert_eq!(
        ops.section(partner, SectionSees::default(), None)
            .await
            .unwrap()
            .percent,
        None
    );

    let seen = |money: bool| {
        let services = kit.services.clone();
        async move {
            services
                .clients()
                .history(partner, PageRequest::new(Some(50), None), money)
                .await
                .unwrap()
                .items
                .iter()
                .filter(|item| {
                    matches!(
                        &item.record,
                        crate::clients::HistoryRecord::Audit { action, .. }
                            if action == "client.referral_percent"
                    )
                })
                .count()
        }
    };
    assert_eq!(seen(true).await, 1);
    assert_eq!(seen(false).await, 0);
}

#[tokio::test]
async fn начисления_по_приглашённому_сходятся_с_суммой_в_карточке() {
    let Some(kit) = kit_with(vec![Arc::new(ReferralModule)]).await else {
        return;
    };
    let actor = owner(&kit).await;
    let ops = kit.services.referral_links();
    let alice = person(&kit, 7_920_001, "Алиса", None).await;
    let boris = person(&kit, 7_920_002, "Борис", None).await;
    let vera = person(&kit, 7_920_003, "Вера", None).await;
    ops.set_referrer(boris, alice, actor).await.unwrap();
    ops.set_referrer(vera, alice, actor).await.unwrap();
    let first = pay(&kit, boris, 10_000).await;
    let second = pay(&kit, boris, 5_000).await;
    pay(&kit, vera, 20_000).await;
    let pool = kit.services.store().pool();
    sqlx::query(
        "UPDATE referral_credits SET reversal_target_minor = 1000, reversed_minor = 1000 \
         WHERE payment_id = $1",
    )
    .bind(first.0)
    .execute(pool)
    .await
    .unwrap();
    let currency = kit.services.settings().currency;
    let other = match currency {
        sn_domain::money::Currency::Rub => "USD",
        sn_domain::money::Currency::Usd => "RUB",
    };
    for (id, referral, minor, code, at) in [
        ("1", boris, 700, currency.code(), "2025-07-07T10:00:00Z"),
        ("2", boris, 900, currency.code(), "2025-08-09T10:00:00Z"),
        ("3", vera, 800, currency.code(), "2025-08-10T10:00:00Z"),
        ("4", boris, 600, other, "2025-08-11T10:00:00Z"),
    ] {
        sqlx::query(
            "INSERT INTO legacy_referral_credits \
             (source, old_id, referrer_id, referral_id, amount_minor, currency, earned_at) \
             VALUES ('test', $1, $2, $3, $4, $5, $6::timestamptz)",
        )
        .bind(id)
        .bind(alice.0)
        .bind(referral.0)
        .bind(i64::from(minor))
        .bind(code)
        .bind(at)
        .execute(pool)
        .await
        .unwrap();
    }

    let mut found = Vec::new();
    let mut after = None;
    loop {
        let page = ops
            .bonuses(alice, boris, PageRequest::new(Some(3), after))
            .await
            .unwrap();
        found.extend(page.items);
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    let amounts: Vec<i64> = found.iter().map(|bonus| bonus.amount.minor).collect();
    assert_eq!(amounts, [1_500, 2_000, 900, 700]);
    assert!(found.is_sorted_by(|a, b| a.at >= b.at));
    let fresh = found[0].source.as_ref().unwrap();
    assert_eq!((fresh.payment.number, fresh.percent), (second, 30));
    assert_eq!(fresh.payment.amount.minor, 5_000);
    assert_eq!(fresh.order.as_ref().and_then(|order| order.days), Some(30));
    assert_eq!(
        (found[1].granted.minor, found[1].reversed.minor),
        (3_000, 1_000)
    );
    assert!(found[2].source.is_none() && found[3].source.is_none());
    assert_eq!(found[3].at.to_rfc3339(), "2025-07-07T10:00:00+00:00");

    let section = ops.section(alice, SectionSees::ALL, None).await.unwrap();
    let row = section
        .invited
        .items
        .iter()
        .find(|row| row.client.client_id == boris)
        .unwrap();
    assert_eq!(row.bonus.unwrap().minor, amounts.iter().sum::<i64>());

    let none = ops
        .bonuses(boris, vera, PageRequest::new(None, None))
        .await
        .unwrap();
    assert!(none.items.is_empty() && none.next.is_none());
}
