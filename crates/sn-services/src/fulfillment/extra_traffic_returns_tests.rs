use super::addon_tests::bought;
use super::extra_traffic_tests::{ADMIN, CARRIED, MONTHLY, Shop, Terms, general};
use super::*;
use crate::checkout::testkit::*;
use crate::subscriptions::{LimitsChange, actions};
use chrono::{Duration as Days, Utc};
use serde_json::json;
use sn_domain::traffic::{GIB, TrafficReset};
use sn_remnawave::UserStatus;
use sn_remnawave::fake::Fault;

const MIGRATION: &str = include_str!("../../../sn-store/migrations/1774_extra_traffic_returns.sql");

type Moved = Option<(u64, u64)>;

impl Shop {
    async fn upgrade(&self) {
        let mut conn = self.kit.services.store().conn().await.unwrap();
        for script in [
            "DELETE FROM extra_traffic_returns",
            "UPDATE subscription_extra_traffic SET known_base = NULL",
            &MIGRATION[MIGRATION.find("WITH edits").unwrap()..],
        ] {
            sqlx::raw_sql(script).execute(conn.conn()).await.unwrap();
        }
    }

    async fn journal(&self, action: &str, held: Option<&Subscription>, details: serde_json::Value) {
        let mut conn = self.kit.services.store().conn().await.unwrap();
        let (kind, id) = match held {
            Some(held) => ("subscription", held.id.0),
            None => ("tariff", self.tariff.id.0),
        };
        sqlx::query(
            "INSERT INTO audit_log (actor_kind, action, entity_kind, entity_id, details) \
             VALUES ('system', $1, $2, $3, $4)",
        )
        .bind(action)
        .bind(kind)
        .bind(id)
        .bind(details)
        .execute(conn.conn())
        .await
        .unwrap();
    }

    async fn forget_journal(&self) {
        let mut conn = self.kit.services.store().conn().await.unwrap();
        sqlx::query("DELETE FROM audit_log WHERE action <> 'subscription.change_limits'")
            .execute(conn.conn())
            .await
            .unwrap();
    }

    async fn in_panel(&self, held: &Subscription, gb: u64) {
        set_user(&self.kit, held, |user| {
            user.traffic_limit_bytes = (gb * GIB) as i64;
        })
        .await;
    }

    async fn saved_before(&mut self, terms: Terms) {
        self.save(terms).await;
        self.journal("tariff.update", None, json!({"name": self.tariff.name}))
            .await;
    }

    async fn edited_before(&mut self, terms: Terms, subscriptions: &[&Subscription]) {
        self.saved_before(terms).await;
        self.journal(
            "tariff.apply",
            None,
            json!({"report": {"users": subscriptions.len(), "failed": 0, "traffic": true}}),
        )
        .await;
        for held in subscriptions {
            let usual = self.tariff.traffic_for(held.autorenew.period_id);
            self.in_panel(held, usual.remna_limit_bytes() / GIB).await;
        }
    }

    async fn refunded(&self, held: &Subscription) {
        let mut conn = self.kit.services.store().conn().await.unwrap();
        sqlx::query(
            "UPDATE orders SET status = 'refunded' WHERE id IN \
             (SELECT order_id FROM extra_traffic_orders WHERE subscription_id = $1)",
        )
        .bind(held.id.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }

    async fn closed_by_hand(&self, held: &Subscription, gb: u64) {
        let order = self.paid(held.client_id, self.month(), Some(held)).await;
        self.kit.remna.fail_on("update_user", Fault::Timeout);
        self.stuck(order).await;
        {
            let mut conn = self.kit.services.store().conn().await.unwrap();
            conn.orders()
                .mark_review(order, "выдача не завершилась")
                .await
                .unwrap();
        }
        self.in_panel(held, gb).await;
        self.kit
            .services
            .fulfillment()
            .mark_fulfilled(order, "Выдано вручную", ADMIN)
            .await
            .unwrap();
    }

    async fn settled_before(&self, held: &Subscription, kept: u64) {
        let state = bought(&self.kit, held).await.unwrap();
        let limit = self.limit(held).await;
        let target = limit - state.bytes / GIB + kept;
        self.in_panel(held, target).await;
        let mut conn = self.kit.services.store().conn().await.unwrap();
        conn.subscriptions()
            .set_extra_traffic(&ExtraTraffic {
                bytes: kept * GIB,
                ..state
            })
            .await
            .unwrap();
        drop(conn);
        self.journal(
            actions::EXTRA_TRAFFIC_SETTLED,
            Some(held),
            json!({"traffic_limit_before": limit * GIB, "traffic_limit": target * GIB}),
        )
        .await;
    }

    async fn verdict(&self, held: &Subscription) -> (Moved, Option<u64>) {
        let mut conn = self.kit.services.store().conn().await.unwrap();
        let moved = conn.subscriptions().traffic_return(held.id).await.unwrap();
        let state = conn.subscriptions().extra_traffic(held.id).await.unwrap();
        (
            moved.map(|m| (m.limit_from / GIB, m.limit_to / GIB)),
            state.and_then(|s| s.known_base).map(|base| base / GIB),
        )
    }

    async fn give_back(&self) -> usize {
        self.kit
            .services
            .subscriptions()
            .return_lost_traffic()
            .await
            .unwrap()
    }

    async fn lost(terms: Terms, number: i64) -> Option<(Shop, Subscription)> {
        let mut shop = Shop::open(terms).await?;
        let held = shop.buy(number, shop.month()).await;
        shop.pack(&held).await;
        let raised = Terms {
            general: Some(200),
            ..terms
        };
        shop.edited_before(raised, &[&held]).await;
        assert_eq!(shop.state(&held).await, (200, 10));
        shop.upgrade().await;
        assert_eq!(shop.verdict(&held).await, (Some((200, 210)), None));
        Some((shop, held))
    }
}

#[tokio::test]
async fn обновление_находит_подписки_без_докупленного() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let mut number = 700;
    let mut subs = Vec::new();
    for term in [
        shop.month(),
        shop.long(),
        shop.month(),
        shop.month(),
        shop.month(),
        shop.month(),
        shop.month(),
        shop.month(),
        shop.month(),
        shop.month(),
    ] {
        number += 1;
        subs.push(shop.buy(number, term).await);
    }
    let [
        once,
        long,
        again,
        twice,
        after,
        ended,
        renewed,
        devices,
        own,
        plain,
    ] = &subs[..]
    else {
        panic!("подписок {}", subs.len());
    };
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
    for held in [
        once, long, again, twice, twice, ended, renewed, devices, own,
    ] {
        shop.pack(held).await;
    }
    shop.edited_before(
        Terms {
            general: Some(200),
            long: Some(400),
            ..MONTHLY
        },
        &[
            once, long, again, twice, after, ended, renewed, devices, plain,
        ],
    )
    .await;
    shop.pack(again).await;
    shop.pack(after).await;
    shop.settled_before(ended, 0).await;
    shop.renew(renewed).await;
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

    for journal in [true, false] {
        if !journal {
            shop.forget_journal().await;
        }
        shop.upgrade().await;
        for (case, held, state, moved) in [
            ("докупка", once, (200, 10), Some((200, 210))),
            ("свой объём срока", long, (400, 10), Some((400, 410))),
            ("ещё одна после правки", again, (210, 20), Some((210, 220))),
            ("две до правки", twice, (200, 20), Some((200, 220))),
            ("первая после правки", after, (210, 10), None),
            (
                "окно закончилось",
                ended,
                (190, 0),
                journal.then_some((190, 200)),
            ),
            ("продлили после правки", renewed, (210, 10), None),
            ("меняли устройства", devices, (200, 10), Some((200, 210))),
            ("свой объём", own, (260, 10), None),
            ("без докупки", plain, (200, 0), None),
        ] {
            assert_eq!(shop.state(held).await, state, "{case}");
            assert_eq!(
                shop.verdict(held).await,
                (moved, None),
                "{case}, журнал: {journal}"
            );
        }
    }

    shop.upgrade().await;
    assert_eq!(shop.give_back().await, 5);
    for (case, held, state) in [
        ("докупка", once, (210, 10)),
        ("свой объём срока", long, (410, 10)),
        ("ещё одна после правки", again, (220, 20)),
        ("две до правки", twice, (220, 20)),
        ("первая после правки", after, (210, 10)),
        ("продлили после правки", renewed, (210, 10)),
        ("меняли устройства", devices, (210, 10)),
        ("свой объём", own, (260, 10)),
        ("без докупки", plain, (200, 0)),
    ] {
        assert_eq!(shop.state(held).await, state, "{case}");
        assert_eq!(shop.verdict(held).await, (None, None), "{case}");
    }
    let calls = shop.kit.remna.calls().len();
    assert_eq!(shop.give_back().await, 0);
    assert_eq!(shop.kit.remna.calls().len(), calls);

    let ends = shop.window(once).await.unwrap();
    for held in [once, long, again, twice, after, renewed, devices, own] {
        shop.spend(held, 1).await;
        shop.reset(held).await;
    }
    assert_eq!(shop.settle(ends + Days::minutes(2)).await, 8);
    for held in [once, again, twice, after, renewed, devices] {
        assert_eq!(shop.state(held).await, (200, 0));
    }
    assert_eq!(shop.state(long).await, (400, 0));
    assert_eq!(shop.state(own).await, (250, 0));
    shop.close().await;
}

#[tokio::test]
async fn обновление_не_гадает_и_не_вычитает_второй_раз() {
    for (case, journal, moved, base) in [
        ("тариф подняли ровно на пакет", true, Some((110, 120)), None),
        ("тариф подняли ровно на пакет", false, None, Some(110)),
        ("потом правили без галочки", true, Some((200, 210)), None),
        ("потом правили без галочки", false, None, Some(200)),
        ("лимит в Remnawave выше тарифа", false, None, Some(500)),
        (
            "лимит меняли в Remnawave после правки",
            true,
            None,
            Some(150),
        ),
        (
            "лимит меняли в Remnawave после правки",
            false,
            None,
            Some(150),
        ),
        ("продление закрыли вручную", false, None, Some(100)),
        (
            "правка перед самым обновлением",
            true,
            Some((200, 210)),
            None,
        ),
        ("деньги за докупку вернули", true, None, Some(100)),
        ("записи журнала испорчены", true, None, Some(200)),
        ("тариф не правили", true, None, None),
    ] {
        let Some(mut shop) = Shop::open(MONTHLY).await else {
            return;
        };
        let held = shop.buy(720, shop.month()).await;
        shop.pack(&held).await;
        match case {
            "тариф подняли ровно на пакет" => {
                shop.edited_before(general(110), &[&held]).await;
            }
            "потом правили без галочки" => {
                shop.edited_before(general(200), &[&held]).await;
                shop.saved_before(general(300)).await;
            }
            "лимит в Remnawave выше тарифа" => {
                shop.in_panel(&held, 500).await;
            }
            "лимит меняли в Remnawave после правки" => {
                shop.edited_before(general(200), &[&held]).await;
                shop.in_panel(&held, 150).await;
            }
            "продление закрыли вручную" => {
                shop.closed_by_hand(&held, 100).await;
            }
            "правка перед самым обновлением" => {
                shop.edited_before(general(200), &[]).await;
                let mut user = remna_user(&shop.kit, &held).await;
                user.traffic_limit_bytes = (200 * GIB) as i64;
                shop.kit.remna.insert_user(user);
            }
            "деньги за докупку вернули" => {
                shop.refunded(&held).await;
                shop.in_panel(&held, 100).await;
            }
            "записи журнала испорчены" => {
                shop.edited_before(general(200), &[&held]).await;
                for details in [
                    json!({"traffic_limit_before": "сто", "traffic_limit": null}),
                    json!({"traffic_limit_before": true}),
                    json!([1, 2]),
                    json!("нет"),
                ] {
                    shop.journal("tariff.apply", None, details.clone()).await;
                    for action in [actions::CHANGE_LIMITS, actions::EXTRA_TRAFFIC_SETTLED] {
                        shop.journal(action, Some(&held), details.clone()).await;
                    }
                }
            }
            _ => {}
        }
        if !journal {
            shop.forget_journal().await;
        }
        let (limit, extra) = shop.state(&held).await;
        assert_eq!(extra, 10, "{case}");
        shop.upgrade().await;
        assert_eq!(
            shop.verdict(&held).await,
            (moved, base),
            "{case}, журнал: {journal}"
        );
        assert_eq!(shop.give_back().await, usize::from(moved.is_some()));
        let whole = moved.map_or(limit, |(_, to)| to);
        assert_eq!(shop.state(&held).await, (whole, 10), "{case}");
        shop.end_window(&held).await;
        let left = moved.map(|(from, _)| from).or(base).unwrap_or(100);
        assert_eq!(shop.state(&held).await, (left, 0), "{case}");
        shop.close().await;
    }
}

#[tokio::test]
async fn перенесённое_докупленное_тоже_возвращается() {
    let Some(mut shop) = Shop::open(CARRIED).await else {
        return;
    };
    let held = shop.buy(730, shop.month()).await;
    shop.pack(&held).await;
    let raised = Terms {
        general: Some(200),
        ..CARRIED
    };
    shop.edited_before(raised, &[&held]).await;
    shop.settled_before(&held, 10).await;
    assert_eq!(shop.state(&held).await, (200, 10));
    shop.upgrade().await;
    assert_eq!(shop.verdict(&held).await, (Some((200, 210)), None));
    assert_eq!(shop.give_back().await, 1);
    assert_eq!(shop.state(&held).await, (210, 10));
    shop.close().await;
}

#[tokio::test]
async fn возврат_включает_клиента_и_пишется_в_журнал() {
    let Some((shop, held)) = Shop::lost(MONTHLY, 740).await else {
        return;
    };
    set_user(&shop.kit, &held, |user| {
        user.user_traffic.used_traffic_bytes = (201 * GIB) as i64;
        user.status = UserStatus::Limited;
    })
    .await;
    let reads = shop.kit.remna.calls_of("get_user").len();
    let writes = shop.kit.remna.calls_of("update_user").len();
    assert_eq!(shop.give_back().await, 1);
    let user = remna_user(&shop.kit, &held).await;
    assert_eq!(user.status, UserStatus::Active);
    assert_eq!(shop.state(&held).await, (210, 10));
    assert_eq!(shop.kit.remna.calls_of("get_user").len(), reads + 1);
    assert_eq!(shop.kit.remna.calls_of("update_user").len(), writes + 1);
    let mut conn = shop.kit.services.store().conn().await.unwrap();
    let audit = conn
        .audit()
        .for_entity("subscription", held.id.0, 1)
        .await
        .unwrap();
    let mirror = conn.subscriptions().get(held.id).await.unwrap().mirror;
    drop(conn);
    assert_eq!(audit[0].action, actions::EXTRA_TRAFFIC_RETURNED);
    assert_eq!(audit[0].details["extra_traffic"], json!(10 * GIB));
    assert_eq!(audit[0].details["traffic_limit_before"], json!(200 * GIB));
    assert_eq!(audit[0].details["traffic_limit"], json!(210 * GIB));
    assert_eq!(mirror.traffic_limit_bytes, Some(210 * GIB));
    shop.close().await;
}

#[tokio::test]
async fn возврат_после_отказа_remnawave_не_прибавляет_дважды() {
    let Some((shop, held)) = Shop::lost(MONTHLY, 750).await else {
        return;
    };
    let ends = shop.window(&held).await.unwrap();
    shop.kit.remna.fail_on("get_user", Fault::Unavailable);
    assert_eq!(shop.give_back().await, 0);
    assert_eq!(shop.state(&held).await, (200, 10));
    shop.spend(&held, 1).await;
    shop.reset(&held).await;
    assert_eq!(shop.settle(ends + Days::minutes(2)).await, 0);
    assert_eq!(shop.state(&held).await, (200, 10));

    shop.kit
        .remna
        .fail_on("update_user", Fault::TimeoutAfterApply);
    shop.kit.remna.fail_after("get_user", 1, Fault::Unavailable);
    assert_eq!(shop.give_back().await, 0);
    assert_eq!(shop.state(&held).await, (210, 10));
    assert_eq!(shop.give_back().await, 1);
    assert_eq!(shop.state(&held).await, (210, 10));
    assert_eq!(shop.settle(ends + Days::minutes(3)).await, 1);
    assert_eq!(shop.state(&held).await, (200, 0));
    shop.close().await;
}

#[tokio::test]
async fn до_возврата_можно_докупить_продлить_и_править_тариф() {
    let Some((shop, held)) = Shop::lost(MONTHLY, 760).await else {
        return;
    };
    shop.pack(&held).await;
    assert_eq!(shop.state(&held).await, (210, 20));
    assert_eq!(shop.give_back().await, 1);
    assert_eq!(shop.state(&held).await, (220, 20));
    shop.close().await;

    let Some((mut shop, held)) = Shop::lost(MONTHLY, 761).await else {
        return;
    };
    shop.edit(general(300)).await;
    assert_eq!(shop.verdict(&held).await, (None, None));
    assert_eq!(shop.give_back().await, 0);
    assert_eq!(shop.state(&held).await, (310, 10));
    shop.close().await;

    let Some((shop, held)) = Shop::lost(MONTHLY, 762).await else {
        return;
    };
    shop.renew(&held).await;
    assert_eq!(shop.state(&held).await, (210, 10));
    shop.give_back().await;
    assert_eq!(shop.state(&held).await, (210, 10));
    shop.close().await;

    let burned = Terms {
        reset: TrafficReset::OnPayment,
        ..MONTHLY
    };
    let Some((shop, held)) = Shop::lost(burned, 763).await else {
        return;
    };
    shop.renew(&held).await;
    assert_eq!(shop.state(&held).await, (200, 0));
    assert_eq!(shop.give_back().await, 0);
    assert_eq!(shop.state(&held).await, (200, 0));
    shop.close().await;

    let Some((shop, held)) = Shop::lost(MONTHLY, 764).await else {
        return;
    };
    let order = shop.paid(held.client_id, shop.long(), Some(&held)).await;
    shop.deliver(order).await;
    assert_eq!(shop.state(&held).await, (310, 10));
    assert_eq!(shop.give_back().await, 0);
    assert_eq!(shop.verdict(&held).await, (None, None));
    shop.end_window(&held).await;
    assert_eq!(shop.state(&held).await, (300, 0));
    shop.close().await;
}

#[tokio::test]
async fn чужой_лимит_остаётся_и_после_конца_окна() {
    for (number, gb) in [(800, 150), (801, 500)] {
        let Some((shop, held)) = Shop::lost(MONTHLY, number).await else {
            return;
        };
        shop.in_panel(&held, gb).await;
        assert_eq!(shop.give_back().await, 0);
        assert_eq!(shop.state(&held).await, (gb, 10));
        assert_eq!(shop.verdict(&held).await, (None, Some(gb)));
        shop.end_window(&held).await;
        assert_eq!(shop.state(&held).await, (gb, 0));
        shop.close().await;
    }

    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let held = shop.buy(802, shop.month()).await;
    shop.pack(&held).await;
    shop.edited_before(general(200), &[]).await;
    shop.saved_before(general(300)).await;
    let mut user = remna_user(&shop.kit, &held).await;
    user.traffic_limit_bytes = (200 * GIB) as i64;
    shop.kit.remna.insert_user(user);
    shop.upgrade().await;
    assert_eq!(shop.verdict(&held).await, (Some((300, 310)), None));
    assert_eq!(shop.give_back().await, 0);
    assert_eq!(shop.state(&held).await, (200, 10));
    shop.end_window(&held).await;
    assert_eq!(shop.state(&held).await, (200, 0));
    shop.close().await;
}

#[tokio::test]
async fn недовыданная_докупка_не_сбивает_возврат() {
    let mut number = 780;
    for lost_answer in [false, true] {
        for delivered_first in [false, true] {
            number += 1;
            let Some((shop, held)) = Shop::lost(MONTHLY, number).await else {
                return;
            };
            let late = shop.pack_paid(&held).await;
            shop.undelivered(late, lost_answer).await;
            if delivered_first {
                shop.deliver(late).await;
                assert_eq!(shop.give_back().await, 1);
            } else {
                assert_eq!(shop.give_back().await, 1);
                shop.deliver(late).await;
            }
            assert_eq!(
                shop.state(&held).await,
                (220, 20),
                "{lost_answer} {delivered_first}"
            );
            shop.close().await;
        }
    }
}

#[tokio::test]
async fn возврат_после_окна_уступает_ручному_лимиту_и_продлению() {
    let Some(mut shop) = Shop::open(MONTHLY).await else {
        return;
    };
    let subs = [
        shop.buy(790, shop.month()).await,
        shop.buy(791, shop.month()).await,
        shop.buy(792, shop.month()).await,
    ];
    let [set, renewed, left] = &subs;
    for held in &subs {
        shop.pack(held).await;
    }
    shop.edited_before(general(200), &[set, renewed, left])
        .await;
    for held in &subs {
        shop.settled_before(held, 0).await;
    }
    shop.upgrade().await;
    for held in &subs {
        assert_eq!(shop.state(held).await, (190, 0));
        assert_eq!(shop.verdict(held).await, (Some((190, 200)), None));
    }
    shop.kit
        .services
        .subscriptions()
        .change_limits(
            set.id,
            &LimitsChange {
                traffic_limit_bytes: Some(Some(190 * GIB)),
                ..Default::default()
            },
            ADMIN,
        )
        .await
        .unwrap();
    shop.renew(renewed).await;
    shop.give_back().await;
    assert_eq!(shop.state(set).await, (190, 0));
    assert_eq!(shop.state(renewed).await, (200, 0));
    assert_eq!(shop.state(left).await, (200, 0));
    shop.close().await;
}

#[tokio::test]
async fn возвращённая_докупка_получает_конец_по_новому_сбросу() {
    let paid = Terms {
        reset: TrafficReset::OnPayment,
        ..MONTHLY
    };
    let Some(mut shop) = Shop::open(paid).await else {
        return;
    };
    let held = shop.buy(770, shop.month()).await;
    shop.pack(&held).await;
    shop.edited_before(general(200), &[&held]).await;
    set_user(&shop.kit, &held, |user| {
        user.traffic_limit_strategy = TrafficReset::Month.strategy();
    })
    .await;
    assert_eq!(shop.window(&held).await, None);
    shop.upgrade().await;
    assert_eq!(shop.give_back().await, 1);
    assert_eq!(shop.state(&held).await, (210, 10));
    let ends = shop.window(&held).await.expect("у докупки нет конца");
    assert!(ends > Utc::now() && ends <= Utc::now() + Days::days(32));
    shop.end_window(&held).await;
    assert_eq!(shop.state(&held).await, (200, 0));
    shop.close().await;
}
