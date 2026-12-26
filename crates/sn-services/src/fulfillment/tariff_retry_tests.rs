use super::extra_traffic_tests::{ADMIN, MONTHLY, Shop, Terms};
use super::shared_tests::{external, share};
use super::*;
use crate::checkout::testkit::*;
use crate::services::{EnvFallbacks, ServiceDeps};
use crate::subscriptions::LimitsChange;
use crate::tariffs::{ApplyReport, TariffInput};
use chrono::{Duration as Days, Utc};
use sn_domain::ids::AdminId;
use sn_domain::tariff::Tariff;
use sn_domain::traffic::{GIB, TrafficReset, TrafficStrategy};
use sn_modules::ModuleRegistry;
use sn_payments::ProviderRegistry;
use sn_remnawave::fake::{FakeCall, Fault};
use std::collections::BTreeSet;
use std::sync::Arc;

const USERS: &str = "bulk_update_users";
const SQUADS: &str = "bulk_update_squads";

fn form(tariff: &Tariff, change: impl FnOnce(&mut TariffInput)) -> TariffInput {
    let mut input = serde_json::from_value(serde_json::to_value(tariff).unwrap()).unwrap();
    change(&mut input);
    input
}

fn volume(gb: u64) -> impl FnOnce(&mut TariffInput) {
    move |input| input.traffic.limit_bytes = Some(gb * GIB)
}

fn everything(input: &mut TariffInput) {
    input.traffic.limit_bytes = Some(200 * GIB);
    input.traffic.reset = TrafficReset::Week;
    input.devices.included = 5;
    input.squads = vec![squad(1), squad(2)];
}

fn asked(calls: &[FakeCall]) -> BTreeSet<i64> {
    calls
        .iter()
        .flat_map(|call| call.args["userIds"].as_array().unwrap().clone())
        .map(|id| id.as_i64().unwrap())
        .collect()
}

fn who(held: &[&Subscription]) -> BTreeSet<i64> {
    held.iter()
        .map(|held| held.remna.as_ref().unwrap().user_id.0)
        .collect()
}

impl Shop {
    async fn try_press(
        &mut self,
        change: impl FnOnce(&mut TariffInput),
        apply: bool,
    ) -> ServiceResult<Option<ApplyReport>> {
        let input = form(&self.tariff, change);
        let (tariff, report) = self
            .kit
            .services
            .tariffs()
            .update_and_apply(self.tariff.id, &input, AdminId(1), apply)
            .await?;
        self.tariff = tariff;
        Ok(report)
    }

    async fn press(&mut self, change: impl FnOnce(&mut TariffInput)) -> ApplyReport {
        self.try_press(change, true).await.unwrap().unwrap()
    }

    async fn again(&mut self) -> ApplyReport {
        self.press(|_| {}).await
    }

    async fn reopen(&mut self) {
        self.tariff = self
            .kit
            .services
            .tariffs()
            .get(self.tariff.id)
            .await
            .unwrap();
    }

    fn bulk(&self) -> Vec<FakeCall> {
        self.kit
            .remna
            .call_log()
            .into_iter()
            .filter(|call| [USERS, SQUADS].contains(&call.method.as_str()))
            .collect()
    }

    async fn again_sends(&mut self) -> (ApplyReport, Vec<FakeCall>) {
        let before = self.bulk().len();
        let report = self.again().await;
        (report, self.bulk().split_off(before))
    }

    async fn quiet(&mut self) {
        let (report, calls) = self.again_sends().await;
        assert!(calls.is_empty(), "{calls:?}");
        assert_eq!(
            report,
            ApplyReport {
                users: 0,
                failed: 0,
                squads: false,
                traffic: false,
                devices: false,
                external: false,
                own_traffic: 0,
                resent: 0,
            }
        );
    }

    async fn limits(&self, held: &Subscription, change: LimitsChange) {
        self.kit
            .services
            .subscriptions()
            .change_limits(held.id, &change, ADMIN)
            .await
            .unwrap();
    }

    async fn squads(&self, held: &Subscription) -> Vec<u128> {
        let user = remna_user(&self.kit, held).await;
        user.squad_ids().iter().map(|s| s.0.as_u128()).collect()
    }

    async fn devices(&self, held: &Subscription) -> Option<i64> {
        remna_user(&self.kit, held).await.hwid_device_limit
    }

    async fn strategy(&self, held: &Subscription) -> TrafficStrategy {
        remna_user(&self.kit, held).await.traffic_limit_strategy
    }
}

#[tokio::test]
async fn повтор_досылает_лимит_только_отставшим() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let served = shop.buy(900, shop.month()).await;
    let refused = shop.buy(901, shop.month()).await;
    let long = shop.buy(902, shop.long()).await;
    shop.pack(&refused).await;
    shop.kit.remna.fail_after(USERS, 1, Fault::ServerError);
    assert_eq!(shop.press(volume(200)).await.failed, 1);
    assert_eq!(shop.state(&served).await, (200, 0));
    assert_eq!(shop.state(&refused).await, (110, 10));

    let (report, calls) = shop.again_sends().await;

    assert_eq!((report.users, report.failed, report.resent), (1, 0, 1));
    assert_eq!(asked(&calls), who(&[&refused]));
    assert_eq!(shop.state(&refused).await, (210, 10));
    assert_eq!(shop.state(&served).await, (200, 0));
    assert_eq!(shop.state(&long).await, (300, 0));
    shop.quiet().await;
    shop.close().await;
}

#[tokio::test]
async fn повтор_досылает_ровно_то_что_не_дошло() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let (panel, own) = (external(1, "Панель А"), external(2, "Премиум А"));
    shop.kit
        .remna
        .set_external_squads(vec![panel.clone(), own.clone()]);
    share(&shop.kit, Some(&panel)).await;
    let served = shop.buy(905, shop.month()).await;
    let refused = shop.buy(906, shop.month()).await;
    shop.pack(&refused).await;
    shop.kit.remna.fail_on(SQUADS, Fault::Unavailable);
    shop.kit.remna.fail_after(USERS, 1, Fault::RateLimited);
    let pinned = SquadId(own.uuid);
    let report = shop
        .press(|input| {
            everything(input);
            input.external_squad = Some(pinned);
        })
        .await;
    assert_eq!((report.users, report.failed), (2, 2));
    assert_eq!(shop.squads(&served).await, [1]);
    assert_eq!(shop.devices(&served).await, Some(5));
    assert_eq!(shop.devices(&refused).await, Some(3));

    let (report, calls) = shop.again_sends().await;

    assert_eq!((report.users, report.failed, report.resent), (2, 0, 2));
    assert!(!(report.squads || report.traffic || report.devices || report.external));
    let (squads, limits): (Vec<FakeCall>, Vec<FakeCall>) =
        calls.into_iter().partition(|call| call.method == SQUADS);
    assert_eq!(squads.len(), 1);
    assert_eq!(asked(&squads), who(&[&served, &refused]));
    assert_eq!(limits.len(), 1);
    assert_eq!(asked(&limits), who(&[&refused]));
    for (held, limit) in [(&served, (200, 0)), (&refused, (210, 10))] {
        assert_eq!(shop.state(held).await, limit);
        assert_eq!(shop.strategy(held).await, TrafficStrategy::Week);
        assert_eq!(shop.devices(held).await, Some(5));
        assert_eq!(shop.squads(held).await, [1, 2]);
        assert_eq!(
            remna_user(&shop.kit, held).await.external_squad_uuid,
            Some(own.uuid)
        );
    }
    shop.quiet().await;
    shop.close().await;
}

#[tokio::test]
async fn полный_отказ_тоже_досылается() {
    for (number, fault) in [(910, Fault::Unavailable), (912, Fault::Timeout)] {
        let Some(mut shop) = Shop::open(MONTHLY).await else {
            return;
        };
        let plain = shop.buy(number, shop.month()).await;
        let packed = shop.buy(number + 1, shop.month()).await;
        shop.pack(&packed).await;
        for method in [SQUADS, USERS, USERS] {
            shop.kit.remna.fail_on(method, fault);
        }
        let report = shop.press(everything).await;
        assert_eq!((report.users, report.failed), (2, 2));

        shop.kit.remna.fail_after(SQUADS, 1, fault);
        shop.kit.remna.fail_after(USERS, 1, fault);
        let report = shop.again().await;
        assert_eq!((report.users, report.failed, report.resent), (2, 1, 1));
        assert_eq!(shop.state(&plain).await, (200, 0));

        let report = shop.again().await;
        assert_eq!((report.users, report.failed, report.resent), (1, 0, 1));
        for (held, limit) in [(&plain, (200, 0)), (&packed, (210, 10))] {
            assert_eq!(shop.state(held).await, limit);
            assert_eq!(shop.devices(held).await, Some(5));
            assert_eq!(shop.squads(held).await, [1, 2]);
        }
        shop.quiet().await;
        shop.close().await;
    }
}

#[tokio::test]
async fn без_связи_с_remnawave_тариф_сохраняется_а_подписки_ждут_повтора() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let held = shop.buy(915, shop.month()).await;
    shop.kit.services.set_remna(None);

    let report = shop.press(everything).await;

    assert_eq!((report.users, report.failed), (1, 1));
    assert_eq!(shop.state(&held).await, (100, 0));
    assert_eq!(shop.again().await.failed, 1);
    shop.kit.services.set_remna(Some(shop.kit.remna.clone()));
    assert_eq!(shop.again().await.failed, 0);
    assert_eq!(shop.state(&held).await, (200, 0));
    assert_eq!(shop.devices(&held).await, Some(5));
    assert_eq!(shop.squads(&held).await, [1, 2]);
    shop.quiet().await;
    shop.close().await;
}

#[tokio::test]
async fn обрыв_посередине_и_перезапуск_панели_не_теряют_отставших() {
    for (number, method) in [(920, SQUADS), (922, USERS)] {
        let Some(mut shop) = Shop::open(MONTHLY).await else {
            return;
        };
        let plain = shop.buy(number, shop.month()).await;
        let packed = shop.buy(number + 1, shop.month()).await;
        shop.pack(&packed).await;
        let pause = shop.hold(method);
        tokio::select! {
            report = shop.press(everything) => panic!("{report:?}"),
            () = pause.reached.notified() => {}
        }

        let restarted = Services::new(ServiceDeps {
            store: shop.kit.services.store().clone(),
            payments: Arc::new(ProviderRegistry::new(Vec::new())),
            modules: Arc::new(ModuleRegistry::new(Vec::new()).unwrap()),
            secrets: None,
            clock: Arc::new(crate::SystemClock),
            env: EnvFallbacks::default(),
        });
        restarted.reload().await.unwrap();
        restarted.set_remna(Some(shop.kit.remna.clone()));
        shop.kit.services = restarted;
        shop.reopen().await;
        let report = shop.again().await;

        assert_eq!((report.users, report.failed), (2, 0), "{method}");
        for (held, limit) in [(&plain, (200, 0)), (&packed, (210, 10))] {
            assert_eq!(shop.state(held).await, limit, "{method}");
            assert_eq!(shop.devices(held).await, Some(5), "{method}");
            assert_eq!(shop.squads(held).await, [1, 2], "{method}");
        }
        shop.quiet().await;
        shop.close().await;
    }
}

#[tokio::test]
async fn сохранение_без_галочки_ничего_не_досылает_и_не_забывает_отставших() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let served = shop.buy(925, shop.month()).await;
    let refused = shop.buy(926, shop.month()).await;
    shop.pack(&refused).await;
    shop.kit.remna.fail_after(USERS, 1, Fault::ServerError);
    assert_eq!(shop.press(volume(200)).await.failed, 1);

    let before = shop.bulk().len();
    assert!(shop.try_press(|_| {}, false).await.unwrap().is_none());
    assert!(shop.try_press(volume(300), false).await.unwrap().is_none());
    assert_eq!(shop.bulk().len(), before);

    let (report, calls) = shop.again_sends().await;

    assert_eq!((report.users, report.failed), (1, 0));
    assert_eq!(asked(&calls), who(&[&refused]));
    assert_eq!(shop.state(&refused).await, (310, 10));
    assert_eq!(shop.state(&served).await, (200, 0));
    shop.close().await;
}

#[tokio::test]
async fn правка_другого_поля_заодно_досылает_отставшим() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let served = shop.buy(930, shop.month()).await;
    let refused = shop.buy(931, shop.month()).await;
    shop.pack(&refused).await;
    shop.kit.remna.fail_after(USERS, 1, Fault::ServerError);
    assert_eq!(shop.press(volume(200)).await.failed, 1);

    let before = shop.bulk().len();
    let report = shop
        .press(|input| input.squads = vec![squad(1), squad(3)])
        .await;
    let calls = shop.bulk().split_off(before);

    assert_eq!((report.users, report.failed, report.resent), (2, 0, 1));
    assert!(report.squads && !report.traffic);
    let (squads, limits): (Vec<FakeCall>, Vec<FakeCall>) =
        calls.into_iter().partition(|call| call.method == SQUADS);
    assert_eq!(asked(&squads), who(&[&served, &refused]));
    assert_eq!(asked(&limits), who(&[&refused]));
    assert_eq!(shop.state(&refused).await, (210, 10));
    assert_eq!(shop.squads(&served).await, [1, 3]);
    assert_eq!(shop.squads(&refused).await, [1, 3]);
    shop.quiet().await;
    shop.close().await;
}

#[tokio::test]
async fn потерянный_ответ_и_докупка_до_повтора_не_прибавляются_дважды() {
    for (number, fault) in [(935, Fault::TimeoutAfterApply), (936, Fault::Timeout)] {
        let Some(mut shop) = Shop::open(MONTHLY).await else {
            return;
        };
        let held = shop.buy(number, shop.month()).await;
        shop.pack(&held).await;
        for method in [SQUADS, USERS] {
            shop.kit.remna.fail_on(method, fault);
        }
        assert_eq!(shop.press(everything).await.failed, 1);
        let live = if fault.applies() { 210 } else { 110 };
        assert_eq!(shop.state(&held).await, (live, 10));

        shop.pack(&held).await;
        assert_eq!(shop.state(&held).await, (live + 10, 20));
        assert_eq!(shop.again().await.failed, 0);
        assert_eq!(shop.state(&held).await, (220, 20), "{fault:?}");
        assert_eq!(shop.devices(&held).await, Some(5));

        shop.settle(Utc::now()).await;
        shop.end_window(&held).await;
        assert_eq!(shop.state(&held).await, (200, 0), "{fault:?}");
        shop.quiet().await;
        shop.close().await;
    }
}

#[tokio::test]
async fn сгоревшая_до_повтора_докупка_не_возвращается() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let held = shop.buy(940, shop.month()).await;
    shop.pack(&held).await;
    shop.kit.remna.fail_on(USERS, Fault::ServerError);
    assert_eq!(shop.press(volume(200)).await.failed, 1);
    shop.end_window(&held).await;
    assert_eq!(shop.state(&held).await, (100, 0));

    assert_eq!(shop.again().await.failed, 0);

    assert_eq!(shop.state(&held).await, (200, 0));
    shop.close().await;
}

#[tokio::test]
async fn повтор_берёт_лимит_нынешнего_срока() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let held = shop.buy(941, shop.month()).await;
    shop.kit.remna.fail_on(USERS, Fault::ServerError);
    assert_eq!(shop.press(volume(200)).await.failed, 1);
    {
        let mut conn = shop.kit.services.store().conn().await.unwrap();
        conn.subscriptions()
            .set_autorenew(
                held.id,
                AutoRenewState {
                    period_id: Some(shop.long()),
                    ..AutoRenewState::default()
                },
            )
            .await
            .unwrap();
    }
    assert_eq!(shop.again().await.failed, 0);
    assert_eq!(shop.state(&held).await, (300, 0));
    shop.close().await;
}

#[tokio::test]
async fn свой_объём_и_ручной_лимит_заданные_после_отказа_остаются() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let own = shop.buy(945, shop.month()).await;
    let usual = shop.buy(946, shop.month()).await;
    let manual = shop.buy(947, shop.month()).await;
    for method in [SQUADS, USERS] {
        shop.kit.remna.fail_on(method, Fault::Unavailable);
    }
    assert_eq!(shop.press(everything).await.failed, 3);
    for (held, gb) in [(&own, 150), (&usual, 200)] {
        shop.limits(
            held,
            LimitsChange {
                traffic_limit_bytes: Some(Some(gb * GIB)),
                ..LimitsChange::default()
            },
        )
        .await;
    }
    shop.limits(
        &manual,
        LimitsChange {
            devices: Some(7),
            ..LimitsChange::default()
        },
    )
    .await;
    assert!(shop.try_press(volume(400), false).await.unwrap().is_none());

    let (report, calls) = shop.again_sends().await;

    assert_eq!((report.users, report.failed), (3, 0));
    assert_eq!(shop.state(&own).await, (150, 0));
    assert_eq!(shop.strategy(&own).await, TrafficStrategy::Month);
    assert_eq!(shop.devices(&own).await, Some(5));
    assert_eq!(shop.state(&usual).await, (200, 0));
    assert_eq!(shop.strategy(&usual).await, TrafficStrategy::Week);
    assert_eq!(shop.devices(&usual).await, Some(5));
    assert_eq!(shop.state(&manual).await, (400, 0));
    assert_eq!(shop.strategy(&manual).await, TrafficStrategy::Week);
    assert_eq!(shop.devices(&manual).await, Some(7));
    for call in calls.iter().filter(|call| call.method == USERS) {
        let ids = asked(std::slice::from_ref(call));
        let fields = &call.args["fields"];
        if ids.contains(&who(&[&manual]).pop_first().unwrap()) {
            assert!(fields["hwidDeviceLimit"].is_null(), "{call:?}");
        } else {
            assert!(fields["trafficLimitBytes"].is_null(), "{call:?}");
        }
    }
    for held in [&own, &usual, &manual] {
        assert_eq!(shop.squads(held).await, [1, 2]);
    }
    shop.quiet().await;
    shop.close().await;
}

#[tokio::test]
async fn выдача_после_отказа_не_затирается_повтором() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let held = shop.buy(950, shop.month()).await;
    let order = shop.paid(held.client_id, shop.month(), Some(&held)).await;
    for method in [SQUADS, USERS] {
        shop.kit.remna.fail_on(method, Fault::Unavailable);
    }
    assert_eq!(shop.press(everything).await.failed, 1);
    shop.deliver(order).await;
    assert_eq!(shop.state(&held).await, (100, 0));

    shop.quiet().await;

    assert_eq!(shop.state(&held).await, (100, 0));
    assert_eq!(shop.devices(&held).await, Some(3));
    shop.close().await;
}

#[tokio::test]
async fn выдача_применённая_до_отказа_не_отменяет_повтор() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let held = shop.buy(951, shop.month()).await;
    let order = shop.paid(held.client_id, shop.month(), Some(&held)).await;
    shop.kit.remna.fail_after("get_user", 1, Fault::Unavailable);
    shop.stuck(order).await;
    for method in [SQUADS, USERS] {
        shop.kit.remna.fail_on(method, Fault::Unavailable);
    }
    assert_eq!(shop.press(everything).await.failed, 1);
    shop.deliver(order).await;
    assert_eq!(shop.state(&held).await, (100, 0));

    assert_eq!(shop.again().await.failed, 0);

    assert_eq!(shop.state(&held).await, (200, 0));
    assert_eq!(shop.devices(&held).await, Some(5));
    shop.close().await;
}

#[tokio::test]
async fn отмеченная_вручную_выдача_не_затирается_повтором() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let by_hand = shop.buy(952, shop.month()).await;
    let applied = shop.buy(953, shop.month()).await;
    let mut orders = Vec::new();
    for held in [&by_hand, &applied] {
        orders.push(shop.paid(held.client_id, shop.month(), Some(held)).await);
    }
    shop.undelivered(orders[0], false).await;
    shop.kit.remna.fail_after("get_user", 1, Fault::Unavailable);
    shop.stuck(orders[1]).await;
    for method in [SQUADS, USERS] {
        shop.kit.remna.fail_on(method, Fault::Unavailable);
    }
    assert_eq!(shop.press(everything).await.failed, 2);
    set_user(&shop.kit, &by_hand, |user| {
        user.traffic_limit_bytes = (150 * GIB) as i64;
    })
    .await;
    for order in orders {
        let mut conn = shop.kit.services.store().conn().await.unwrap();
        conn.orders()
            .mark_review(order, "выдача не завершилась")
            .await
            .unwrap();
        drop(conn);
        shop.kit
            .services
            .fulfillment()
            .mark_fulfilled(order, "Выдано вручную", ADMIN)
            .await
            .unwrap();
    }

    let (report, calls) = shop.again_sends().await;

    assert_eq!((report.users, report.failed), (1, 0));
    assert_eq!(asked(&calls), who(&[&applied]));
    assert_eq!(shop.state(&by_hand).await, (150, 0));
    assert_eq!(shop.devices(&by_hand).await, Some(3));
    assert_eq!(shop.state(&applied).await, (200, 0));
    assert_eq!(shop.devices(&applied).await, Some(5));
    shop.quiet().await;
    shop.close().await;
}

#[tokio::test]
async fn период_сброса_сменённый_без_галочки_повтор_учитывает_в_докупке() {
    let terms = Terms {
        reset: TrafficReset::OnPayment,
        ..MONTHLY
    };
    let Some(mut shop) = Shop::open(terms).await else {
        return;
    };
    let held = shop.buy(954, shop.month()).await;
    shop.pack(&held).await;
    shop.kit.remna.fail_on(USERS, Fault::ServerError);
    assert_eq!(shop.press(volume(200)).await.failed, 1);
    let weekly = |input: &mut TariffInput| input.traffic.reset = TrafficReset::Week;
    assert!(shop.try_press(weekly, false).await.unwrap().is_none());
    assert_eq!(shop.strategy(&held).await, TrafficStrategy::NoReset);
    assert!(shop.window(&held).await.is_none());

    assert_eq!(shop.again().await.failed, 0);

    assert_eq!(shop.state(&held).await, (210, 10));
    assert_eq!(shop.strategy(&held).await, TrafficStrategy::Week);
    shop.settle(Utc::now()).await;
    let ends = shop.window(&held).await.expect("у докупки нет конца");
    assert!(ends <= Utc::now() + Days::days(8), "{ends}");
    shop.end_window(&held).await;
    assert_eq!(shop.state(&held).await, (200, 0));
    shop.quiet().await;
    shop.close().await;
}

#[tokio::test]
async fn закончившиеся_и_сменившие_тариф_подписки_не_досылаются() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let other = standard(&shop.kit.services).await;
    let mut held = Vec::new();
    for number in 955..959 {
        held.push(shop.buy(number, shop.month()).await);
    }
    for method in [SQUADS, USERS] {
        shop.kit.remna.fail_on(method, Fault::Unavailable);
    }
    assert_eq!(shop.press(everything).await.failed, 4);
    {
        let mut conn = shop.kit.services.store().conn().await.unwrap();
        conn.subscriptions()
            .end(held[0].id, Utc::now())
            .await
            .unwrap();
        sqlx::query("UPDATE subscriptions SET tariff_id = $2 WHERE id = $1")
            .bind(held[1].id.0)
            .bind(other.id.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    credit(&shop.kit.services, held[2].client_id, 10_000).await;
    let order = buy_with_balance(
        &shop.kit.services,
        held[2].client_id,
        cart(&other, 30, Some(&held[2])),
    )
    .await;
    shop.deliver(order.id).await;
    let mut before = Vec::new();
    for held in &held {
        before.push(remna_user(&shop.kit, held).await);
    }

    let (report, calls) = shop.again_sends().await;

    assert_eq!((report.users, report.failed), (1, 0));
    assert_eq!(asked(&calls), who(&[&held[3]]));
    for (held, before) in held.iter().zip(before).take(3) {
        assert_eq!(remna_user(&shop.kit, held).await, before);
    }
    assert_eq!(shop.state(&held[3]).await, (200, 0));
    shop.quiet().await;
    shop.close().await;
}

#[tokio::test]
async fn запоздавшая_отправка_не_возвращает_прежний_тариф() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let month = shop.buy(960, shop.month()).await;
    let long = shop.buy(962, shop.long()).await;
    let before = shop.tariff.clone();
    let volumes = |general: u64, own: u64| {
        form(&before, |input| {
            everything(input);
            input.traffic.limit_bytes = Some(general * GIB);
            input.periods[1].traffic_limit_bytes = Some(own * GIB);
        })
    };
    let (first, second) = (volumes(200, 400), volumes(300, 150));
    let pause = shop.hold(USERS);
    let tariffs = shop.kit.services.tariffs();
    let (first, second) = tokio::join!(
        tariffs.update_and_apply(before.id, &first, AdminId(1), true),
        pause.meanwhile(tariffs.update_and_apply(before.id, &second, AdminId(1), true)),
    );
    let (stale, _) = first.unwrap();
    second.unwrap();
    assert_eq!(shop.state(&month).await, (300, 0));
    assert_eq!(shop.state(&long).await, (150, 0));
    shop.reopen().await;
    shop.quiet().await;

    shop.press(|input| {
        input.devices.included = 6;
        input.squads = vec![squad(1), squad(3)];
    })
    .await;
    let report = shop
        .kit
        .services
        .tariffs()
        .apply_to_subscribers(&before, &stale)
        .await
        .unwrap();
    assert_eq!((report.users, report.failed), (2, 0));
    for (held, gb) in [(&month, 300), (&long, 150)] {
        assert_eq!(shop.state(held).await, (gb, 0));
        assert_eq!(shop.devices(held).await, Some(6));
        assert_eq!(shop.squads(held).await, [1, 3]);
    }
    shop.quiet().await;
    shop.close().await;
}

#[tokio::test]
async fn смена_тарифа_клиентом_не_перебивается_сквадами_прежнего() {
    let Some(shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let other = standard(&shop.kit.services).await;
    let held = shop.buy(961, shop.month()).await;
    credit(&shop.kit.services, held.client_id, 10_000).await;
    let order = buy_with_balance(
        &shop.kit.services,
        held.client_id,
        cart(&other, 30, Some(&held)),
    )
    .await;
    let pause = shop.hold(SQUADS);
    let input = form(&shop.tariff, |input| input.squads = vec![squad(3)]);
    let tariffs = shop.kit.services.tariffs();
    let (edit, _) = tokio::join!(
        tariffs.update_and_apply(shop.tariff.id, &input, AdminId(1), true),
        pause.meanwhile(shop.deliver(order.id)),
    );
    edit.unwrap();
    let expected: Vec<u128> = other.squads.iter().map(|s| s.0.as_u128()).collect();
    assert_eq!(shop.squads(&held).await, expected);
    shop.close().await;
}
