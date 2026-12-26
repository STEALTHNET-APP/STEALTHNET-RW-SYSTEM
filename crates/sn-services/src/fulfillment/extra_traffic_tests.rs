use super::addon_tests::{bought, options_kit, traffic_item};
use super::*;
use crate::Actor;
use crate::checkout::testkit::*;
use crate::checkout::{CartRequest, Channel, CheckoutResult, ItemCheckoutRequest};
use crate::subscriptions::LimitsChange;
use crate::tariffs::ApplyReport;
use chrono::{DateTime, Duration as Days, Utc};
use sn_domain::ids::{AdminId, CategoryId, ClientId, PeriodId};
use sn_domain::payment::providers;
use sn_domain::tariff::{
    CurrencyPrices, DevicePolicy, Tariff, TrafficAddon, TrafficLeftover, TrafficPack,
};
use sn_domain::traffic::{GIB, TrafficPolicy, TrafficReset, TrafficStrategy};
use sn_remnawave::fake::Fault;
use sn_store::{NewPeriod, NewTariff};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::Notify;

pub(super) const ADMIN: Actor = Actor::Admin(AdminId(1));

#[derive(Clone, Copy)]
pub(super) struct Terms {
    pub(super) general: Option<u64>,
    pub(super) long: Option<u64>,
    pub(super) reset: TrafficReset,
    pub(super) leftover: TrafficLeftover,
}

pub(super) const MONTHLY: Terms = Terms {
    general: Some(100),
    long: Some(300),
    reset: TrafficReset::Month,
    leftover: TrafficLeftover::Burn,
};

pub(super) const CARRIED: Terms = Terms {
    leftover: TrafficLeftover::Carry,
    ..MONTHLY
};

pub(super) const fn general(gb: u64) -> Terms {
    Terms {
        general: Some(gb),
        ..MONTHLY
    }
}

fn draft(category_id: CategoryId, terms: Terms, ids: Option<[PeriodId; 2]>) -> NewTariff {
    NewTariff {
        category_id,
        name: "Базовый".into(),
        description: None,
        on_sale: true,
        sort: 0,
        devices: DevicePolicy {
            included: 3,
            extra: None,
        },
        traffic: TrafficPolicy {
            limit_bytes: terms.general.map(|gb| gb * GIB),
            reset: terms.reset,
        },
        traffic_addon: Some(TrafficAddon {
            packs: vec![TrafficPack {
                gb: 10,
                prices: CurrencyPrices {
                    usd: Some(150),
                    rub: None,
                },
                stars: None,
            }],
            leftover: terms.leftover,
        }),
        squads: vec![squad(1)],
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

pub(super) struct Shop {
    pub(super) kit: Kit,
    category: CategoryId,
    pub(super) tariff: Tariff,
}

impl Shop {
    pub(super) async fn open(terms: Terms) -> Option<Shop> {
        let kit = options_kit().await?;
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

    pub(super) fn month(&self) -> PeriodId {
        self.tariff.periods[0].id
    }

    pub(super) fn long(&self) -> PeriodId {
        self.tariff.periods[1].id
    }

    pub(super) async fn save(&mut self, terms: Terms) {
        let ids = [self.month(), self.long()];
        let mut conn = self.kit.services.store().conn().await.unwrap();
        self.tariff = conn
            .tariffs()
            .update(self.tariff.id, &draft(self.category, terms, Some(ids)))
            .await
            .unwrap();
    }

    pub(super) async fn edit(&mut self, terms: Terms) -> ApplyReport {
        let before = self.tariff.clone();
        self.save(terms).await;
        self.kit
            .services
            .tariffs()
            .apply_to_subscribers(&before, &self.tariff)
            .await
            .unwrap()
    }

    pub(super) async fn deliver(&self, order: OrderId) -> Subscription {
        let done = self.kit.services.fulfillment().run(order).await.unwrap();
        assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
        let order = order_of(&self.kit, order).await;
        subscription(&self.kit.services, &order).await
    }

    pub(super) async fn stuck(&self, order: OrderId) {
        let stuck = self.kit.services.fulfillment().run(order).await.unwrap();
        assert!(
            matches!(stuck, FulfillmentOutcome::Retry { .. }),
            "{stuck:?}"
        );
    }

    pub(super) async fn undelivered(&self, order: OrderId, lost_answer: bool) {
        let remna = &self.kit.remna;
        if lost_answer {
            remna.fail_on("update_user", Fault::TimeoutAfterApply);
            remna.fail_after("get_user", 1, Fault::Unavailable);
        } else {
            remna.fail_on("update_user", Fault::Unavailable);
        }
        self.stuck(order).await;
    }

    pub(super) async fn buy(&self, number: i64, period_id: PeriodId) -> Subscription {
        let client_id = client(&self.kit.services, number).await;
        self.pay(client_id, period_id, None).await
    }

    pub(super) async fn renew(&self, held: &Subscription) -> Subscription {
        self.pay(held.client_id, self.month(), Some(held)).await
    }

    async fn pay(
        &self,
        client_id: ClientId,
        period_id: PeriodId,
        held: Option<&Subscription>,
    ) -> Subscription {
        let order = self.paid(client_id, period_id, held).await;
        self.deliver(order).await
    }

    pub(super) async fn paid(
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

    pub(super) async fn pack_paid(&self, held: &Subscription) -> OrderId {
        credit(&self.kit.services, held.client_id, 10_000).await;
        let paid = self
            .kit
            .services
            .checkout()
            .start_item(
                held.client_id,
                &ItemCheckoutRequest {
                    item: traffic_item(held, 10),
                    provider: providers::BALANCE.into(),
                    method: None,
                    channel: Channel::Cabinet,
                    return_url: None,
                },
            )
            .await
            .unwrap();
        let CheckoutResult::Completed { order_id, .. } = paid else {
            panic!("оплата с баланса должна проходить сразу: {paid:?}");
        };
        order_by_public_id(&self.kit.services, order_id).await.id
    }

    pub(super) async fn pack(&self, held: &Subscription) {
        let order = self.pack_paid(held).await;
        self.deliver(order).await;
    }

    pub(super) async fn limit(&self, held: &Subscription) -> u64 {
        let user = remna_user(&self.kit, held).await;
        u64::try_from(user.traffic_limit_bytes).unwrap() / GIB
    }

    async fn extra(&self, held: &Subscription) -> u64 {
        bought(&self.kit, held)
            .await
            .map_or(0, |state| state.bytes / GIB)
    }

    pub(super) async fn state(&self, held: &Subscription) -> (u64, u64) {
        (self.limit(held).await, self.extra(held).await)
    }

    pub(super) async fn window(&self, held: &Subscription) -> Option<DateTime<Utc>> {
        bought(&self.kit, held)
            .await
            .and_then(|state| state.window_ends_at)
    }

    pub(super) async fn spend(&self, held: &Subscription, gb: u64) {
        set_user(&self.kit, held, |user| {
            user.user_traffic.used_traffic_bytes += (gb * GIB) as i64;
            user.user_traffic.lifetime_used_traffic_bytes += (gb * GIB) as i64;
        })
        .await;
    }

    pub(super) async fn reset(&self, held: &Subscription) {
        set_user(&self.kit, held, |user| {
            user.user_traffic.used_traffic_bytes = 0;
            user.last_traffic_reset_at = Some(Utc::now());
        })
        .await;
    }

    pub(super) async fn settle(&self, at: DateTime<Utc>) -> usize {
        self.kit
            .services
            .subscriptions()
            .settle_extra_traffic(at)
            .await
            .unwrap()
    }

    pub(super) async fn end_window(&self, held: &Subscription) {
        let ends = self.window(held).await.expect("у докупки нет конца");
        self.spend(held, 1).await;
        self.reset(held).await;
        assert_eq!(self.settle(ends + Days::minutes(2)).await, 1);
    }

    pub(super) fn hold(&self, method: &'static str) -> Held {
        let held = Held::default();
        let (reached, go) = (held.reached.clone(), held.go.clone());
        let first = Arc::new(AtomicBool::new(true));
        self.kit.remna.before_update(move |called| {
            let stop = called == method && first.swap(false, Ordering::SeqCst);
            let (reached, go) = (reached.clone(), go.clone());
            Box::pin(async move {
                if stop {
                    reached.notify_one();
                    go.notified().await;
                }
            })
        });
        held
    }

    pub(super) async fn close(self) {
        self.kit.db.cleanup().await;
    }
}

#[derive(Default)]
pub(super) struct Held {
    pub(super) reached: Arc<Notify>,
    go: Arc<Notify>,
}

impl Held {
    pub(super) async fn meanwhile<T>(&self, other: impl Future<Output = T>) -> T {
        self.reached.notified().await;
        tokio::pin!(other);
        let early = tokio::time::timeout(Duration::from_millis(400), &mut other).await;
        self.go.notify_one();
        match early {
            Ok(done) => done,
            Err(_) => other.await,
        }
    }
}

async fn order_of(kit: &Kit, id: OrderId) -> Order {
    crate::checkout::testkit::order(&kit.services, id).await
}

#[tokio::test]
async fn правка_тарифа_сохраняет_докупленное_а_в_конце_окна_остаётся_объём_тарифа() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let mut number = 500;
    for (month_gb, long_gb) in [(200, 400), (50, 150)] {
        shop.edit(MONTHLY).await;
        number += 10;
        let month = shop.buy(number, shop.month()).await;
        let long = shop.buy(number + 1, shop.long()).await;
        let own = shop.buy(number + 2, shop.month()).await;
        shop.kit
            .services
            .subscriptions()
            .change_limits(
                own.id,
                &LimitsChange {
                    traffic_limit_bytes: Some(Some(250 * GIB)),
                    ..Default::default()
                },
                ADMIN,
            )
            .await
            .unwrap();
        for held in [&month, &long, &own] {
            shop.pack(held).await;
        }
        assert_eq!(shop.state(&month).await, (110, 10));
        assert_eq!(shop.state(&long).await, (310, 10));
        assert_eq!(shop.state(&own).await, (260, 10));

        let report = shop
            .edit(Terms {
                general: Some(month_gb),
                long: Some(long_gb),
                ..MONTHLY
            })
            .await;

        assert_eq!(report.failed, 0);
        assert_eq!(shop.state(&month).await, (month_gb + 10, 10));
        assert_eq!(shop.state(&long).await, (long_gb + 10, 10));
        assert_eq!(shop.state(&own).await, (260, 10));

        let ends = shop.window(&month).await.unwrap();
        for held in [&month, &long, &own] {
            shop.spend(held, 1).await;
            shop.reset(held).await;
        }
        assert_eq!(shop.settle(ends + Days::minutes(2)).await, 3);
        assert_eq!(shop.state(&month).await, (month_gb, 0));
        assert_eq!(shop.state(&long).await, (long_gb, 0));
        assert_eq!(shop.state(&own).await, (250, 0));
    }
    shop.close().await;
}

#[tokio::test]
async fn правки_подряд_и_новая_докупка_не_теряют_и_не_удваивают_докупленное() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let held = shop.buy(520, shop.month()).await;
    shop.pack(&held).await;
    for gb in [200, 300, 100, 110] {
        shop.edit(general(gb)).await;
        assert_eq!(shop.state(&held).await, (gb + 10, 10));
    }
    shop.pack(&held).await;
    assert_eq!(shop.state(&held).await, (130, 20));
    shop.edit(general(200)).await;
    assert_eq!(shop.state(&held).await, (220, 20));
    shop.end_window(&held).await;
    assert_eq!(shop.state(&held).await, (200, 0));
    shop.edit(general(300)).await;
    assert_eq!(shop.state(&held).await, (300, 0));
    shop.close().await;
}

#[tokio::test]
async fn перенесённый_остаток_переживает_правку_тарифа() {
    let Some(mut shop) = Shop::open(CARRIED).await else {
        return;
    };
    let held = shop.buy(530, shop.month()).await;
    shop.pack(&held).await;
    shop.spend(&held, 103).await;
    let ends = shop.window(&held).await.unwrap();
    shop.reset(&held).await;
    assert_eq!(shop.settle(ends + Days::minutes(2)).await, 1);
    assert_eq!(shop.state(&held).await, (107, 7));

    shop.edit(Terms {
        general: Some(200),
        ..CARRIED
    })
    .await;
    assert_eq!(shop.state(&held).await, (207, 7));

    let ends = shop.window(&held).await.unwrap();
    shop.spend(&held, 205).await;
    shop.reset(&held).await;
    assert_eq!(shop.settle(ends + Days::minutes(2)).await, 1);
    assert_eq!(shop.state(&held).await, (202, 2));
    shop.close().await;
}

#[tokio::test]
async fn докупка_без_окна_живёт_после_правки_до_оплаты() {
    for (number, reset, leftover, renewed) in [
        (
            540,
            TrafficReset::OnPayment,
            TrafficLeftover::Burn,
            (200, 0),
        ),
        (
            541,
            TrafficReset::OnPayment,
            TrafficLeftover::Carry,
            (210, 10),
        ),
    ] {
        let terms = Terms {
            reset,
            leftover,
            ..MONTHLY
        };
        let Some(mut shop) = Shop::open(terms).await else {
            return;
        };
        let held = shop.buy(number, shop.month()).await;
        shop.pack(&held).await;
        shop.edit(Terms {
            general: Some(200),
            ..terms
        })
        .await;
        assert_eq!(shop.state(&held).await, (210, 10));
        assert_eq!(shop.window(&held).await, None);
        shop.renew(&held).await;
        assert_eq!(shop.state(&held).await, renewed, "{reset:?} {leftover:?}");
        shop.close().await;
    }
}

#[tokio::test]
async fn безлимит_не_становится_лимитом_а_обратно_докупленное_возвращается() {
    for (number, terms, after_window) in [(550, MONTHLY, 0), (551, CARRIED, 10)] {
        let unlimited = Terms {
            general: None,
            long: None,
            ..terms
        };
        let raised = Terms {
            general: Some(200),
            ..terms
        };
        let Some(mut shop) = Shop::open(terms).await else {
            return;
        };
        let held = shop.buy(number, shop.month()).await;
        shop.pack(&held).await;

        shop.edit(unlimited).await;
        assert_eq!(shop.state(&held).await, (0, 10));
        shop.edit(raised).await;
        assert_eq!(shop.state(&held).await, (210, 10));

        shop.edit(unlimited).await;
        shop.end_window(&held).await;
        assert_eq!(shop.state(&held).await, (0, after_window));
        shop.edit(raised).await;
        assert_eq!(
            shop.state(&held).await,
            (200 + after_window, after_window),
            "{:?}",
            terms.leftover
        );
        shop.close().await;
    }
}

#[tokio::test]
async fn отказ_remnawave_при_правке_не_сбивает_докупленное() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let refused = shop.buy(560, shop.month()).await;
    shop.pack(&refused).await;
    shop.kit
        .remna
        .fail_on("bulk_update_users", Fault::ServerError);
    assert_eq!(shop.edit(general(200)).await.failed, 1);
    assert_eq!(shop.state(&refused).await, (110, 10));
    assert_eq!(shop.edit(general(300)).await.failed, 0);
    assert_eq!(shop.state(&refused).await, (310, 10));

    shop.kit
        .remna
        .fail_on("bulk_update_users", Fault::TimeoutAfterApply);
    assert_eq!(shop.edit(general(200)).await.failed, 1);
    assert_eq!(shop.state(&refused).await, (210, 10));
    shop.end_window(&refused).await;
    assert_eq!(shop.state(&refused).await, (200, 0));
    shop.close().await;
}

#[tokio::test]
async fn недовыданная_докупка_после_правки_ложится_на_новый_объём() {
    let mut number = 570;
    for lost_answer in [false, true] {
        for gb in [200, 110, 50] {
            let Some(mut shop) = Shop::open(MONTHLY).await else {
                return;
            };
            number += 1;
            let held = shop.buy(number, shop.month()).await;
            let order = shop.pack_paid(&held).await;
            shop.undelivered(order, lost_answer).await;
            assert_eq!(
                shop.state(&held).await,
                (if lost_answer { 110 } else { 100 }, 0)
            );

            shop.edit(general(gb)).await;
            shop.deliver(order).await;

            assert_eq!(
                shop.state(&held).await,
                (gb + 10, 10),
                "тариф {gb}, ответ потерян: {lost_answer}"
            );
            shop.end_window(&held).await;
            assert_eq!(shop.state(&held).await, (gb, 0));
            shop.close().await;
        }
    }
}

#[tokio::test]
async fn две_недовыданные_докупки_прибавляются_обе() {
    let Some(shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let mut number = 800;
    for lost in [[false, false], [true, true], [false, true], [true, false]] {
        for order in [[0, 1], [1, 0]] {
            number += 1;
            let held = shop.buy(number, shop.month()).await;
            let packs = [shop.pack_paid(&held).await, shop.pack_paid(&held).await];
            for (pack, lost) in packs.into_iter().zip(lost) {
                shop.undelivered(pack, lost).await;
            }
            for at in order {
                shop.deliver(packs[at]).await;
            }
            assert_eq!(shop.state(&held).await, (120, 20), "{lost:?} {order:?}");
        }
    }
    shop.close().await;
}

#[tokio::test]
async fn недовыданная_докупка_не_теряется_при_новой_докупке_и_в_конце_окна() {
    let Some(shop) = Shop::open(MONTHLY).await else {
        return;
    };
    for (number, lost_answer) in [(820, false), (821, true)] {
        let held = shop.buy(number, shop.month()).await;
        let late = shop.pack_paid(&held).await;
        shop.undelivered(late, lost_answer).await;
        shop.pack(&held).await;
        shop.end_window(&held).await;
        assert_eq!(
            shop.state(&held).await,
            (if lost_answer { 110 } else { 100 }, 0)
        );
        shop.deliver(late).await;
        assert_eq!(shop.state(&held).await, (110, 10), "{lost_answer}");
        shop.end_window(&held).await;
        assert_eq!(shop.state(&held).await, (100, 0), "{lost_answer}");
    }
    shop.close().await;
}

#[tokio::test]
async fn докупка_и_правка_в_одно_время_дают_объём_тарифа_и_докупленное() {
    for (number, method) in [(590, "update_user"), (591, "bulk_update_users")] {
        let Some(mut shop) = Shop::open(MONTHLY).await else {
            return;
        };
        let held = shop.buy(number, shop.month()).await;
        let order = shop.pack_paid(&held).await;
        let before = shop.tariff.clone();
        shop.save(general(200)).await;
        let pause = shop.hold(method);
        let tariffs = shop.kit.services.tariffs();
        let edit = tariffs.apply_to_subscribers(&before, &shop.tariff);
        let pack = shop.deliver(order);
        if method == "update_user" {
            tokio::join!(pack, pause.meanwhile(async { edit.await.unwrap() }));
        } else {
            tokio::join!(async { edit.await.unwrap() }, pause.meanwhile(pack));
        }
        assert_eq!(shop.state(&held).await, (210, 10), "ждал {method}");
        shop.close().await;
    }
}

#[tokio::test]
async fn конец_окна_и_правка_в_одно_время_оставляют_объём_тарифа() {
    for (number, method) in [(595, "update_user"), (596, "bulk_update_users")] {
        let Some(mut shop) = Shop::open(MONTHLY).await else {
            return;
        };
        let held = shop.buy(number, shop.month()).await;
        shop.pack(&held).await;
        let ends = shop.window(&held).await.unwrap();
        shop.spend(&held, 1).await;
        shop.reset(&held).await;
        let before = shop.tariff.clone();
        shop.save(general(200)).await;
        let pause = shop.hold(method);
        let tariffs = shop.kit.services.tariffs();
        let edit = tariffs.apply_to_subscribers(&before, &shop.tariff);
        let settle = shop.settle(ends + Days::minutes(2));
        if method == "update_user" {
            tokio::join!(settle, pause.meanwhile(async { edit.await.unwrap() }));
        } else {
            tokio::join!(async { edit.await.unwrap() }, pause.meanwhile(settle));
        }
        assert_eq!(shop.state(&held).await, (200, 0), "ждал {method}");
        shop.close().await;
    }
}

#[tokio::test]
async fn повтор_сверки_не_вычитает_докупленное_второй_раз() {
    for (number, terms, kept) in [(600, MONTHLY, 0), (601, CARRIED, 7)] {
        let Some(shop) = Shop::open(terms).await else {
            return;
        };
        let held = shop.buy(number, shop.month()).await;
        shop.pack(&held).await;
        shop.spend(&held, 103).await;
        let ends = shop.window(&held).await.unwrap();
        shop.reset(&held).await;
        shop.kit
            .remna
            .fail_on("update_user", Fault::TimeoutAfterApply);
        shop.kit.remna.fail_after("get_user", 1, Fault::Unavailable);
        assert_eq!(shop.settle(ends + Days::minutes(2)).await, 0);
        assert_eq!(shop.limit(&held).await, 100 + kept);

        assert_eq!(shop.settle(ends + Days::minutes(3)).await, 1);
        assert_eq!(shop.state(&held).await, (100 + kept, kept));
        shop.close().await;
    }
}

#[tokio::test]
async fn лимит_меньше_докупленного_не_становится_безлимитом() {
    let Some(shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let held = shop.buy(610, shop.month()).await;
    shop.pack(&held).await;
    set_user(&shop.kit, &held, |user| {
        user.traffic_limit_bytes = (10 * GIB) as i64;
    })
    .await;
    shop.end_window(&held).await;
    assert_eq!(shop.state(&held).await, (10, 0));
    shop.close().await;
}

#[tokio::test]
async fn новый_сброс_тарифа_задаёт_докупке_новый_конец() {
    let weekly = Terms {
        general: Some(200),
        reset: TrafficReset::Week,
        ..MONTHLY
    };
    for (number, reset) in [
        (620, TrafficReset::OnPayment),
        (621, TrafficReset::NoReset),
        (622, TrafficReset::Month),
    ] {
        let Some(mut shop) = Shop::open(Terms { reset, ..MONTHLY }).await else {
            return;
        };
        let held = shop.buy(number, shop.month()).await;
        shop.pack(&held).await;
        shop.edit(weekly).await;
        assert_eq!(shop.state(&held).await, (210, 10));

        shop.settle(Utc::now()).await;
        assert_eq!(shop.state(&held).await, (210, 10), "{reset:?}");
        let ends = shop.window(&held).await.expect("у докупки нет конца");
        assert!(ends <= Utc::now() + Days::days(8), "{reset:?}: {ends}");
        assert_eq!(
            remna_user(&shop.kit, &held).await.traffic_limit_strategy,
            TrafficStrategy::Week
        );
        shop.end_window(&held).await;
        assert_eq!(shop.state(&held).await, (200, 0), "{reset:?}");
        shop.close().await;
    }
}
