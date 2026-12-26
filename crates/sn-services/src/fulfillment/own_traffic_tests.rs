use super::*;
use crate::Actor;
use crate::checkout::CartRequest;
use crate::checkout::testkit::*;
use crate::clients::{GrantRequest, GrantTraffic};
use crate::subscriptions::LimitsChange;
use crate::tariffs::ApplyReport;
use sn_domain::ids::{AdminId, CategoryId, ClientId, PeriodId};
use sn_domain::tariff::{CurrencyPrices, DevicePolicy, Tariff};
use sn_domain::traffic::{GIB, TrafficPolicy, TrafficReset, TrafficStrategy};
use sn_remnawave::fake::Fault;
use sn_store::{NewPeriod, NewTariff};

const ADMIN: Actor = Actor::Admin(AdminId(1));
const MIGRATION: &str = include_str!("../../../sn-store/migrations/1773_own_traffic.sql");

#[derive(Clone, Copy)]
struct Terms {
    general: Option<u64>,
    long: Option<u64>,
    reset: TrafficReset,
    devices: u32,
    squad: u128,
}

const BASE: Terms = Terms {
    general: Some(100),
    long: Some(300),
    reset: TrafficReset::Month,
    devices: 3,
    squad: 1,
};

fn draft(category_id: CategoryId, terms: Terms, ids: Option<[PeriodId; 2]>) -> NewTariff {
    NewTariff {
        traffic_addon: None,
        category_id,
        name: "Базовый".into(),
        description: None,
        on_sale: true,
        sort: 0,
        devices: DevicePolicy {
            included: terms.devices,
            extra: None,
        },
        traffic: TrafficPolicy {
            limit_bytes: terms.general.map(|gb| gb * GIB),
            reset: terms.reset,
        },
        squads: vec![squad(terms.squad)],
        external_squad: None,
        periods: [(30, 299, None), (90, 699, terms.long)]
            .into_iter()
            .enumerate()
            .map(|(sort, (days, usd, own))| NewPeriod {
                id: ids.map(|ids| ids[sort]),
                traffic_limit_bytes: own.map(|gb| gb * GIB),
                days,
                prices: CurrencyPrices {
                    usd: Some(usd),
                    rub: None,
                },
                stars: None,
                sort: sort as i32,
                active: true,
            })
            .collect(),
    }
}

struct Shop {
    kit: Kit,
    category: CategoryId,
    tariff: Tariff,
}

impl Shop {
    async fn open(terms: Terms) -> Option<Shop> {
        let kit = kit().await?;
        let category = category(&kit.services, "Тарифы").await;
        let tariff = {
            let mut conn = kit.services.store().conn().await.unwrap();
            conn.tariffs()
                .create(&draft(category, terms, None))
                .await
                .unwrap()
        };
        Some(Shop {
            kit,
            category,
            tariff,
        })
    }

    fn month(&self) -> PeriodId {
        self.tariff.periods[0].id
    }

    fn long(&self) -> PeriodId {
        self.tariff.periods[1].id
    }

    async fn edit(&mut self, terms: Terms) -> ApplyReport {
        let before = self.tariff.clone();
        self.save(terms).await;
        let report = self
            .kit
            .services
            .tariffs()
            .apply_to_subscribers(&before, &self.tariff)
            .await
            .unwrap();
        assert_eq!(report.failed, 0);
        report
    }

    async fn deliver(&self, order: OrderId) -> Subscription {
        let done = self.kit.services.fulfillment().run(order).await.unwrap();
        assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
        let order = order_of(&self.kit, order).await;
        subscription(&self.kit.services, &order).await
    }

    async fn paid(
        &self,
        client_id: ClientId,
        period_id: PeriodId,
        held: Option<&Subscription>,
    ) -> OrderId {
        credit(&self.kit.services, client_id, 10_000).await;
        buy_with_balance(
            &self.kit.services,
            client_id,
            CartRequest {
                tariff_id: self.tariff.id,
                period_id,
                extra_devices: 0,
                subscription_id: held.map(|s| s.id),
                promo_code: None,
            },
        )
        .await
        .id
    }

    async fn buy(
        &self,
        client_id: ClientId,
        period_id: PeriodId,
        held: Option<&Subscription>,
    ) -> Subscription {
        let order = self.paid(client_id, period_id, held).await;
        self.deliver(order).await
    }

    async fn bought(&self, number: i64, period_id: PeriodId) -> Subscription {
        let client_id = client(&self.kit.services, number).await;
        self.buy(client_id, period_id, None).await
    }

    async fn given(
        &self,
        client_id: ClientId,
        held: Option<&Subscription>,
        term: Result<PeriodId, (u32, GrantTraffic)>,
    ) -> OrderId {
        let granted = self
            .kit
            .services
            .clients()
            .grant(
                client_id,
                &GrantRequest {
                    custom_traffic: term.err().map(|(_, traffic)| traffic),
                    tariff_id: self.tariff.id,
                    period_id: term.ok(),
                    days: term.err().map(|(days, _)| days),
                    subscription_id: held.map(|s| s.id),
                    note: None,
                },
                ADMIN,
            )
            .await
            .unwrap();
        order_by_public_id(&self.kit.services, granted.order_id)
            .await
            .id
    }

    async fn grant(
        &self,
        client_id: ClientId,
        held: Option<&Subscription>,
        term: Result<PeriodId, (u32, GrantTraffic)>,
    ) -> Subscription {
        let order = self.given(client_id, held, term).await;
        self.deliver(order).await
    }

    async fn close_by_hand(&self, order: OrderId, held: &Subscription, gb: u64) {
        let fulfillment = self.kit.services.fulfillment();
        self.kit.remna.fail_on("update_user", Fault::Timeout);
        let stuck = fulfillment.run(order).await.unwrap();
        assert!(
            matches!(stuck, FulfillmentOutcome::Retry { .. }),
            "{stuck:?}"
        );
        {
            let mut conn = self.kit.services.store().conn().await.unwrap();
            conn.orders()
                .mark_review(order, "выдача не завершилась")
                .await
                .unwrap();
        }
        set_user(&self.kit, held, |user| {
            user.traffic_limit_bytes = (gb * GIB) as i64;
        })
        .await;
        fulfillment
            .mark_fulfilled(order, "Выдано вручную", ADMIN)
            .await
            .unwrap();
    }

    async fn granted(&self, number: i64, traffic: GrantTraffic) -> Subscription {
        let client_id = client(&self.kit.services, number).await;
        self.grant(client_id, None, Err((10, traffic))).await
    }

    async fn limit(&self, subscription: &Subscription, gb: Option<u64>) {
        self.kit
            .services
            .subscriptions()
            .change_limits(
                subscription.id,
                &LimitsChange {
                    traffic_limit_bytes: Some(gb.map(|gb| gb * GIB)),
                    ..Default::default()
                },
                ADMIN,
            )
            .await
            .unwrap();
    }

    async fn traffic(&self, subscription: &Subscription) -> (u64, TrafficStrategy) {
        let user = remna_user(&self.kit, subscription).await;
        (
            u64::try_from(user.traffic_limit_bytes).unwrap() / GIB,
            user.traffic_limit_strategy,
        )
    }

    async fn save(&mut self, terms: Terms) {
        let mut conn = self.kit.services.store().conn().await.unwrap();
        self.tariff = conn
            .tariffs()
            .update(
                self.tariff.id,
                &draft(self.category, terms, Some([self.month(), self.long()])),
            )
            .await
            .unwrap();
    }

    async fn upgrade(&self) {
        let mut conn = self.kit.services.store().conn().await.unwrap();
        for script in [
            "UPDATE subscriptions SET own_traffic = false",
            "UPDATE orders SET intent = intent - 'own_traffic'",
            &MIGRATION[MIGRATION.find("WITH held").unwrap()..],
        ] {
            sqlx::raw_sql(script).execute(conn.conn()).await.unwrap();
        }
    }

    async fn own(&self, subscription: &Subscription) -> bool {
        let mut conn = self.kit.services.store().conn().await.unwrap();
        sqlx::query_scalar("SELECT own_traffic FROM subscriptions WHERE id = $1")
            .bind(subscription.id.0)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    }
}

async fn order_of(kit: &Kit, id: OrderId) -> Order {
    crate::checkout::testkit::order(&kit.services, id).await
}

#[tokio::test]
async fn правка_тарифа_не_трогает_свой_объём_и_свой_сброс() {
    let Some(mut shop) = Shop::open(BASE).await else {
        return;
    };
    let month = shop.bought(301, shop.month()).await;
    let long = shop.bought(302, shop.long()).await;
    let raised = shop.bought(303, shop.month()).await;
    shop.limit(&raised, Some(250)).await;
    let freed = shop.bought(304, shop.month()).await;
    shop.limit(&freed, None).await;
    let typed = shop.granted(305, GrantTraffic::Gigabytes(37)).await;
    let picked = shop.granted(306, GrantTraffic::PeriodId(shop.long())).await;
    let usual = shop
        .granted(307, GrantTraffic::PeriodId(shop.month()))
        .await;

    let report = shop
        .edit(Terms {
            general: Some(200),
            reset: TrafficReset::Week,
            devices: 5,
            squad: 2,
            ..BASE
        })
        .await;

    assert!(report.traffic && report.devices && report.squads);
    assert_eq!((report.users, report.own_traffic), (7, 4));
    for (case, subscription, gb, strategy) in [
        ("срок без своего объёма", &month, 200, TrafficStrategy::Week),
        ("срок со своим объёмом", &long, 300, TrafficStrategy::Week),
        ("«Изменить лимиты»", &raised, 250, TrafficStrategy::Month),
        ("«Без лимита»", &freed, 0, TrafficStrategy::Month),
        ("свой объём при выдаче", &typed, 37, TrafficStrategy::Month),
        (
            "вариант другого срока",
            &picked,
            300,
            TrafficStrategy::Month,
        ),
        (
            "лимит тарифа при выдаче",
            &usual,
            200,
            TrafficStrategy::Week,
        ),
    ] {
        assert_eq!(shop.traffic(subscription).await, (gb, strategy), "{case}");
        let user = remna_user(&shop.kit, subscription).await;
        assert_eq!(user.hwid_device_limit, Some(5), "{case}");
        assert_eq!(user.squad_ids(), vec![squad(2)], "{case}");
    }
    shop.kit.db.cleanup().await;
}

#[tokio::test]
async fn новый_объём_одного_срока_получают_только_его_подписки() {
    let Some(mut shop) = Shop::open(BASE).await else {
        return;
    };
    let month = shop.bought(311, shop.month()).await;
    let long = shop.bought(312, shop.long()).await;
    let raised = shop.bought(313, shop.long()).await;
    shop.limit(&raised, Some(250)).await;
    let freed = shop.bought(314, shop.long()).await;
    shop.limit(&freed, None).await;
    let typed = shop.granted(315, GrantTraffic::Gigabytes(37)).await;

    let report = shop
        .edit(Terms {
            long: Some(400),
            ..BASE
        })
        .await;

    assert!(report.traffic);
    assert_eq!((report.users, report.own_traffic), (3, 2));
    for (case, subscription, gb) in [
        ("другой срок", &month, 100),
        ("изменённый срок", &long, 400),
        ("«Изменить лимиты»", &raised, 250),
        ("«Без лимита»", &freed, 0),
        ("свой объём при выдаче", &typed, 37),
    ] {
        assert_eq!(shop.traffic(subscription).await.0, gb, "{case}");
    }
    shop.kit.db.cleanup().await;
}

#[tokio::test]
async fn выбранный_при_выдаче_безлимит_остаётся_безлимитом() {
    let Some(mut shop) = Shop::open(Terms {
        general: None,
        ..BASE
    })
    .await
    else {
        return;
    };
    let month = shop.bought(321, shop.month()).await;
    let free = shop
        .granted(322, GrantTraffic::PeriodId(shop.month()))
        .await;
    assert_eq!(shop.traffic(&free).await.0, 0);

    shop.edit(BASE).await;

    assert_eq!(shop.traffic(&month).await.0, 100);
    assert_eq!(shop.traffic(&free).await.0, 0);
    shop.kit.db.cleanup().await;
}

#[tokio::test]
async fn оплаченный_срок_и_выдача_с_лимитом_тарифа_возвращают_объём_тарифа() {
    let Some(mut shop) = Shop::open(BASE).await else {
        return;
    };
    let renewed = shop.bought(331, shop.month()).await;
    shop.limit(&renewed, Some(250)).await;
    let paid = shop.granted(332, GrantTraffic::Gigabytes(37)).await;
    let again = shop.granted(333, GrantTraffic::Gigabytes(37)).await;
    let back = shop.bought(334, shop.month()).await;
    shop.limit(&back, Some(250)).await;
    let kept = shop.granted(335, GrantTraffic::Gigabytes(37)).await;
    shop.edit(Terms {
        general: Some(150),
        ..BASE
    })
    .await;
    assert_eq!(shop.traffic(&renewed).await.0, 250);
    assert_eq!(shop.traffic(&paid).await.0, 37);

    for held in [&renewed, &paid] {
        shop.buy(held.client_id, shop.month(), Some(held)).await;
        assert_eq!(shop.traffic(held).await.0, 150);
    }
    shop.grant(
        again.client_id,
        Some(&again),
        Err((10, GrantTraffic::PeriodId(shop.month()))),
    )
    .await;
    assert_eq!(shop.traffic(&again).await.0, 150);
    shop.limit(&back, Some(150)).await;
    shop.grant(kept.client_id, Some(&kept), Ok(shop.long()))
        .await;
    assert_eq!(shop.traffic(&kept).await.0, 300);
    shop.grant(
        kept.client_id,
        Some(&kept),
        Err((10, GrantTraffic::Gigabytes(40))),
    )
    .await;

    shop.edit(Terms {
        general: Some(200),
        ..BASE
    })
    .await;

    for (case, subscription, gb) in [
        ("продление после «Изменить лимиты»", &renewed, 200),
        ("продление после выдачи", &paid, 200),
        ("выдача с лимитом тарифа", &again, 200),
        ("прежний объём вернули вручную", &back, 200),
        ("новая выдача со своим объёмом", &kept, 40),
    ] {
        assert_eq!(shop.traffic(subscription).await.0, gb, "{case}");
    }
    shop.kit.db.cleanup().await;
}

#[tokio::test]
async fn устройства_дни_и_сверка_не_снимают_свой_объём() {
    let Some(mut shop) = Shop::open(BASE).await else {
        return;
    };
    let raised = shop.bought(341, shop.month()).await;
    shop.limit(&raised, Some(250)).await;
    let ops = shop.kit.services.subscriptions();
    ops.change_limits(
        raised.id,
        &LimitsChange {
            devices: Some(7),
            ..Default::default()
        },
        ADMIN,
    )
    .await
    .unwrap();
    ops.add_days(raised.id, 5, ADMIN).await.unwrap();
    let sync = shop.kit.services.remna_sync();
    sync.refresh_subscription(raised.id).await.unwrap();
    sync.reconcile(100).await.unwrap();

    shop.edit(Terms {
        general: Some(200),
        devices: 4,
        ..BASE
    })
    .await;
    shop.edit(Terms {
        general: Some(250),
        devices: 4,
        ..BASE
    })
    .await;
    shop.edit(Terms {
        general: Some(400),
        devices: 4,
        ..BASE
    })
    .await;

    assert_eq!(shop.traffic(&raised).await, (250, TrafficStrategy::Month));
    assert_eq!(
        remna_user(&shop.kit, &raised).await.hwid_device_limit,
        Some(7)
    );
    shop.kit.db.cleanup().await;
}

#[tokio::test]
async fn выданный_вручную_заказ_тоже_решает_чей_объём() {
    let Some(mut shop) = Shop::open(BASE).await else {
        return;
    };
    let renewed = shop.bought(371, shop.month()).await;
    shop.limit(&renewed, Some(250)).await;
    let renewal = shop
        .paid(renewed.client_id, shop.month(), Some(&renewed))
        .await;
    shop.close_by_hand(renewal, &renewed, 100).await;
    let typed = shop.bought(372, shop.month()).await;
    let grant = shop
        .given(
            typed.client_id,
            Some(&typed),
            Err((10, GrantTraffic::Gigabytes(37))),
        )
        .await;
    shop.close_by_hand(grant, &typed, 37).await;

    shop.edit(Terms {
        general: Some(200),
        ..BASE
    })
    .await;

    assert_eq!(shop.traffic(&renewed).await.0, 200);
    assert_eq!(shop.traffic(&typed).await.0, 37);
    shop.kit.db.cleanup().await;
}

#[tokio::test]
async fn обновление_узнаёт_свой_объём_прежних_подписок() {
    let Some(mut shop) = Shop::open(BASE).await else {
        return;
    };
    let month = shop.bought(351, shop.month()).await;
    let long = shop.bought(352, shop.long()).await;
    let raised = shop.bought(353, shop.month()).await;
    shop.limit(&raised, Some(250)).await;
    let freed = shop.bought(354, shop.long()).await;
    shop.limit(&freed, None).await;
    let back = shop.bought(355, shop.month()).await;
    shop.limit(&back, Some(250)).await;
    shop.limit(&back, Some(100)).await;
    let renewed = shop.bought(356, shop.month()).await;
    shop.limit(&renewed, Some(250)).await;
    shop.buy(renewed.client_id, shop.month(), Some(&renewed))
        .await;
    let devices = shop.bought(357, shop.month()).await;
    shop.kit
        .services
        .subscriptions()
        .change_limits(
            devices.id,
            &LimitsChange {
                devices: Some(7),
                ..Default::default()
            },
            ADMIN,
        )
        .await
        .unwrap();
    let lost = shop.bought(358, shop.month()).await;
    shop.limit(&lost, Some(250)).await;
    set_user(&shop.kit, &lost, |user| {
        user.traffic_limit_bytes = (100 * GIB) as i64;
    })
    .await;
    let topped = shop.bought(359, shop.month()).await;
    shop.limit(&topped, Some(250)).await;
    set_user(&shop.kit, &topped, |user| {
        user.traffic_limit_bytes = (260 * GIB) as i64;
    })
    .await;
    {
        let mut conn = shop.kit.services.store().conn().await.unwrap();
        conn.subscriptions()
            .set_extra_traffic(&ExtraTraffic {
                subscription_id: topped.id,
                bytes: 10 * GIB,
                window_started_at: None,
                window_lifetime: None,
                window_ends_at: None,
                known_base: None,
            })
            .await
            .unwrap();
    }
    let typed = shop.granted(360, GrantTraffic::Gigabytes(37)).await;
    let retyped = shop.granted(361, GrantTraffic::Gigabytes(37)).await;
    shop.limit(&retyped, Some(60)).await;
    shop.limit(&retyped, Some(37)).await;
    let picked = shop.granted(362, GrantTraffic::PeriodId(shop.long())).await;
    let usual = shop
        .granted(363, GrantTraffic::PeriodId(shop.month()))
        .await;
    let term = shop.bought(364, shop.month()).await;
    shop.grant(term.client_id, Some(&term), Ok(shop.long()))
        .await;

    shop.upgrade().await;

    let from_limits = [
        ("«Изменить лимиты»", &raised, true),
        ("«Без лимита»", &freed, true),
        ("докупленный трафик сверх своего", &topped, true),
        ("срок без своего объёма", &month, false),
        ("срок со своим объёмом", &long, false),
        ("вернули объём тарифа", &back, false),
        ("продление", &renewed, false),
        ("только устройства", &devices, false),
        ("объём уже сброшен", &lost, false),
        ("лимит тарифа при выдаче", &usual, false),
        ("выдача на срок тарифа", &term, false),
    ];
    let from_grants = [
        ("свой объём при выдаче", &typed),
        ("вернули выданный объём", &retyped),
        ("вариант другого срока", &picked),
    ];
    for (case, subscription, own) in from_limits {
        assert_eq!(shop.own(subscription).await, own, "{case}");
    }
    for (case, subscription) in from_grants {
        assert!(shop.own(subscription).await, "{case}");
    }

    shop.edit(Terms {
        general: Some(200),
        ..BASE
    })
    .await;
    for (case, subscription, gb) in [
        ("«Изменить лимиты»", &raised, 250),
        ("«Без лимита»", &freed, 0),
        ("докупленный трафик сверх своего", &topped, 260),
        ("свой объём при выдаче", &typed, 37),
        ("вариант другого срока", &picked, 300),
        ("срок без своего объёма", &month, 200),
        ("вернули объём тарифа", &back, 200),
    ] {
        assert_eq!(shop.traffic(subscription).await.0, gb, "{case}");
    }

    let short = shop.bought(365, shop.month()).await;
    shop.limit(&short, Some(250)).await;
    shop.limit(&short, Some(200)).await;
    shop.save(Terms {
        general: Some(500),
        ..BASE
    })
    .await;
    shop.upgrade().await;

    assert!(!shop.own(&short).await, "вернули прежний объём тарифа");
    assert!(
        shop.own(&raised).await,
        "журнал не зависит от правок тарифа"
    );
    for (case, subscription) in from_grants {
        assert!(
            !shop.own(subscription).await,
            "{case}: тариф меняли после выдачи"
        );
    }
    shop.kit.db.cleanup().await;
}
