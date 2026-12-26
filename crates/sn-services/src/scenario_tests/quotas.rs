use crate::FixedClock;
use crate::checkout::testkit::*;
use crate::checkout::{Channel, CheckoutResult, ItemCheckoutRequest, ItemRequest};
use crate::fulfillment::FulfillmentOutcome;
use crate::tariffs::ApplyReport;
use chrono::{DateTime, Duration, Utc};
use sn_domain::alerts::AlertKind;
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::module::ModuleId;
use sn_domain::order::{Order, OrderStatus};
use sn_domain::payment::{RefundMethod, RefundSubscriptionAction, providers};
use sn_domain::settings::keys;
use sn_domain::subscription::{Subscription, SubscriptionStatus};
use sn_domain::tariff::{CurrencyPrices, Tariff, TrafficAddon, TrafficLeftover, TrafficPack};
use sn_domain::traffic::{GIB, TrafficPolicy, TrafficReset};
use sn_modules::Module;
use sn_modules::catalog::limits::quotas::{
    self, QuotaInput, QuotaPeriod, QuotaReport, TEMPLATE_BACK, TEMPLATE_CUT, TEMPLATE_EARLY,
    TEMPLATE_WARNING,
};
use sn_modules::catalog::limits::{self, Audience, LimitsModule, TrafficScope};
use sn_modules::catalog::options::{ITEM_TRAFFIC, OptionsModule, TrafficRequest};
use sn_remnawave::SquadRef;
use sn_remnawave::fake::{Fault, sample_node};
use sn_store::Db;
use std::sync::Arc;
use uuid::Uuid;

const GAMES: u128 = 0x201;
const OTHER: u128 = 0x202;

fn uuid(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn gib(n: u64) -> i64 {
    i64::try_from(n * GIB).unwrap()
}

struct Stand {
    kit: Kit,
    clock: Arc<FixedClock>,
}

async fn stand() -> Option<Stand> {
    let noon = Utc::now()
        .date_naive()
        .and_hms_opt(12, 0, 0)
        .unwrap()
        .and_utc();
    let clock = Arc::new(FixedClock::new(noon));
    let kit = kit_clocked(
        vec![Arc::new(LimitsModule), Arc::new(OptionsModule)],
        clock.clone(),
    )
    .await?;
    kit.services
        .modules()
        .set_enabled(kit.services.store(), ModuleId::Limits, true, None)
        .await
        .unwrap();
    kit.remna.set_nodes(vec![
        sample_node(uuid(GAMES), "Игры", "NL"),
        sample_node(uuid(OTHER), "Обычная", "DE"),
    ]);
    Some(Stand { kit, clock })
}

fn quota(gb: f64) -> QuotaInput {
    QuotaInput {
        enabled: true,
        title: "Игровые серверы".into(),
        title_en: Some("Gaming servers".into()),
        nodes: vec![uuid(GAMES)],
        squad: None,
        audience: Audience::All,
        traffic: TrafficScope::Any,
        tariff_ids: Vec::new(),
        devices_min: None,
        period: QuotaPeriod::Day,
        limit_gb: gb,
        per_device: false,
        warn: true,
        alert: true,
        cut_squad: Some(uuid(2)),
        fallback_squad: None,
        message: None,
        message_en: None,
        sell: false,
        carry: false,
        show_client: false,
        early_percent: None,
        early_message: None,
        early_message_en: None,
        note: None,
    }
}

#[derive(Debug, sqlx::FromRow)]
struct EventRow {
    id: i64,
    used_bytes: i64,
    limit_bytes: i64,
    cut_at: Option<DateTime<Utc>>,
    lifted_at: Option<DateTime<Utc>>,
    lift_reason: Option<String>,
    note: Option<String>,
}

impl Stand {
    async fn add(&self, input: &QuotaInput) -> i64 {
        quotas::save(&self.kit.services.module_context(), None, input, None)
            .await
            .unwrap()
            .id
    }

    fn pass(&self, minutes: i64) -> DateTime<Utc> {
        use crate::Clock;
        let at = self.clock.now() + Duration::minutes(minutes);
        self.clock.set(at);
        at
    }

    async fn scan(&self) -> QuotaReport {
        let at = self.pass(10);
        quotas::scan_at(&self.kit.services.module_context(), at)
            .await
            .unwrap()
    }

    async fn lift(&self, minutes: i64) -> usize {
        let at = self.pass(minutes);
        let report = quotas::lift_due(&self.kit.services.module_context(), at, false)
            .await
            .unwrap();
        report.lifted
    }

    fn spend(&self, sub: &Subscription, node: u128, bytes: i64) {
        use crate::Clock;
        self.kit.remna.add_node_traffic(
            uuid(node),
            sub.remna.as_ref().unwrap().user_id,
            self.clock.now().date_naive(),
            bytes,
        );
    }

    async fn squads(&self, sub: &Subscription) -> Vec<u128> {
        let mut squads: Vec<u128> = remna_user(&self.kit, sub)
            .await
            .active_internal_squads
            .iter()
            .map(|s| s.uuid.as_u128())
            .collect();
        squads.sort_unstable();
        squads
    }

    async fn events(&self, sub: &Subscription) -> Vec<EventRow> {
        sqlx::query_as(
            "SELECT id, used_bytes, limit_bytes, cut_at, lifted_at, lift_reason, note \
             FROM node_quota_events WHERE subscription_id = $1 ORDER BY id",
        )
        .bind(sub.id.0)
        .fetch_all(self.kit.services.store().pool())
        .await
        .unwrap()
    }

    async fn told(&self, client_id: ClientId) -> Vec<(String, serde_json::Value)> {
        sqlx::query_as(
            "SELECT payload ->> 'template', payload -> 'params' FROM jobs \
             WHERE kind = 'notify' AND (payload ->> 'client_id')::bigint = $1 \
               AND payload ->> 'template' LIKE 'node_quota_%' ORDER BY id",
        )
        .bind(client_id.0)
        .fetch_all(self.kit.services.store().pool())
        .await
        .unwrap()
    }

    fn updates(&self) -> usize {
        self.kit.remna.calls_of("update_user").len()
    }

    async fn wide(&self, name: &str) -> Tariff {
        let services = &self.kit.services;
        tariff(
            services,
            category(services, name).await,
            name,
            TrafficPolicy::UNLIMITED,
            vec![squad(1), squad(2)],
        )
        .await
    }

    async fn buyer(&self, tariff: &Tariff, telegram_id: i64) -> (ClientId, Subscription) {
        let client_id = client(&self.kit.services, telegram_id).await;
        let sub = provision(&self.kit, client_id, tariff, 90).await;
        self.period_from_now(&sub).await;
        (client_id, sub)
    }

    async fn period_from_now(&self, sub: &Subscription) {
        use crate::Clock;
        sqlx::query("UPDATE subscriptions SET period_started_at = $2 WHERE id = $1")
            .bind(sub.id.0)
            .bind(self.clock.now())
            .execute(self.kit.services.store().pool())
            .await
            .unwrap();
    }

    async fn cut_one(&self, telegram_id: i64, input: &QuotaInput) -> (ClientId, Subscription) {
        let tariff = self.wide("Широкий").await;
        let (client_id, sub) = self.buyer(&tariff, telegram_id).await;
        self.add(input).await;
        self.scan().await;
        self.spend(&sub, GAMES, gib(12));
        let report = self.scan().await;
        assert_eq!((report.exceeded, report.cut), (1, 1), "{report:?}");
        (client_id, sub)
    }

    async fn renew(&self, client_id: ClientId, tariff: &Tariff, sub: &Subscription) {
        let services = &self.kit.services;
        let order = buy_with_balance(services, client_id, cart(tariff, 30, Some(sub))).await;
        let done = services.fulfillment().run(order.id).await.unwrap();
        assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
    }

    async fn set_squads(&self, sub: &Subscription, numbers: &[u128]) {
        set_user(&self.kit, sub, |user| {
            user.active_internal_squads = numbers
                .iter()
                .map(|n| SquadRef {
                    uuid: uuid(*n),
                    name: format!("Сквад {n}"),
                })
                .collect();
        })
        .await;
    }

    async fn tariff_of(&self, sub: &Subscription) -> Tariff {
        let mut conn = self.kit.services.store().conn().await.unwrap();
        let stored = conn.subscriptions().get(sub.id).await.unwrap();
        conn.tariffs().get(stored.tariff_id.unwrap()).await.unwrap()
    }

    async fn press(&self, tariff: &Tariff, squads: &[u128]) -> (Tariff, ApplyReport) {
        let mut form = tariff.clone();
        form.squads = squads.iter().map(|n| squad(*n)).collect();
        let input = serde_json::from_value(serde_json::to_value(&form).unwrap()).unwrap();
        let (saved, report) = self
            .kit
            .services
            .tariffs()
            .update_and_apply(tariff.id, &input, AdminId(1), true)
            .await
            .unwrap();
        (saved, report.unwrap())
    }

    async fn apply(&self, before: &Tariff, squads: &[u128]) -> Tariff {
        let (saved, report) = self.press(before, squads).await;
        assert_eq!(report.failed, 0);
        saved
    }
}

#[tokio::test]
async fn израсходованная_квота_снимает_только_выбранный_сквад_и_сама_его_возвращает() {
    let Some(s) = stand().await else { return };
    let tariff = s.wide("Широкий").await;
    let (client_id, sub) = s.buyer(&tariff, 8_001).await;
    let (neighbour_id, neighbour) = s.buyer(&tariff, 8_002).await;
    assert!(
        s.kit
            .services
            .alerts()
            .collect()
            .await
            .unwrap()
            .iter()
            .all(|a| a.kind != AlertKind::Traffic)
    );
    s.spend(&sub, GAMES, gib(50));
    s.add(&quota(10.0)).await;
    let first = s.scan().await;
    assert_eq!(
        (first.rules, first.exceeded),
        (1, 0),
        "старый расход не считается"
    );
    s.spend(&sub, GAMES, gib(9));
    s.spend(&sub, OTHER, gib(500));
    s.spend(&neighbour, OTHER, gib(500));
    assert_eq!(s.scan().await.exceeded, 0);
    let limit_before = remna_user(&s.kit, &sub).await.traffic_limit_bytes;

    s.spend(&sub, GAMES, gib(2));
    let usage = s.kit.remna.calls_of("node_users_usage").len();
    let report = s.scan().await;
    assert_eq!((report.exceeded, report.cut), (1, 1));
    assert_eq!(
        s.kit.remna.calls_of("node_users_usage").len(),
        usage + 1,
        "расход берётся одним запросом на всех"
    );
    assert_eq!(s.squads(&sub).await, [1]);
    assert_eq!(s.squads(&neighbour).await, [1, 2]);
    let user = remna_user(&s.kit, &sub).await;
    assert_eq!(user.traffic_limit_bytes, limit_before);
    assert_eq!(user.status, sn_remnawave::UserStatus::Active);
    assert_eq!(s.kit.remna.calls_of("drop_connections").len(), 1);
    let told = s.told(client_id).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].0, TEMPLATE_CUT);
    assert_eq!(told[0].1["title"], "Игровые серверы");
    assert_eq!(told[0].1["used"], "11\u{a0}ГБ");
    assert_eq!(told[0].1["limit"], "10\u{a0}ГБ");
    assert!(s.told(neighbour_id).await.is_empty());
    let events = s.events(&sub).await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].used_bytes, gib(11));
    assert_eq!(events[0].limit_bytes, gib(10));
    assert!(events[0].cut_at.is_some());

    let updates = s.updates();
    for _ in 0..3 {
        s.spend(&sub, GAMES, gib(1));
        let again = s.scan().await;
        assert_eq!((again.exceeded, again.cut), (0, 0));
        assert_eq!(s.lift(1).await, 0);
    }
    assert_eq!(s.updates(), updates, "повторные проверки ничего не меняют");
    assert_eq!(s.events(&sub).await[0].used_bytes, gib(14));
    assert_eq!(s.kit.remna.calls_of("drop_connections").len(), 1);

    assert_eq!(s.lift(60 * 24).await, 1);
    assert_eq!(s.squads(&sub).await, [1, 2]);
    let told = s.told(client_id).await;
    assert_eq!(told.len(), 2);
    assert_eq!(told[1].0, TEMPLATE_BACK);
    assert!(told.iter().all(|(_, p)| p["subscription_id"] == sub.id.0));
    let event = &s.events(&sub).await[0];
    assert!(event.lifted_at.is_some());
    assert_eq!(event.lift_reason.as_deref(), Some("window"));
    assert_eq!(s.scan().await.exceeded, 0, "новые сутки считаются с нуля");
    s.spend(&sub, GAMES, gib(11));
    assert_eq!(s.scan().await.cut, 1);
    assert_eq!(s.squads(&sub).await, [1]);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn без_правил_запросов_к_remnawave_не_больше_чем_раньше() {
    let Some(s) = stand().await else { return };
    let tariff = s.wide("Широкий").await;
    let (client_id, sub) = s.buyer(&tariff, 8_010).await;
    let disabled = QuotaInput {
        enabled: false,
        ..quota(1.0)
    };
    s.add(&disabled).await;
    let before = s.kit.remna.calls().len();
    for _ in 0..3 {
        s.spend(&sub, GAMES, gib(20));
        assert_eq!(s.scan().await, QuotaReport::default());
        assert_eq!(s.lift(2).await, 0);
    }
    assert_eq!(s.kit.remna.calls().len(), before);
    let squads = s.kit.remna.calls_of("internal_squads").len();
    s.renew(client_id, &tariff, &sub).await;
    assert_eq!(
        s.kit.remna.calls_of("internal_squads").len(),
        squads + 1,
        "при продлении список сквадов по-прежнему запрашивается один раз"
    );
    assert_eq!(s.squads(&sub).await, [1, 2]);
    assert!(s.events(&sub).await.is_empty());
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn продление_возвращает_сквад_и_начинает_квоту_заново() {
    let Some(s) = stand().await else { return };
    let input = QuotaInput {
        period: QuotaPeriod::Billing,
        ..quota(10.0)
    };
    let (client_id, sub) = s.cut_one(8_020, &input).await;
    assert_eq!(s.squads(&sub).await, [1]);
    s.pass(60);
    let tariff = s.tariff_of(&sub).await;
    s.renew(client_id, &tariff, &sub).await;
    s.period_from_now(&sub).await;
    assert_eq!(s.squads(&sub).await, [1, 2]);
    let events = s.events(&sub).await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].lift_reason.as_deref(), Some("renewal"));
    assert_eq!(s.lift(2).await, 0);
    let report = s.scan().await;
    assert_eq!((report.exceeded, report.cut), (0, 0), "{report:?}");
    s.spend(&sub, GAMES, gib(9));
    assert_eq!(s.scan().await.exceeded, 0);
    s.spend(&sub, GAMES, gib(2));
    assert_eq!(s.scan().await.cut, 1);
    assert_eq!(s.squads(&sub).await, [1]);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn продление_убирает_выданную_заглушку() {
    let Some(s) = stand().await else { return };
    let input = QuotaInput {
        fallback_squad: Some(uuid(3)),
        ..quota(10.0)
    };
    let (client_id, sub) = s.cut_one(8_021, &input).await;
    assert_eq!(s.squads(&sub).await, [1, 3]);
    let tariff = s.tariff_of(&sub).await;
    s.renew(client_id, &tariff, &sub).await;
    assert_eq!(s.squads(&sub).await, [1, 2]);
    s.kit.db.cleanup().await;
}

async fn packed(s: &Stand) -> Tariff {
    with_packs(s, Some(100 * GIB)).await
}

async fn with_packs(s: &Stand, limit_bytes: Option<u64>) -> Tariff {
    let services = &s.kit.services;
    let category = category(services, "Пакеты").await;
    let base = tariff(
        services,
        category,
        "С пакетами",
        TrafficPolicy {
            limit_bytes,
            reset: if limit_bytes.is_some() {
                TrafficReset::Month
            } else {
                TrafficPolicy::UNLIMITED.reset
            },
        },
        vec![squad(1), squad(2)],
    )
    .await;
    let addon = TrafficAddon {
        packs: vec![TrafficPack {
            gb: 10,
            prices: CurrencyPrices {
                usd: Some(150),
                rub: Some(10_000),
            },
            stars: None,
        }],
        leftover: TrafficLeftover::Burn,
    };
    sqlx::query("UPDATE tariffs SET traffic_addon = $2 WHERE id = $1")
        .bind(base.id.0)
        .bind(serde_json::to_value(addon).unwrap())
        .execute(services.store().pool())
        .await
        .unwrap();
    let mut conn = services.store().conn().await.unwrap();
    conn.tariffs().get(base.id).await.unwrap()
}

async fn order_pack(
    s: &Stand,
    client_id: ClientId,
    sub: &Subscription,
) -> crate::ServiceResult<Order> {
    let services = &s.kit.services;
    let done = services
        .checkout()
        .start_item(
            client_id,
            &ItemCheckoutRequest {
                item: ItemRequest {
                    module: ModuleId::Options,
                    kind: ITEM_TRAFFIC.into(),
                    payload: TrafficRequest {
                        subscription_id: sub.id,
                        gb: 10,
                    }
                    .payload(),
                    subscription_id: Some(sub.id),
                    promo_code: None,
                },
                provider: providers::BALANCE.into(),
                method: None,
                channel: Channel::Cabinet,
                return_url: None,
            },
        )
        .await?;
    let CheckoutResult::Completed { order_id, .. } = done else {
        panic!("оплата с баланса должна проходить сразу");
    };
    Ok(order_by_public_id(services, order_id).await)
}

async fn buy_pack(s: &Stand, client_id: ClientId, sub: &Subscription) -> Order {
    credit(&s.kit.services, client_id, 10_000).await;
    let order = order_pack(s, client_id, sub).await.unwrap();
    s.kit.services.fulfillment().run(order.id).await.unwrap();
    order
}

#[tokio::test]
async fn докупка_трафика_возвращает_сквад() {
    let Some(s) = stand().await else { return };
    let tariff = packed(&s).await;
    let (client_id, sub) = s.buyer(&tariff, 8_030).await;
    let input = QuotaInput {
        period: QuotaPeriod::Month,
        ..quota(10.0)
    };
    s.add(&input).await;
    s.scan().await;
    s.spend(&sub, GAMES, gib(13));
    assert_eq!(s.scan().await.cut, 1);
    assert_eq!(s.squads(&sub).await, [1]);
    buy_pack(&s, client_id, &sub).await;
    assert_eq!(s.lift(1).await, 1);
    assert_eq!(s.squads(&sub).await, [1, 2]);
    assert_eq!(
        s.events(&sub).await[0].lift_reason.as_deref(),
        Some("topup")
    );
    s.spend(&sub, GAMES, gib(9));
    assert_eq!(s.scan().await.cut, 0, "докупленные гигабайты ещё есть");
    s.spend(&sub, GAMES, gib(2));
    assert_eq!(s.scan().await.cut, 1);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn сбой_посреди_снятия_и_возврата_доводится_следующими_проходами() {
    let Some(s) = stand().await else { return };
    let tariff = s.wide("Широкий").await;
    let (client_id, sub) = s.buyer(&tariff, 8_040).await;
    s.add(&quota(10.0)).await;
    s.scan().await;
    s.spend(&sub, GAMES, gib(12));
    s.kit.remna.fail_on("update_user", Fault::Unavailable);
    let failed = s.scan().await;
    assert_eq!((failed.exceeded, failed.cut), (1, 0));
    assert_eq!(s.squads(&sub).await, [1, 2]);
    assert!(s.told(client_id).await.is_empty());
    assert!(s.events(&sub).await[0].note.is_some());

    s.kit.remna.fail_on("update_user", Fault::TimeoutAfterApply);
    assert_eq!(s.scan().await.cut, 1);
    assert_eq!(s.squads(&sub).await, [1]);
    assert_eq!(s.told(client_id).await.len(), 1);

    sqlx::query(
        "UPDATE node_quota_events SET cut_at = NULL, dropped_at = NULL WHERE subscription_id = $1",
    )
    .bind(sub.id.0)
    .execute(s.kit.services.store().pool())
    .await
    .unwrap();
    let updates = s.updates();
    assert_eq!(s.scan().await.cut, 1, "после перезапуска снятие доводится");
    assert_eq!(s.updates(), updates, "второй раз сквады не меняются");
    assert_eq!(s.squads(&sub).await, [1]);
    assert!(s.events(&sub).await[0].cut_at.is_some());

    s.kit.remna.fail_on("update_user", Fault::Unavailable);
    assert_eq!(s.lift(60 * 24).await, 0);
    assert_eq!(s.squads(&sub).await, [1]);
    assert!(s.events(&sub).await[0].lifted_at.is_none());
    s.kit.remna.fail_on("update_user", Fault::TimeoutAfterApply);
    assert_eq!(s.lift(2).await, 1);
    assert_eq!(s.squads(&sub).await, [1, 2]);
    assert_eq!(s.lift(2).await, 0);

    s.kit.remna.fail_on("node_users_usage", Fault::Unavailable);
    let at = s.pass(10);
    assert!(
        quotas::scan_at(&s.kit.services.module_context(), at)
            .await
            .is_err()
    );
    assert_eq!(s.squads(&sub).await, [1, 2]);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn единственный_сквад_не_снимается_без_заглушки() {
    let Some(s) = stand().await else { return };
    let services = &s.kit.services;
    let narrow = tariff(
        services,
        category(services, "Узкий").await,
        "Узкий",
        TrafficPolicy::UNLIMITED,
        vec![squad(2)],
    )
    .await;
    let (client_id, sub) = s.buyer(&narrow, 8_050).await;
    let rule = s.add(&quota(10.0)).await;
    s.scan().await;
    s.spend(&sub, GAMES, gib(12));
    let report = s.scan().await;
    assert_eq!((report.exceeded, report.cut), (1, 0));
    assert_eq!(s.squads(&sub).await, [2]);
    assert!(
        s.events(&sub).await[0]
            .note
            .as_deref()
            .unwrap()
            .contains("единственный сквад")
    );
    assert!(s.told(client_id).await.is_empty());

    let input = QuotaInput {
        fallback_squad: Some(uuid(3)),
        limit_gb: 11.0,
        ..quota(11.0)
    };
    quotas::save(&services.module_context(), Some(rule), &input, None)
        .await
        .unwrap();
    assert_eq!(s.scan().await.cut, 1);
    assert_eq!(s.squads(&sub).await, [3]);
    assert_eq!(s.lift(60 * 24).await, 1);
    assert_eq!(s.squads(&sub).await, [2]);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn массовая_смена_сквадов_тарифа_не_возвращает_снятое_и_не_теряет_новое() {
    let Some(s) = stand().await else { return };
    let (_, sub) = s.cut_one(8_060, &quota(10.0)).await;
    let before = s.tariff_of(&sub).await;
    let (_, free) = s.buyer(&before, 8_061).await;
    let after = s.apply(&before, &[1, 2, 3]).await;
    assert_eq!(s.squads(&sub).await, [1, 3]);
    assert_eq!(s.squads(&free).await, [1, 2, 3]);
    assert_eq!(s.lift(60 * 24).await, 1);
    assert_eq!(s.squads(&sub).await, [1, 2, 3]);

    s.scan().await;
    s.spend(&sub, GAMES, gib(12));
    assert_eq!(s.scan().await.cut, 1);
    s.apply(&after, &[1, 9]).await;
    assert_eq!(s.squads(&sub).await, [1, 9]);
    let events = s.events(&sub).await;
    assert_eq!(
        events.last().unwrap().lift_reason.as_deref(),
        Some("changed")
    );
    assert_eq!(s.lift(60 * 24).await, 0);
    assert_eq!(s.squads(&sub).await, [1, 9]);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn досылка_сквадов_не_возвращает_снятое_квотой() {
    let Some(s) = stand().await else { return };
    let (_, cut) = s.cut_one(8_070, &quota(10.0)).await;
    let tariff = s.tariff_of(&cut).await;
    let (_, free) = s.buyer(&tariff, 8_071).await;
    let (_, late) = s.buyer(&tariff, 8_072).await;
    s.scan().await;
    for _ in 0..2 {
        s.kit
            .remna
            .fail_on("bulk_update_squads", Fault::Unavailable);
    }
    let (tariff, report) = s.press(&tariff, &[1, 2, 3]).await;
    assert_eq!((report.users, report.failed), (3, 3));
    assert_eq!(s.squads(&cut).await, [1]);
    s.spend(&late, GAMES, gib(12));
    assert_eq!(s.scan().await.cut, 1);
    assert_eq!(s.squads(&late).await, [1]);

    let (tariff, report) = s.press(&tariff, &[1, 2, 3]).await;

    assert_eq!((report.users, report.failed), (3, 0));
    assert_eq!(s.squads(&cut).await, [1, 3]);
    assert_eq!(s.squads(&late).await, [1, 3]);
    assert_eq!(s.squads(&free).await, [1, 2, 3]);
    assert_eq!(s.lift(60 * 24).await, 2);
    for sub in [&cut, &late, &free] {
        assert_eq!(s.squads(sub).await, [1, 2, 3]);
    }

    let calls = s.kit.remna.calls_of("bulk_update_squads").len();
    let (_, report) = s.press(&tariff, &[1, 2, 3]).await;
    assert_eq!((report.users, report.failed), (0, 0));
    assert_eq!(s.kit.remna.calls_of("bulk_update_squads").len(), calls);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn снятая_до_повтора_квота_не_мешает_досылке_сквадов() {
    let Some(s) = stand().await else { return };
    let (_, cut) = s.cut_one(8_075, &quota(10.0)).await;
    let tariff = s.tariff_of(&cut).await;
    s.kit
        .remna
        .fail_on("bulk_update_squads", Fault::ServerError);
    let (tariff, report) = s.press(&tariff, &[1, 2, 3]).await;
    assert_eq!((report.users, report.failed), (1, 1));
    assert_eq!(s.lift(60 * 24).await, 1);

    let (_, report) = s.press(&tariff, &[1, 2, 3]).await;

    assert_eq!((report.users, report.failed), (1, 0));
    assert_eq!(s.squads(&cut).await, [1, 2, 3]);
    s.kit.db.cleanup().await;
}

async fn set_grace(s: &Stand) {
    let services = &s.kit.services;
    let mut settings = services.settings().autorenew;
    settings.grace_days = 2;
    settings.grace_squad = Some(squad(9));
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set(
                keys::AUTORENEW,
                &serde_json::to_value(settings).unwrap(),
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    services.set_remna(Some(s.kit.remna.clone()));
}

async fn expire(s: &Stand, sub: &Subscription) {
    use crate::Clock;
    expire_in(
        &s.kit,
        sub,
        sn_domain::plan::whole_seconds(s.clock.now() - Duration::minutes(5)),
        SubscriptionStatus::Expired,
    )
    .await;
}

#[tokio::test]
async fn снятый_сквад_возвращается_и_когда_окно_кончилось_во_время_отсрочки() {
    let Some(s) = stand().await else { return };
    let (_, sub) = s.cut_one(8_070, &quota(10.0)).await;
    set_grace(&s).await;
    expire(&s, &sub).await;
    let autorenew = s.kit.services.autorenew();
    let at = s.pass(1);
    assert_eq!(autorenew.grant_grace(at).await.unwrap(), 1);
    assert_eq!(s.squads(&sub).await, [9]);
    assert_eq!(s.lift(60 * 24).await, 1);
    assert_eq!(
        s.squads(&sub).await,
        [9],
        "отсрочка остаётся на своём скваде"
    );
    let at = s.pass(60 * 48);
    autorenew.grant_grace(at).await.unwrap();
    assert_eq!(s.squads(&sub).await, [1, 2]);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn во_время_отсрочки_сквад_не_снимается_а_оплата_в_ней_возвращает_всё() {
    let Some(s) = stand().await else { return };
    let tariff = s.wide("Широкий").await;
    let (client_id, sub) = s.buyer(&tariff, 8_080).await;
    let (paid_id, paid) = s.buyer(&tariff, 8_081).await;
    s.add(&quota(10.0)).await;
    s.scan().await;
    s.spend(&paid, GAMES, gib(12));
    assert_eq!(s.scan().await.cut, 1);
    set_grace(&s).await;
    expire(&s, &sub).await;
    expire(&s, &paid).await;
    let at = s.pass(1);
    assert_eq!(s.kit.services.autorenew().grant_grace(at).await.unwrap(), 2);
    s.spend(&sub, GAMES, gib(12));
    let updates = s.updates();
    let report = s.scan().await;
    assert_eq!((report.exceeded, report.cut), (1, 0));
    assert_eq!(s.updates(), updates);
    assert_eq!(s.squads(&sub).await, [9]);
    s.renew(client_id, &tariff, &sub).await;
    s.renew(paid_id, &tariff, &paid).await;
    assert_eq!(s.squads(&sub).await, [1, 2]);
    assert_eq!(s.squads(&paid).await, [1, 2]);
    assert_eq!(s.scan().await.cut, 0);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn квота_и_обычное_правило_со_сквадом_не_мешают_друг_другу() {
    let Some(s) = stand().await else { return };
    let (_, sub) = s.cut_one(8_090, &quota(10.0)).await;
    let subs = s.kit.services.subscriptions();
    let slow = |previous: Vec<Uuid>| sn_modules::TrafficRestriction::Squad {
        squad: uuid(3),
        previous,
    };
    let sn_modules::Restricted::Applied {
        previous_squads: previous,
    } = subs
        .restrict_traffic(sub.id, &slow(Vec::new()))
        .await
        .unwrap()
    else {
        panic!("ограничение должно примениться");
    };
    assert_eq!(previous, [uuid(1)]);
    sqlx::query(
        "WITH rule AS (INSERT INTO traffic_limit_rules (period, limit_bytes, restriction, squad_uuid) \
             VALUES ('week', 1, 'squad', $2) RETURNING id) \
         INSERT INTO traffic_exceeds (rule_id, subscription_id, client_id, period, window_start, window_end, limit_bytes, \
             used_bytes, warn, alert, restriction, squad_uuid, previous_squads, exceeded_at, restricted_at) \
         SELECT rule.id, s.id, s.client_id, 'week', now(), now() + interval '7 days', 1, 2, false, false, 'squad', $2, $3, now(), now() \
         FROM subscriptions s, rule WHERE s.id = $1",
    )
    .bind(sub.id.0)
    .bind(uuid(3))
    .bind(serde_json::json!(previous))
    .execute(s.kit.services.store().pool())
    .await
    .unwrap();
    assert_eq!(s.squads(&sub).await, [3]);
    assert_eq!(s.lift(60 * 24).await, 1);
    assert_eq!(s.squads(&sub).await, [3]);
    let held: serde_json::Value = sqlx::query_scalar(
        "SELECT previous_squads FROM traffic_exceeds WHERE subscription_id = $1",
    )
    .bind(sub.id.0)
    .fetch_one(s.kit.services.store().pool())
    .await
    .unwrap();
    let held: Vec<Uuid> = serde_json::from_value(held).unwrap();
    assert_eq!(held, [uuid(1), uuid(2)]);
    s.scan().await;
    s.spend(&sub, GAMES, gib(12));
    let report = s.scan().await;
    assert_eq!((report.exceeded, report.cut), (1, 0));
    assert_eq!(s.squads(&sub).await, [3]);
    subs.lift_traffic(sub.id, &slow(held)).await.unwrap();
    sqlx::query("UPDATE traffic_exceeds SET lifted_at = now() WHERE subscription_id = $1")
        .bind(sub.id.0)
        .execute(s.kit.services.store().pool())
        .await
        .unwrap();
    assert_eq!(s.squads(&sub).await, [1, 2]);
    assert_eq!(s.scan().await.cut, 1);
    assert_eq!(s.squads(&sub).await, [1]);
    s.kit.db.cleanup().await;
}

impl Stand {
    async fn leave_alone(&self, clients: &str) {
        self.kit
            .services
            .modules()
            .set_config(
                self.kit.services.store(),
                ModuleId::Limits,
                sn_modules::ModuleConfig::from_value(&serde_json::json!({ "skip": clients })),
                None,
            )
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn не_трогать_не_предупреждают_и_не_продают_гигабайты_к_квоте() {
    let Some(s) = stand().await else { return };
    let tariff = with_packs(&s, None).await;
    let (cut_id, cut) = s.buyer(&tariff, 8_095).await;
    let (quiet, quiet_sub) = s.buyer(&tariff, 8_096).await;
    let (plain, plain_sub) = s.buyer(&tariff, 8_097).await;
    s.add(&QuotaInput {
        early_percent: Some(80),
        ..sold(10.0)
    })
    .await;
    s.scan().await;
    s.spend(&cut, GAMES, gib(12));
    assert_eq!(s.scan().await.cut, 1);
    s.leave_alone(&format!("{cut_id}, {quiet}")).await;
    s.spend(&quiet_sub, GAMES, gib(9));
    s.spend(&plain_sub, GAMES, gib(9));
    s.scan().await;
    assert!(s.told(quiet).await.is_empty());
    assert_eq!(s.told(plain).await[0].0, TEMPLATE_EARLY);
    assert!(s.views(quiet).await[0].quotas.is_empty());
    assert_eq!(s.views(plain).await[0].quotas.len(), 1);
    credit(&s.kit.services, quiet, 10_000).await;
    assert!(order_pack(&s, quiet, &quiet_sub).await.is_err());
    assert!(
        s.views(cut_id).await[0].quotas[0].cut,
        "снятое раньше видно и докупается"
    );
    buy_pack(&s, cut_id, &cut).await;
    assert_eq!(s.lift(1).await, 1);
    assert_eq!(s.squads(&cut).await, [1, 2]);
    s.leave_alone("").await;
    s.scan().await;
    assert_eq!(s.told(quiet).await[0].0, TEMPLATE_EARLY);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn не_трогать_защищает_от_квоты_но_снятое_раньше_не_возвращает() {
    let Some(s) = stand().await else { return };
    let (client_id, sub) = s.cut_one(8_091, &quota(10.0)).await;
    let tariff = s.tariff_of(&sub).await;
    let (quiet, quiet_sub) = s.buyer(&tariff, 8_092).await;
    s.leave_alone(&format!("{client_id}, {quiet}")).await;
    s.spend(&quiet_sub, GAMES, gib(50));
    s.spend(&sub, GAMES, gib(1));
    let report = s.scan().await;
    assert_eq!((report.exceeded, report.cut), (0, 0), "{report:?}");
    assert!(s.told(quiet).await.is_empty());
    assert_eq!(s.squads(&quiet_sub).await, [1, 2]);
    assert_eq!(s.squads(&sub).await, [1], "снятое раньше остаётся до срока");
    let holds = {
        let mut conn = s.kit.services.store().conn().await.unwrap();
        limits::store::holds_of(&mut conn, &[client_id, quiet])
            .await
            .unwrap()
    };
    assert_eq!(holds.len(), 1);
    assert_eq!(holds[&client_id][0].kind, "quota");
    assert_eq!(s.lift(60 * 24).await, 1);
    assert_eq!(s.squads(&sub).await, [1, 2]);
    s.spend(&sub, GAMES, gib(50));
    assert_eq!(s.scan().await.exceeded, 0);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn продление_при_любом_сочетании_мер_не_теряет_и_не_прибавляет_сквады() {
    let stacks: [&[Step]; 7] = [
        &[Step::Limit(3)],
        &[Step::Limit(1)],
        &[Step::Cut, Step::Limit(3)],
        &[Step::Limit(3), Step::Limit(4)],
        &[Step::Measure(3), Step::Limit(3)],
        &[Step::Cut, Step::Measure(3), Step::Limit(4)],
        &[Step::Cut, Step::Limit(3), Step::Grace],
    ];
    let Some(s) = stand().await else { return };
    let tariff = s.wide("Широкий").await;
    let mut known = s.kit.remna.squads();
    for number in [4, 5] {
        known.push(sn_remnawave::InternalSquad {
            uuid: uuid(number),
            ..known[0].clone()
        });
    }
    s.kit.remna.set_squads(known);
    s.add(&QuotaInput {
        period: QuotaPeriod::Month,
        ..quota(10.0)
    })
    .await;
    s.scan().await;
    let mut wrong = Vec::new();
    for (telegram_id, stack) in (8_100..).zip(stacks) {
        let (client_id, sub) = s.buyer(&tariff, telegram_id).await;
        s.set_squads(&sub, &[1, 2, 5]).await;
        for step in stack {
            s.run(&sub, *step).await;
        }
        s.renew(client_id, &tariff, &sub).await;
        let squads = s.squads(&sub).await;
        let held: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM traffic_exceeds WHERE subscription_id = $1 AND lifted_at IS NULL",
        )
        .bind(sub.id.0)
        .fetch_one(s.kit.services.store().pool())
        .await
        .unwrap();
        if squads != [1, 2, 5] || held != 0 {
            wrong.push(format!("{stack:?}: {squads:?}, мер осталось {held}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn выключение_правила_и_модуля_и_кнопка_админа_возвращают_сквад() {
    let Some(s) = stand().await else { return };
    let services = &s.kit.services;
    let ctx = services.module_context();
    let tariff = s.wide("Широкий").await;
    let (_, sub) = s.buyer(&tariff, 8_100).await;
    let rule = s.add(&quota(10.0)).await;
    s.scan().await;
    s.spend(&sub, GAMES, gib(12));
    assert_eq!(s.scan().await.cut, 1);

    let admin = crate::scenario_tests::owner(services).await;
    let event = s.events(&sub).await[0].id;
    let lifted = quotas::lift_by_admin(&ctx, event, admin).await.unwrap();
    assert_eq!(lifted.lift_reason.as_deref(), Some("admin"));
    assert_eq!(s.squads(&sub).await, [1, 2]);
    s.spend(&sub, GAMES, gib(30));
    assert_eq!(s.scan().await.cut, 0, "до конца суток больше не снимается");
    assert!(quotas::lift_by_admin(&ctx, event, admin).await.is_err());
    s.pass(60 * 24);
    s.scan().await;
    s.spend(&sub, GAMES, gib(12));
    assert_eq!(s.scan().await.cut, 1);

    let off = QuotaInput {
        enabled: false,
        ..quota(10.0)
    };
    quotas::save(&ctx, Some(rule), &off, None).await.unwrap();
    assert_eq!(s.lift(1).await, 1);
    assert_eq!(s.squads(&sub).await, [1, 2]);

    quotas::save(&ctx, Some(rule), &quota(10.0), None)
        .await
        .unwrap();
    assert_eq!(
        s.scan().await.cut,
        1,
        "повторное включение не обнуляет расход суток"
    );
    services
        .modules()
        .set_enabled(services.store(), ModuleId::Limits, false, None)
        .await
        .unwrap();
    LimitsModule
        .run_task(&ctx, limits::LIFT_TASK)
        .await
        .unwrap();
    assert_eq!(s.squads(&sub).await, [1, 2]);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn правило_без_снятия_только_сообщает_а_чужие_сквады_не_трогаются() {
    let Some(s) = stand().await else { return };
    let tariff = s.wide("Широкий").await;
    let (client_id, sub) = s.buyer(&tariff, 8_110).await;
    let quiet = QuotaInput {
        cut_squad: None,
        ..quota(10.0)
    };
    let rule = s.add(&quiet).await;
    s.kit.services.alerts().collect().await.unwrap();
    s.scan().await;
    s.spend(&sub, GAMES, gib(12));
    let updates = s.updates();
    assert_eq!(s.scan().await.exceeded, 1);
    assert_eq!(s.updates(), updates);
    let told = s.told(client_id).await;
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].0, TEMPLATE_WARNING);
    s.pass(5);
    let alerts = s.kit.services.alerts().collect().await.unwrap();
    let traffic: Vec<_> = alerts
        .iter()
        .filter(|a| a.kind == AlertKind::Traffic)
        .collect();
    assert_eq!(traffic.len(), 1, "{alerts:?}");
    assert!(traffic[0].html.contains("Игровые серверы"));

    quotas::save(
        &s.kit.services.module_context(),
        Some(rule),
        &QuotaInput {
            fallback_squad: Some(uuid(3)),
            ..quota(5.0)
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(s.scan().await.cut, 1);
    assert_eq!(s.squads(&sub).await, [1, 3]);
    s.set_squads(&sub, &[9]).await;
    assert_eq!(s.lift(60 * 24).await, 0, "сначала ждём час");
    assert_eq!(s.squads(&sub).await, [9]);
    assert_eq!(s.lift(61).await, 1);
    assert_eq!(s.squads(&sub).await, [9], "ручной выбор не затирается");
    assert_eq!(
        s.events(&sub).await.last().unwrap().lift_reason.as_deref(),
        Some("changed")
    );
    s.kit.db.cleanup().await;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Cut,
    Return,
    Limit(u128),
    Unlimit(u128),
    Measure(u128),
    Unmeasure,
    Grace,
    Ungrace,
}

impl Stand {
    async fn hold_squad(&self, sub: &Subscription, squad: u128) -> Vec<Uuid> {
        let restriction = sn_modules::TrafficRestriction::Squad {
            squad: uuid(squad),
            previous: Vec::new(),
        };
        let answer = self
            .kit
            .services
            .subscriptions()
            .restrict_traffic(sub.id, &restriction)
            .await
            .unwrap();
        let sn_modules::Restricted::Applied { previous_squads } = answer else {
            panic!("ограничение должно примениться: {answer:?}");
        };
        previous_squads
    }

    async fn limit(&self, sub: &Subscription, squad: u128) {
        use crate::Clock;
        let previous = self.hold_squad(sub, squad).await;
        sqlx::query(
            "WITH rule AS (INSERT INTO traffic_limit_rules (period, limit_bytes, restriction, squad_uuid) \
                 VALUES ('week', 1, 'squad', $2) RETURNING id) \
             INSERT INTO traffic_exceeds (rule_id, subscription_id, client_id, period, window_start, window_end, limit_bytes, \
                 used_bytes, warn, alert, restriction, squad_uuid, previous_squads, exceeded_at, restricted_at, lift_due_at) \
             SELECT rule.id, s.id, s.client_id, 'week', $4, $4 + interval '90 days', 1, 2, false, false, 'squad', $2, $3, $4, $4, \
                 $4 + interval '90 days' FROM subscriptions s, rule WHERE s.id = $1",
        )
        .bind(sub.id.0)
        .bind(uuid(squad))
        .bind(serde_json::json!(previous))
        .bind(self.clock.now())
        .execute(self.kit.services.store().pool())
        .await
        .unwrap();
    }

    async fn unlimit(&self, sub: &Subscription, squad: u128) {
        use crate::Clock;
        sqlx::query(
            "UPDATE traffic_exceeds SET lift_due_at = $3 WHERE subscription_id = $1 AND squad_uuid = $2",
        )
        .bind(sub.id.0)
        .bind(uuid(squad))
        .bind(self.clock.now())
        .execute(self.kit.services.store().pool())
        .await
        .unwrap();
        let report = limits::lift_due(&self.kit.services.module_context(), self.clock.now(), false)
            .await
            .unwrap();
        assert_eq!(report.failed, 0);
    }

    async fn measure(&self, sub: &Subscription, squad: u128) {
        use crate::Clock;
        let previous = self.hold_squad(sub, squad).await;
        assert!(!previous.is_empty());
        sqlx::query(
            "INSERT INTO automation_measures (subscription_id, client_id, rule_name, kind, squad_uuid, previous_squads, applied_at) \
             SELECT id, client_id, 'Проверка', 'squad', $2, $3, $4 FROM subscriptions WHERE id = $1",
        )
        .bind(sub.id.0)
        .bind(uuid(squad))
        .bind(serde_json::json!(previous))
        .bind(self.clock.now())
        .execute(self.kit.services.store().pool())
        .await
        .unwrap();
    }

    async fn unmeasure(&self, sub: &Subscription) {
        use sn_modules::catalog::automations::{self, store};
        let ctx = self.kit.services.module_context();
        let measure = {
            let mut conn = ctx.store.conn().await.unwrap();
            store::active_measure(&mut conn, sub.id.0, store::MeasureKind::Squad)
                .await
                .unwrap()
                .unwrap()
        };
        automations::lift(&ctx, &measure, "проверка", None)
            .await
            .unwrap();
    }

    async fn run(&self, sub: &Subscription, step: Step) {
        let ctx = self.kit.services.module_context();
        self.pass(1);
        match step {
            Step::Cut => {
                self.spend(sub, GAMES, gib(12));
                assert_eq!(self.scan().await.cut, 1);
            }
            Step::Return => {
                let event = self.events(sub).await[0].id;
                let admin = crate::scenario_tests::owner(&self.kit.services).await;
                quotas::lift_by_admin(&ctx, event, admin).await.unwrap();
            }
            Step::Limit(squad) => self.limit(sub, squad).await,
            Step::Unlimit(squad) => self.unlimit(sub, squad).await,
            Step::Measure(squad) => self.measure(sub, squad).await,
            Step::Unmeasure => self.unmeasure(sub).await,
            Step::Grace => {
                set_grace(self).await;
                expire(self, sub).await;
                let at = self.pass(1);
                let granted = self.kit.services.autorenew().grant_grace(at).await.unwrap();
                assert_eq!(granted, 1);
            }
            Step::Ungrace => {
                let at = self.pass(60 * 72);
                self.kit.services.autorenew().grant_grace(at).await.unwrap();
            }
        }
    }
}

fn orders(steps: &[Step]) -> Vec<Vec<Step>> {
    if steps.is_empty() {
        return vec![Vec::new()];
    }
    (0..steps.len())
        .flat_map(|at| {
            let mut rest = steps.to_vec();
            let first = rest.remove(at);
            orders(&rest).into_iter().map(move |mut tail| {
                tail.insert(0, first);
                tail
            })
        })
        .collect()
}

#[tokio::test]
async fn автоматизация_не_снимает_сквад_который_ещё_держит_правило() {
    let Some(s) = stand().await else { return };
    let tariff = s.wide("Широкий").await;
    for (telegram_id, lifts) in [
        (8_401, [Step::Unmeasure, Step::Unlimit(3)]),
        (8_402, [Step::Unlimit(3), Step::Unmeasure]),
    ] {
        let (_, sub) = s.buyer(&tariff, telegram_id).await;
        s.run(&sub, Step::Measure(3)).await;
        s.run(&sub, Step::Limit(3)).await;
        assert_eq!(s.squads(&sub).await, [3]);
        s.run(&sub, lifts[0]).await;
        assert_eq!(s.squads(&sub).await, [3], "первым снято {:?}", lifts[0]);
        s.run(&sub, lifts[1]).await;
        assert_eq!(s.squads(&sub).await, [1, 2], "вторым снято {:?}", lifts[1]);
    }
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn после_снятия_всех_ограничений_в_любом_порядке_у_клиента_все_сквады_тарифа() {
    let stacks: [(&[Step], &[Step], Option<Uuid>); 9] = [
        (&[Step::Limit(1)], &[Step::Return, Step::Unlimit(1)], None),
        (
            &[Step::Limit(3)],
            &[Step::Return, Step::Unlimit(3)],
            Some(uuid(3)),
        ),
        (
            &[Step::Measure(3), Step::Limit(4)],
            &[Step::Return, Step::Unmeasure, Step::Unlimit(4)],
            None,
        ),
        (
            &[Step::Measure(3), Step::Limit(3)],
            &[Step::Return, Step::Unmeasure, Step::Unlimit(3)],
            None,
        ),
        (
            &[Step::Limit(3), Step::Limit(4)],
            &[Step::Return, Step::Unlimit(3), Step::Unlimit(4)],
            None,
        ),
        (
            &[Step::Limit(1), Step::Limit(4)],
            &[Step::Return, Step::Unlimit(1), Step::Unlimit(4)],
            None,
        ),
        (
            &[Step::Limit(1), Step::Grace],
            &[Step::Return, Step::Unlimit(1), Step::Ungrace],
            None,
        ),
        (
            &[Step::Measure(3), Step::Grace],
            &[Step::Return, Step::Unmeasure, Step::Ungrace],
            None,
        ),
        (
            &[Step::Measure(3), Step::Limit(4), Step::Grace],
            &[
                Step::Return,
                Step::Unmeasure,
                Step::Unlimit(4),
                Step::Ungrace,
            ],
            None,
        ),
    ];
    let Some(s) = stand().await else { return };
    let tariff = s.wide("Широкий").await;
    let ctx = s.kit.services.module_context();
    let mut known = s.kit.remna.squads();
    known.push(sn_remnawave::InternalSquad {
        uuid: uuid(4),
        ..known[0].clone()
    });
    s.kit.remna.set_squads(known);
    let mut lost = Vec::new();
    let mut telegram_id = 8_200;
    for (applied, lifted, fallback_squad) in stacks {
        let rule = s
            .add(&QuotaInput {
                period: QuotaPeriod::Month,
                fallback_squad,
                ..quota(10.0)
            })
            .await;
        s.scan().await;
        for order in orders(lifted) {
            telegram_id += 1;
            let (_, sub) = s.buyer(&tariff, telegram_id).await;
            s.run(&sub, Step::Cut).await;
            for step in applied {
                s.run(&sub, *step).await;
            }
            for step in &order {
                s.run(&sub, *step).await;
            }
            let squads = s.squads(&sub).await;
            if squads != [1, 2] {
                lost.push(format!("{applied:?} -> {order:?}: {squads:?}"));
            }
        }
        let mut conn = ctx.store.conn().await.unwrap();
        quotas::store::delete_rule(&mut conn, rule).await.unwrap();
    }
    assert!(lost.is_empty(), "{lost:#?}");
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn пока_модуль_выключен_расход_не_считается() {
    let Some(s) = stand().await else { return };
    let services = &s.kit.services;
    let ctx = services.module_context();
    let tariff = s.wide("Широкий").await;
    let (_, sub) = s.buyer(&tariff, 8_190).await;
    s.add(&QuotaInput {
        period: QuotaPeriod::Month,
        ..quota(10.0)
    })
    .await;
    s.scan().await;
    s.spend(&sub, GAMES, gib(4));
    s.scan().await;
    let switch = |on| {
        services
            .modules()
            .set_enabled(services.store(), ModuleId::Limits, on, None)
    };
    switch(false).await.unwrap();
    LimitsModule
        .run_task(&ctx, limits::LIFT_TASK)
        .await
        .unwrap();
    s.spend(&sub, GAMES, gib(50));
    s.pass(60);
    switch(true).await.unwrap();
    assert_eq!(s.scan().await.exceeded, 0);
    s.spend(&sub, GAMES, gib(5));
    assert_eq!(s.scan().await.exceeded, 0);
    s.spend(&sub, GAMES, gib(1));
    assert_eq!(s.scan().await.cut, 1);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn пакет_купленный_до_первой_проверки_нового_периода_прибавляется_к_квоте() {
    let Some(s) = stand().await else { return };
    let tariff = packed(&s).await;
    let (client_id, sub) = s.buyer(&tariff, 8_120).await;
    s.add(&quota(10.0)).await;
    s.scan().await;
    s.spend(&sub, GAMES, gib(1));
    s.scan().await;
    s.pass(60 * 12);
    buy_pack(&s, client_id, &sub).await;
    s.scan().await;
    s.spend(&sub, GAMES, gib(15));
    assert_eq!(s.scan().await.cut, 0, "квота вместе с пакетом 20 ГБ");
    s.spend(&sub, GAMES, gib(6));
    assert_eq!(s.scan().await.cut, 1);
    assert_eq!(s.events(&sub).await[0].limit_bytes, gib(20));
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn отказ_remnawave_считается_попыткой_и_не_выдаётся_за_снятие() {
    let Some(s) = stand().await else { return };
    let ctx = s.kit.services.module_context();
    let tariff = s.wide("Широкий").await;
    let (_, sub) = s.buyer(&tariff, 8_130).await;
    let rule = s.add(&quota(10.0)).await;
    s.scan().await;
    s.spend(&sub, GAMES, gib(12));
    let updates = s.updates();
    for _ in 0..5 {
        s.kit.remna.fail_on("update_user", Fault::Forbidden);
        assert_eq!(s.scan().await.cut, 0);
    }
    assert_eq!(s.scan().await.cut, 0);
    assert_eq!(s.updates() - updates, 5, "после пяти отказов не пробуем");
    let started: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT cut_started_at FROM node_quota_events")
            .fetch_one(s.kit.services.store().pool())
            .await
            .unwrap();
    assert!(started.is_none(), "снятия не было");
    let problem = {
        let mut conn = ctx.store.conn().await.unwrap();
        quotas::store::rule(&mut conn, rule, false)
            .await
            .unwrap()
            .unwrap()
            .problem
    };
    assert!(problem.unwrap().contains("отказала"));
    assert_eq!(s.squads(&sub).await, [1, 2]);
    let input = QuotaInput {
        fallback_squad: Some(uuid(3)),
        ..quota(10.0)
    };
    quotas::save(&ctx, Some(rule), &input, None).await.unwrap();
    assert_eq!(s.scan().await.cut, 1, "исправленное правило пробует снова");
    assert_eq!(s.squads(&sub).await, [1, 3]);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn сквад_снятый_посреди_выдачи_заказа_возвращается() {
    let Some(s) = stand().await else { return };
    let services = &s.kit.services;
    let tariff = s.wide("Широкий").await;
    let (client_id, sub) = s.buyer(&tariff, 8_140).await;
    s.add(&quota(10.0)).await;
    s.scan().await;
    let order = buy_with_balance(services, client_id, cart(&tariff, 30, Some(&sub))).await;
    let pool = services.store().pool();
    sqlx::query("ALTER TABLE orders ADD CONSTRAINT stop CHECK (status <> 'fulfilled') NOT VALID")
        .execute(pool)
        .await
        .unwrap();
    let first = services.fulfillment().run(order.id).await;
    assert!(
        !matches!(first, Ok(FulfillmentOutcome::Done { .. })),
        "{first:?}"
    );
    sqlx::query("ALTER TABLE orders DROP CONSTRAINT stop")
        .execute(pool)
        .await
        .unwrap();
    s.spend(&sub, GAMES, gib(12));
    assert_eq!(s.scan().await.cut, 1);
    assert_eq!(s.squads(&sub).await, [1]);
    let second = services.fulfillment().run(order.id).await.unwrap();
    assert!(
        matches!(second, FulfillmentOutcome::Done { .. }),
        "{second:?}"
    );
    assert_eq!(s.lift(1).await, 1);
    assert_eq!(s.squads(&sub).await, [1, 2]);
    assert_eq!(
        s.events(&sub).await[0].lift_reason.as_deref(),
        Some("renewal")
    );
    s.kit.db.cleanup().await;
}

fn sold(gb: f64) -> QuotaInput {
    QuotaInput {
        period: QuotaPeriod::Month,
        sell: true,
        show_client: true,
        ..quota(gb)
    }
}

impl Stand {
    async fn extra(&self, rule: i64, sub: &Subscription) -> i64 {
        sqlx::query_scalar(
            "SELECT extra_bytes FROM node_quota_counters WHERE rule_id = $1 AND subscription_id = $2",
        )
        .bind(rule)
        .bind(sub.id.0)
        .fetch_one(self.kit.services.store().pool())
        .await
        .unwrap()
    }

    async fn toggle(&self, rule: i64, input: &QuotaInput, enabled: bool) {
        let input = QuotaInput {
            enabled,
            ..input.clone()
        };
        quotas::save(
            &self.kit.services.module_context(),
            Some(rule),
            &input,
            None,
        )
        .await
        .unwrap();
    }

    async fn give_back(&self, order: &Order, minor: Option<i64>) {
        let services = &self.kit.services;
        let (admin, _) = services
            .auth()
            .upsert_owner("owner@example.com", "очень-надёжный-пароль")
            .await
            .unwrap();
        let payment = {
            let mut conn = services.store().conn().await.unwrap();
            conn.payments().for_order(order.id).await.unwrap().remove(0)
        };
        services
            .inbox()
            .refund(
                payment.id,
                &crate::inbox::RefundCommand {
                    amount: minor
                        .map(|m| sn_domain::money::Amount::new(m, payment.amount.currency)),
                    method: RefundMethod::Balance,
                    subscription_action: RefundSubscriptionAction::Keep,
                    reason: None,
                    key: None,
                    outside: false,
                    stop_autorenew: None,
                },
                admin,
            )
            .await
            .unwrap();
    }

    async fn refund_note(&self, order: &Order) -> Option<String> {
        let services = &self.kit.services;
        let payment = {
            let mut conn = services.store().conn().await.unwrap();
            conn.payments().for_order(order.id).await.unwrap().remove(0)
        };
        services
            .inbox()
            .refund_options(payment.id)
            .await
            .unwrap()
            .quota
    }

    async fn views(&self, client_id: ClientId) -> Vec<crate::subscriptions::SubscriptionView> {
        self.kit
            .services
            .subscriptions()
            .list_for_client(client_id)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn пакет_на_безлимитном_тарифе_прибавляется_к_квоте_один_раз() {
    let Some(s) = stand().await else { return };
    let services = &s.kit.services;
    let tariff = with_packs(&s, None).await;
    let (client_id, sub) = s.buyer(&tariff, 8_200).await;
    credit(services, client_id, 10_000).await;
    let refused = order_pack(&s, client_id, &sub).await;
    assert!(refused.is_err(), "без квоты докупать нечего");
    assert!(
        !s.views(client_id).await[0]
            .tariff
            .as_ref()
            .unwrap()
            .sells_traffic
    );
    let rule = s.add(&sold(10.0)).await;
    s.scan().await;
    s.spend(&sub, GAMES, gib(13));
    assert_eq!(s.scan().await.cut, 1);
    assert_eq!(s.told(client_id).await[0].1["buy"], sub.id.0);
    let view = s.views(client_id).await.remove(0);
    assert!(view.tariff.unwrap().sells_traffic);
    assert_eq!(view.quotas.len(), 1);
    assert_eq!(view.quotas[0].used_bytes, 13 * GIB);
    assert_eq!(view.quotas[0].limit_bytes, 10 * GIB);
    assert!(view.quotas[0].cut);

    let updates = s.updates();
    let order = order_pack(&s, client_id, &sub).await.unwrap();
    assert!(order.quote.lines[0].label.contains("«Игровые серверы»"));
    services.fulfillment().run(order.id).await.unwrap();
    assert_eq!(s.updates(), updates, "лимит в Remnawave не меняется");
    assert_eq!(s.extra(rule, &sub).await, gib(13));
    for _ in 0..2 {
        services
            .subscriptions()
            .apply_quota_addon(order.id, sub.id, 10 * GIB, &[rule])
            .await
            .unwrap();
        services.fulfillment().run(order.id).await.unwrap();
    }
    assert_eq!(
        s.extra(rule, &sub).await,
        gib(13),
        "повтор ничего не прибавил"
    );
    assert_eq!(s.lift(1).await, 1);
    assert_eq!(s.squads(&sub).await, [1, 2]);
    s.spend(&sub, GAMES, gib(9));
    assert_eq!(s.scan().await.cut, 0);
    s.spend(&sub, GAMES, gib(2));
    assert_eq!(s.scan().await.cut, 1);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn выключенная_после_оплаты_квота_отправляет_заказ_в_разбор_а_не_теряет_его() {
    let Some(s) = stand().await else { return };
    let services = &s.kit.services;
    let tariff = with_packs(&s, None).await;
    let (client_id, sub) = s.buyer(&tariff, 8_210).await;
    s.spend(&sub, GAMES, gib(1));
    let input = sold(10.0);
    let rule = s.add(&input).await;
    s.scan().await;
    credit(services, client_id, 10_000).await;
    let first = order_pack(&s, client_id, &sub).await.unwrap();
    s.toggle(rule, &input, false).await;
    let outcome = services.fulfillment().run(first.id).await.unwrap();
    assert!(
        matches!(&outcome, FulfillmentOutcome::Review { reason } if reason.contains("квот")),
        "{outcome:?}"
    );
    assert_eq!(order(services, first.id).await.status, OrderStatus::Review);
    assert!(order_pack(&s, client_id, &sub).await.is_err());
    s.toggle(rule, &input, true).await;
    s.scan().await;
    services
        .subscriptions()
        .apply_quota_addon(first.id, sub.id, 10 * GIB, &[rule])
        .await
        .unwrap();
    assert_eq!(s.extra(rule, &sub).await, gib(10));

    let second = order_pack(&s, client_id, &sub).await.unwrap();
    s.give_back(&second, None).await;
    assert!(
        services
            .subscriptions()
            .apply_quota_addon(second.id, sub.id, 10 * GIB, &[rule])
            .await
            .is_err(),
        "после возврата денег пакет не выдаётся"
    );
    assert_eq!(s.extra(rule, &sub).await, gib(10));
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn возврат_денег_забирает_гигабайты_из_квоты() {
    let Some(s) = stand().await else { return };
    let tariff = with_packs(&s, None).await;
    let (client_id, sub) = s.buyer(&tariff, 8_220).await;
    s.spend(&sub, GAMES, gib(1));
    let rule = s.add(&sold(10.0)).await;
    s.scan().await;
    let first = buy_pack(&s, client_id, &sub).await;
    let second = buy_pack(&s, client_id, &sub).await;
    assert_eq!(s.extra(rule, &sub).await, gib(20));
    let note = s.refund_note(&first).await.unwrap();
    assert!(note.contains("«Игровые серверы»"), "{note}");
    s.give_back(&first, Some(10)).await;
    assert_eq!(s.extra(rule, &sub).await, gib(20), "частичный возврат");
    s.give_back(&first, None).await;
    assert_eq!(s.extra(rule, &sub).await, gib(10));
    s.spend(&sub, GAMES, gib(21));
    assert_eq!(s.scan().await.cut, 1);

    s.renew(client_id, &tariff, &sub).await;
    assert_eq!(s.squads(&sub).await, [1, 2]);
    assert!(s.refund_note(&second).await.unwrap().contains("сгорел"));
    let third = buy_pack(&s, client_id, &sub).await;
    s.give_back(&second, None).await;
    assert_eq!(
        s.extra(rule, &sub).await,
        gib(10),
        "возврат старого пакета не трогает новый"
    );
    assert_eq!(
        order(&s.kit.services, third.id).await.status,
        OrderStatus::Fulfilled
    );
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn пакет_прибавляется_только_к_квотам_которые_его_продают() {
    let Some(s) = stand().await else { return };
    let tariff = with_packs(&s, None).await;
    let (client_id, sub) = s.buyer(&tariff, 8_230).await;
    s.spend(&sub, GAMES, gib(1));
    s.spend(&sub, OTHER, gib(1));
    let games = s.add(&sold(10.0)).await;
    let other = s
        .add(&QuotaInput {
            title: "Обычные".into(),
            nodes: vec![uuid(OTHER)],
            cut_squad: Some(uuid(1)),
            ..sold(5.0)
        })
        .await;
    let closed = s
        .add(&QuotaInput {
            title: "Без продажи".into(),
            sell: false,
            show_client: false,
            ..sold(50.0)
        })
        .await;
    s.scan().await;
    let view = s.views(client_id).await.remove(0);
    let titles: Vec<&str> = view.quotas.iter().map(|q| q.title.as_str()).collect();
    assert_eq!(titles, ["Игровые серверы", "Обычные"]);
    let bought = buy_pack(&s, client_id, &sub).await;
    assert!(
        bought.quote.lines[0]
            .label
            .contains("«Игровые серверы», «Обычные»")
    );
    assert_eq!(s.extra(games, &sub).await, gib(10));
    assert_eq!(s.extra(other, &sub).await, gib(10));
    assert_eq!(s.extra(closed, &sub).await, 0);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn на_тарифе_с_лимитом_пакет_по_прежнему_идёт_и_в_лимит_и_в_квоту() {
    let Some(s) = stand().await else { return };
    let tariff = packed(&s).await;
    let (client_id, sub) = s.buyer(&tariff, 8_240).await;
    s.spend(&sub, GAMES, gib(1));
    let rule = s.add(&sold(10.0)).await;
    s.scan().await;
    let bought = buy_pack(&s, client_id, &sub).await;
    assert!(!bought.quote.lines[0].label.contains('«'));
    assert_eq!(s.extra(rule, &sub).await, gib(10));
    assert_eq!(remna_user(&s.kit, &sub).await.traffic_limit_bytes, gib(110));
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn заранее_предупреждает_один_раз_за_период() {
    let Some(s) = stand().await else { return };
    let tariff = with_packs(&s, None).await;
    let (client_id, sub) = s.buyer(&tariff, 8_250).await;
    let (sudden_id, sudden) = s.buyer(&tariff, 8_251).await;
    s.add(&QuotaInput {
        period: QuotaPeriod::Day,
        early_percent: Some(80),
        ..sold(10.0)
    })
    .await;
    s.scan().await;
    s.spend(&sub, GAMES, gib(7));
    s.scan().await;
    assert!(s.told(client_id).await.is_empty());
    s.spend(&sub, GAMES, gib(1));
    s.spend(&sudden, GAMES, gib(15));
    s.scan().await;
    s.scan().await;
    let told = s.told(client_id).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].0, TEMPLATE_EARLY);
    assert_eq!(told[0].1["left_bytes"], gib(2));
    assert_eq!(told[0].1["buy"], sub.id.0);
    let told = s.told(sudden_id).await;
    assert_eq!(told.len(), 1, "порог и квота вместе: {told:?}");
    assert_eq!(told[0].0, TEMPLATE_CUT);
    s.pass(60 * 24);
    s.scan().await;
    s.spend(&sub, GAMES, gib(9));
    s.scan().await;
    assert_eq!(
        s.told(client_id).await.len(),
        2,
        "новый период — новое предупреждение"
    );
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn без_новых_полей_клиент_квоту_не_видит_и_не_покупает() {
    let Some(s) = stand().await else { return };
    let services = &s.kit.services;
    let tariff = with_packs(&s, None).await;
    let (client_id, sub) = s.buyer(&tariff, 8_260).await;
    let old = serde_json::json!({
        "enabled": true, "title": "Старое", "nodes": [uuid(GAMES)], "audience": "all", "traffic": "any",
        "period": "month", "limit_gb": 10.0, "warn": true, "cut_squad": uuid(2),
    });
    let input: QuotaInput = serde_json::from_value(old).unwrap();
    assert!(!input.sell && !input.show_client && input.early_percent.is_none());
    s.add(&input).await;
    s.scan().await;
    s.spend(&sub, GAMES, gib(12));
    assert_eq!(s.scan().await.cut, 1);
    let view = s.views(client_id).await.remove(0);
    assert!(view.quotas.is_empty() && !view.tariff.as_ref().unwrap().sells_traffic);
    assert!(serde_json::to_value(&view).unwrap().get("quotas").is_none());
    assert!(s.told(client_id).await[0].1.get("buy").is_none());
    credit(services, client_id, 10_000).await;
    assert!(order_pack(&s, client_id, &sub).await.is_err());
    let blind = QuotaInput {
        cut_squad: None,
        ..sold(10.0)
    };
    assert!(
        quotas::save(&services.module_context(), None, &blind, None)
            .await
            .is_err(),
        "продавать нечего, если сквад не снимается"
    );
    s.kit.db.cleanup().await;
}

fn kept(gb: f64) -> QuotaInput {
    QuotaInput {
        period: QuotaPeriod::Day,
        carry: true,
        ..sold(gb)
    }
}

#[tokio::test]
async fn докупленный_остаток_переживает_границу_периода_и_продление() {
    let Some(s) = stand().await else { return };
    let tariff = with_packs(&s, None).await;
    let (client_id, sub) = s.buyer(&tariff, 8_270).await;
    let (burning_id, burning) = s.buyer(&tariff, 8_271).await;
    let rule = s.add(&kept(10.0)).await;
    let burns = s
        .add(&QuotaInput {
            carry: false,
            ..kept(10.0)
        })
        .await;
    s.scan().await;
    for (client_id, sub) in [(client_id, &sub), (burning_id, &burning)] {
        s.spend(sub, GAMES, gib(1));
        s.scan().await;
        buy_pack(&s, client_id, sub).await;
    }
    assert!(s.views(client_id).await[0].quotas[0].carry);
    s.spend(&sub, GAMES, gib(13));
    s.scan().await;
    s.pass(60 * 24);
    assert_eq!(
        s.views(client_id).await[0].quotas[0].limit_bytes,
        16 * GIB,
        "до первой проверки нового периода остаток уже виден"
    );
    s.scan().await;
    assert_eq!(s.extra(rule, &sub).await, gib(6));
    assert_eq!(s.extra(rule, &burning).await, gib(10));
    assert_eq!(s.extra(burns, &burning).await, 0);

    s.spend(&sub, GAMES, gib(12));
    s.scan().await;
    s.renew(client_id, &tariff, &sub).await;
    assert_eq!(s.extra(rule, &sub).await, gib(4));
    s.scan().await;
    assert_eq!(s.extra(rule, &sub).await, gib(4));
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn остаток_не_теряется_у_клиента_без_единого_подключения() {
    let Some(s) = stand().await else { return };
    let tariff = with_packs(&s, None).await;
    let (client_id, sub) = s.buyer(&tariff, 8_280).await;
    let rule = s.add(&kept(10.0)).await;
    s.scan().await;
    buy_pack(&s, client_id, &sub).await;
    buy_pack(&s, client_id, &sub).await;
    assert_eq!(s.extra(rule, &sub).await, gib(20));
    for _ in 0..3 {
        s.pass(60 * 24);
        s.scan().await;
        assert_eq!(s.extra(rule, &sub).await, gib(20));
    }
    s.spend(&sub, GAMES, gib(31));
    assert_eq!(s.scan().await.cut, 1);
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn возврат_денег_забирает_только_неизрасходованный_перенос() {
    let Some(s) = stand().await else { return };
    let tariff = with_packs(&s, None).await;
    let (client_id, sub) = s.buyer(&tariff, 8_290).await;
    let rule = s.add(&kept(10.0)).await;
    s.scan().await;
    let first = buy_pack(&s, client_id, &sub).await;
    s.spend(&sub, GAMES, gib(14));
    s.scan().await;
    s.pass(60 * 24);
    s.scan().await;
    assert_eq!(s.extra(rule, &sub).await, gib(6));
    buy_pack(&s, client_id, &sub).await;
    assert_eq!(s.extra(rule, &sub).await, gib(16));
    assert!(
        s.refund_note(&first)
            .await
            .unwrap()
            .contains("неизрасходованное")
    );
    s.give_back(&first, None).await;
    assert_eq!(
        s.extra(rule, &sub).await,
        gib(10),
        "второй пакет остался целым"
    );
    s.kit.db.cleanup().await;
}

#[tokio::test]
async fn частая_проверка_касается_только_квот() {
    let Some(s) = stand().await else { return };
    let services = &s.kit.services;
    let tariff = s.wide("Широкий").await;
    s.buyer(&tariff, 8_300).await;
    let ctx = services.module_context();
    let calls = || s.kit.remna.calls_of("node_users_usage").len();
    s.add(&quota(10.0)).await;
    s.scan().await;
    let usual = calls();
    s.pass(60);
    LimitsModule
        .run_task(&ctx, limits::QUOTA_TASK)
        .await
        .unwrap();
    assert_eq!(calls(), usual, "по умолчанию отдельной проверки нет");
    let pace = |minutes: &str| serde_json::json!({ "quota_minutes": minutes });
    let save = async |value: serde_json::Value| {
        services
            .modules()
            .set_config(
                services.store(),
                ModuleId::Limits,
                sn_modules::ModuleConfig::from_value(&value),
                None,
            )
            .await
    };
    assert!(save(pace("1")).await.is_err());
    save(pace("5")).await.unwrap();
    LimitsModule
        .run_task(&ctx, limits::QUOTA_TASK)
        .await
        .unwrap();
    let often = calls();
    assert!(often > usual);
    s.pass(3);
    LimitsModule
        .run_task(&ctx, limits::QUOTA_TASK)
        .await
        .unwrap();
    LimitsModule
        .run_task(&ctx, limits::SCAN_TASK)
        .await
        .unwrap();
    assert_eq!(calls(), often, "раньше срока и общей задачей не проверяем");
    s.pass(2);
    LimitsModule
        .run_task(&ctx, limits::QUOTA_TASK)
        .await
        .unwrap();
    assert!(calls() > often);
    s.kit.db.cleanup().await;
}
