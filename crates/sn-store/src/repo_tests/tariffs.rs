use super::fixtures::*;
use crate::testing::test_store;
use crate::*;
use sn_domain::ids::{CategoryId, SquadId, TariffId};
use sn_domain::money::{Currency, Stars};
use sn_domain::order::{NewOrder, OrderKind, PurchaseIntent};
use sn_domain::pricing::{QuoteRequest, quote};
use sn_domain::subscription::{AutoRenewState, SubscriptionKind};
use sn_domain::tariff::CurrencyPrices;
use uuid::Uuid;

#[tokio::test]
async fn правка_тарифа_выключает_исчезнувший_срок_и_сохраняет_заказ_на_него() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let first = category(&mut conn, "Unblock").await;
    let second = category(&mut conn, "Семейный").await;
    let created = conn
        .tariffs()
        .create(&tariff(
            first,
            vec![period(30, 349, 24_900, 175), period(90, 899, 64_900, 450)],
            &[3, 1],
        ))
        .await
        .unwrap();
    let month = created
        .periods
        .iter()
        .find(|p| p.days == 30)
        .unwrap()
        .clone();
    let quarter = created
        .periods
        .iter()
        .find(|p| p.days == 90)
        .unwrap()
        .clone();
    let client = client(&mut conn, &Person::NOBODY).await;
    let sub = conn
        .subscriptions()
        .create(&NewSubscription {
            client_id: client,
            tariff_id: Some(created.id),
            kind: SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: AutoRenewState {
                enabled: true,
                period_id: Some(quarter.id),
                pinned: false,
            },
        })
        .await
        .unwrap();
    let priced = quote(&QuoteRequest {
        currency: Currency::Usd,
        tariff: &created,
        period_id: quarter.id,
        extra_devices: 0,
        sell_extra_devices: true,
        adjustments: &[],
        promotion: None,
        personal: None,
    })
    .unwrap();
    let order = conn
        .orders()
        .create(&NewOrder {
            client_id: client,
            subscription_id: Some(sub.id),
            kind: OrderKind::Renewal,
            intent: PurchaseIntent::Subscription {
                tariff_id: created.id,
                period_id: quarter.id,
                extra_devices: 0,
                target: Some(sub.id),
            },
            quote: priced.clone(),
            snapshot: Some(created.snapshot(&quarter)),
        })
        .await
        .unwrap();

    let mut changed = tariff(
        second,
        vec![
            period(30, 399, 29_900, 200),
            period(365, 2_999, 219_000, 1_500),
        ],
        &[2, 3, 2],
    );
    changed.name = "  Unblock Плюс ".into();
    changed.on_sale = false;
    let updated = conn.tariffs().update(created.id, &changed).await.unwrap();

    assert_eq!(updated.id, created.id);
    assert_eq!(updated.category_id, second);
    assert_eq!(updated.name, "Unblock Плюс");
    assert!(!updated.on_sale);
    assert_eq!(
        updated.squads,
        [SquadId(Uuid::from_u128(2)), SquadId(Uuid::from_u128(3))]
    );
    let by_days = |days: u32| updated.periods.iter().find(|p| p.days == days).unwrap();
    assert_eq!(by_days(30).id, month.id);
    assert_eq!(by_days(30).prices.usd, Some(399));
    assert_eq!(by_days(30).stars, Some(Stars(200)));
    assert!(by_days(30).active);
    assert_eq!(by_days(90).id, quarter.id);
    assert!(!by_days(90).active);
    assert_eq!(by_days(90).prices.usd, Some(899));
    assert!(by_days(365).active);
    assert_eq!(updated.periods.len(), 3);
    assert!(
        updated
            .offered_periods(Currency::Usd)
            .iter()
            .all(|p| p.days != 90)
    );

    let stored = conn.orders().get(order.id).await.unwrap();
    assert_eq!(stored.quote, priced);
    assert_eq!(stored.snapshot.unwrap().period_id, quarter.id);
    assert_eq!(
        stored.intent,
        PurchaseIntent::Subscription {
            tariff_id: created.id,
            period_id: quarter.id,
            extra_devices: 0,
            target: Some(sub.id),
        }
    );
    let renewing = conn.subscriptions().get(sub.id).await.unwrap();
    assert_eq!(renewing.autorenew.period_id, Some(quarter.id));

    let mut back = changed.clone();
    back.periods.push(period(90, 949, 69_900, 470));
    let restored = conn.tariffs().update(created.id, &back).await.unwrap();
    let again = restored.periods.iter().find(|p| p.days == 90).unwrap();
    assert_eq!(again.id, quarter.id);
    assert!(again.active);
    assert_eq!(again.prices.usd, Some(949));
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn неудачная_правка_тарифа_не_меняет_ничего() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let first = category(&mut conn, "Unblock").await;
    let created = conn
        .tariffs()
        .create(&tariff(first, vec![period(30, 349, 24_900, 175)], &[1]))
        .await
        .unwrap();

    let mut doubled = tariff(first, vec![period(30, 1, 1, 1), period(30, 2, 2, 2)], &[1]);
    doubled.name = "Дубль".into();
    assert!(matches!(
        conn.tariffs().update(created.id, &doubled).await,
        Err(StoreError::Invalid(_))
    ));

    let mut broken = tariff(first, vec![period(30, 1, 1, 1), period(60, 2, 2, 2)], &[9]);
    broken.name = "Сломанный".into();
    broken.periods[1].stars = Some(Stars(0));
    assert!(matches!(
        conn.tariffs().update(created.id, &broken).await,
        Err(StoreError::Invalid(_))
    ));
    assert_eq!(conn.tariffs().get(created.id).await.unwrap(), created);

    assert!(matches!(
        conn.tariffs()
            .update(TariffId(created.id.0 + 1_000), &broken)
            .await,
        Err(StoreError::NotFound(_))
    ));

    let mut tx = db.store.begin().await.unwrap();
    let mut renamed = tariff(first, vec![period(30, 349, 24_900, 175)], &[1, 1]);
    renamed.name = "Переименован".into();
    renamed.periods[0].prices = CurrencyPrices {
        usd: Some(359),
        rub: None,
    };
    let inside = tx.tariffs().update(created.id, &renamed).await.unwrap();
    assert_eq!(inside.squads.len(), 1);
    tx.rollback().await.unwrap();
    assert_eq!(conn.tariffs().get(created.id).await.unwrap(), created);

    let twice = conn
        .tariffs()
        .create(&tariff(
            first,
            vec![period(7, 1, 1, 1), period(7, 1, 1, 1)],
            &[1],
        ))
        .await;
    assert!(matches!(twice, Err(StoreError::Invalid(_))));
    assert_eq!(conn.tariffs().list(true).await.unwrap().len(), 1);
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn лимит_подписок_категории_и_лесенка_скидок_хранятся_и_читаются() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let first = category(&mut conn, "С обходом").await;
    assert_eq!(
        conn.tariffs()
            .category(first)
            .await
            .unwrap()
            .subscription_limit,
        None
    );
    let limited = conn
        .tariffs()
        .set_subscription_limit(first, Some(1))
        .await
        .unwrap();
    assert_eq!(limited.subscription_limit, Some(1));
    let renamed = conn
        .tariffs()
        .update_category(first, "Обход", Some(2), true)
        .await
        .unwrap();
    assert_eq!(renamed.subscription_limit, Some(1));
    assert_eq!(
        conn.tariffs().categories(true).await.unwrap()[0].subscription_limit,
        Some(1)
    );
    conn.tariffs()
        .set_subscription_limit(first, None)
        .await
        .unwrap();
    assert_eq!(
        conn.tariffs()
            .category(first)
            .await
            .unwrap()
            .subscription_limit,
        None
    );
    assert!(
        conn.tariffs()
            .set_subscription_limit(first, Some(0))
            .await
            .is_err()
    );
    let created = conn
        .tariffs()
        .create(&tariff(first, vec![period(30, 349, 24_900, 175)], &[1]))
        .await
        .unwrap();
    assert!(created.device_discounts.is_empty());
    let ladder = [
        sn_domain::tariff::DeviceDiscount {
            from: 1,
            percent: 5,
        },
        sn_domain::tariff::DeviceDiscount {
            from: 2,
            percent: 10,
        },
    ];
    conn.tariffs()
        .set_device_discounts(created.id, &ladder)
        .await
        .unwrap();
    let stored = conn.tariffs().get(created.id).await.unwrap();
    assert_eq!(stored.device_discounts, ladder.to_vec());
    assert!(
        conn.tariffs()
            .set_device_discounts(TariffId(9_999_999), &ladder)
            .await
            .is_err()
    );
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn тариф_по_номеру_читается_так_же_как_в_списке() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let cat = category(&mut conn, "Основные").await;
    let created = conn
        .tariffs()
        .create(&tariff(
            cat,
            vec![
                period(365, 2_990, 199_000, 1_400),
                period(30, 349, 24_900, 175),
                period(90, 899, 64_900, 450),
            ],
            &[7, 3, 5],
        ))
        .await
        .unwrap();
    let bare = conn
        .tariffs()
        .create(&tariff(cat, Vec::new(), &[]))
        .await
        .unwrap();
    let listed = conn.tariffs().list(true).await.unwrap();
    for id in [created.id, bare.id] {
        let one = conn.tariffs().get(id).await.unwrap();
        let same = listed.iter().find(|t| t.id == id).unwrap();
        assert_eq!(&one, same);
    }
    assert_eq!(created.periods.len(), 3);
    conn.tariffs().soft_delete(bare.id).await.unwrap();
    assert!(matches!(
        conn.tariffs().get(bare.id).await,
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(
        conn.tariffs().get(TariffId(987_654)).await,
        Err(StoreError::NotFound(_))
    ));
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn смена_порядка_тарифов_и_сроков_сохраняет_номера_сроков() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let cat1 = category(&mut conn, "Основные").await;
    let cat2 = category(&mut conn, "Дополнительные").await;

    let mut t1_input = tariff(
        cat1,
        vec![period(7, 99, 7_900, 50), period(30, 349, 24_900, 175)],
        &[1],
    );
    t1_input.name = "Первый".into();
    let t1 = conn.tariffs().create(&t1_input).await.unwrap();

    let mut t2_input = tariff(cat1, vec![period(30, 499, 34_900, 250)], &[1]);
    t2_input.name = "Второй".into();
    let t2 = conn.tariffs().create(&t2_input).await.unwrap();

    let mut t3_input = tariff(cat1, vec![period(30, 699, 49_900, 350)], &[1]);
    t3_input.name = "Третий".into();
    let t3 = conn.tariffs().create(&t3_input).await.unwrap();

    let mut other_input = tariff(cat2, vec![period(30, 199, 14_900, 100)], &[1]);
    other_input.name = "Чужой".into();
    let other = conn.tariffs().create(&other_input).await.unwrap();

    let ordered = conn
        .tariffs()
        .reorder(cat1, &[t3.id, t1.id, t2.id])
        .await
        .unwrap();
    assert_eq!(ordered, vec![t3.id, t1.id, t2.id]);

    let in_cat1: Vec<TariffId> = conn
        .tariffs()
        .list(true)
        .await
        .unwrap()
        .into_iter()
        .filter(|t| t.category_id == cat1)
        .map(|t| t.id)
        .collect();
    assert_eq!(in_cat1, vec![t3.id, t1.id, t2.id]);

    assert!(matches!(
        conn.tariffs().reorder(cat1, &[t1.id, other.id]).await,
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        conn.tariffs().reorder(cat1, &[t1.id, t1.id]).await,
        Err(StoreError::Invalid(_))
    ));

    let p7_before = t1.periods.iter().find(|p| p.days == 7).unwrap().id;
    let p30_before = t1.periods.iter().find(|p| p.days == 30).unwrap().id;
    let mut p1 = period(1, 29, 1_900, 15);
    p1.sort = 0;
    let mut p30 = period(30, 349, 24_900, 175);
    p30.sort = 1;
    let mut p7 = period(7, 99, 7_900, 50);
    p7.sort = 2;
    let mut updated_input = tariff(cat1, vec![p1, p30, p7], &[1]);
    updated_input.name = "Первый".into();
    updated_input.sort = 1;
    let updated = conn.tariffs().update(t1.id, &updated_input).await.unwrap();

    let days: Vec<u32> = updated.periods.iter().map(|p| p.days).collect();
    assert_eq!(days, vec![1, 30, 7]);
    assert_eq!(
        updated.periods.iter().find(|p| p.days == 30).unwrap().id,
        p30_before
    );
    assert_eq!(
        updated.periods.iter().find(|p| p.days == 7).unwrap().id,
        p7_before
    );

    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn тарифы_категории_переносятся_в_конец_другой() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let from = category(&mut conn, "Старая").await;
    let to = category(&mut conn, "Новая").await;
    let gone = category(&mut conn, "Удалённая").await;
    conn.tariffs().delete_category(gone).await.unwrap();
    let mut made = Vec::new();
    for (place, name, sort) in [
        (from, "Второй", 7),
        (from, "Первый", 3),
        (to, "Свой", 40),
        (from, "Без продаж", 9),
        (from, "Удалённый", 1),
    ] {
        let mut new = tariff(place, vec![period(30, 349, 24_900, 175)], &[1]);
        new.name = name.into();
        new.sort = sort;
        new.on_sale = name != "Без продаж";
        made.push(conn.tariffs().create(&new).await.unwrap());
    }
    conn.tariffs().soft_delete(made[4].id).await.unwrap();

    let locked = conn
        .tariffs()
        .lock_categories(&[to, gone, from])
        .await
        .unwrap();
    assert_eq!(
        locked.iter().map(|c| c.id).collect::<Vec<_>>(),
        vec![from, to]
    );
    assert_eq!(
        conn.tariffs().move_tariffs(from, to).await.unwrap(),
        vec!["Первый", "Второй", "Без продаж"]
    );
    assert_eq!(conn.tariffs().category_tariffs(from).await.unwrap(), 0);
    let list = conn.tariffs().list(true).await.unwrap();
    assert_eq!(
        list.iter()
            .map(|t| (t.name.as_str(), t.category_id, t.sort, t.on_sale))
            .collect::<Vec<_>>(),
        vec![
            ("Свой", to, 0, true),
            ("Первый", to, 1, true),
            ("Второй", to, 2, true),
            ("Без продаж", to, 3, false),
        ]
    );
    assert!(
        conn.tariffs()
            .move_tariffs(from, to)
            .await
            .unwrap()
            .is_empty()
    );
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn порядок_категорий_меняется_целиком_и_дописывает_пропущенные() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let first = category(&mut conn, "Первая").await;
    let second = category(&mut conn, "Вторая").await;
    let third = category(&mut conn, "Третья").await;
    let gone = category(&mut conn, "Удалённая").await;
    conn.tariffs().delete_category(gone).await.unwrap();
    let order = |list: Vec<sn_domain::tariff::Category>| {
        list.into_iter().map(|c| (c.id, c.sort)).collect::<Vec<_>>()
    };
    assert_eq!(
        order(conn.tariffs().categories(true).await.unwrap()),
        vec![(first, 0), (second, 0), (third, 0)]
    );

    let ordered = conn
        .tariffs()
        .reorder_categories(&[third, first])
        .await
        .unwrap();
    assert_eq!(ordered, vec![third, first, second]);
    assert_eq!(
        order(conn.tariffs().categories(true).await.unwrap()),
        vec![(third, 0), (first, 1), (second, 2)]
    );
    assert_eq!(conn.tariffs().next_category_sort().await.unwrap(), 3);

    let hidden = conn
        .tariffs()
        .update_category(second, "Вторая", None, false)
        .await
        .unwrap();
    assert_eq!(hidden.sort, 2);
    conn.tariffs()
        .reorder_categories(&[second, third, first])
        .await
        .unwrap();
    assert_eq!(
        order(conn.tariffs().categories(true).await.unwrap()),
        vec![(second, 0), (third, 1), (first, 2)]
    );
    assert_eq!(
        order(conn.tariffs().categories(false).await.unwrap()),
        vec![(third, 1), (first, 2)]
    );

    for wrong in [
        vec![first, first],
        vec![first, gone],
        vec![first, CategoryId(i64::MAX)],
    ] {
        assert!(matches!(
            conn.tariffs().reorder_categories(&wrong).await,
            Err(StoreError::Invalid(_))
        ));
    }
    assert_eq!(
        order(conn.tariffs().categories(true).await.unwrap()),
        vec![(second, 0), (third, 1), (first, 2)]
    );
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn номер_новой_категории_после_последней() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    assert_eq!(conn.tariffs().next_category_sort().await.unwrap(), 0);
    let first = category(&mut conn, "Первая").await;
    conn.tariffs()
        .update_category(first, "Первая", Some(i32::MAX), true)
        .await
        .unwrap();
    assert_eq!(conn.tariffs().next_category_sort().await.unwrap(), i32::MAX);
    conn.tariffs()
        .update_category(first, "Первая", Some(-5), true)
        .await
        .unwrap();
    assert_eq!(conn.tariffs().next_category_sort().await.unwrap(), -4);
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn правила_продления_хранятся_отдельно_от_правки_тарифа() {
    use sn_domain::renewal::{RenewalRules, RenewalTraffic, TrafficAfterEnd};
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let group = category(&mut conn, "Стандарт").await;
    let input = tariff(group, vec![period(30, 349, 24_900, 175)], &[1]);
    let created = conn.tariffs().create(&input).await.unwrap();
    assert!(created.renewal.is_default());
    let rules = RenewalRules {
        traffic: RenewalTraffic::Transfer,
        after_end: TrafficAfterEnd::Burn,
        min_days: Some(10),
        from_other: true,
        when_hidden: false,
    };
    conn.tariffs()
        .set_renewal(created.id, &rules)
        .await
        .unwrap();
    let mut changed = input.clone();
    changed.name = "Стандарт — 100 ГБ".into();
    conn.tariffs().update(created.id, &changed).await.unwrap();
    let read = conn.tariffs().get(created.id).await.unwrap();
    assert_eq!(read.name, "Стандарт — 100 ГБ");
    assert_eq!(read.renewal, rules);
    conn.tariffs()
        .set_renewal(created.id, &RenewalRules::default())
        .await
        .unwrap();
    let empty: bool = sqlx::query_scalar("SELECT renewal IS NULL FROM tariffs WHERE id = $1")
        .bind(created.id.0)
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert!(empty);
    assert!(
        conn.tariffs()
            .set_renewal(TariffId(created.id.0 + 1_000), &rules)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn сроки_с_одними_днями_живут_по_своим_номерам_после_правки() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let cat = category(&mut conn, "Сроки").await;
    let gib = 1024 * 1024 * 1024;
    let mut small = period(30, 199, 14_900, 100);
    small.traffic_limit_bytes = Some(50 * gib);
    let mut big = period(30, 499, 34_900, 250);
    big.traffic_limit_bytes = Some(500 * gib);
    let created = conn
        .tariffs()
        .create(&tariff(
            cat,
            vec![small, period(30, 349, 24_900, 175), big],
            &[1],
        ))
        .await
        .unwrap();
    let limits: Vec<Option<u64>> = created
        .periods
        .iter()
        .map(|p| p.traffic_limit_bytes)
        .collect();
    assert_eq!(limits, vec![Some(50 * gib), None, Some(500 * gib)]);
    let ids: Vec<_> = created.periods.iter().map(|p| p.id).collect();

    let client = client(&mut conn, &Person::NOBODY).await;
    let sub = conn
        .subscriptions()
        .create(&NewSubscription {
            client_id: client,
            tariff_id: Some(created.id),
            kind: SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: AutoRenewState {
                enabled: true,
                period_id: Some(ids[2]),
                pinned: false,
            },
        })
        .await
        .unwrap();

    let mut edited: Vec<NewPeriod> = created
        .periods
        .iter()
        .rev()
        .enumerate()
        .map(|(sort, p)| NewPeriod {
            id: Some(p.id),
            traffic_limit_bytes: p.traffic_limit_bytes,
            days: p.days,
            prices: p.prices,
            stars: p.stars,
            sort: sort as i32,
            active: true,
        })
        .collect();
    edited[0].traffic_limit_bytes = Some(700 * gib);
    edited[0].prices.rub = Some(44_900);
    edited[2].traffic_limit_bytes = Some(70 * gib);
    let updated = conn
        .tariffs()
        .update(created.id, &tariff(cat, edited, &[1]))
        .await
        .unwrap();
    let by_id = |id| updated.periods.iter().find(|p| p.id == id).unwrap();
    assert_eq!(by_id(ids[2]).traffic_limit_bytes, Some(700 * gib));
    assert_eq!(by_id(ids[2]).prices.rub, Some(44_900));
    assert_eq!(by_id(ids[0]).traffic_limit_bytes, Some(70 * gib));
    assert_eq!(by_id(ids[1]).traffic_limit_bytes, None);
    assert_eq!(updated.periods.len(), 3);
    let kept = conn.subscriptions().get(sub.id).await.unwrap();
    assert_eq!(kept.autorenew.period_id, Some(ids[2]));
    assert_eq!(
        updated.traffic_for(kept.autorenew.period_id).limit_bytes,
        Some(700 * gib)
    );

    let mut old_style = period(30, 349, 24_900, 175);
    old_style.sort = 0;
    let mut gone_small = period(30, 199, 14_900, 100);
    gone_small.traffic_limit_bytes = Some(70 * gib);
    gone_small.sort = 1;
    let again = conn
        .tariffs()
        .update(created.id, &tariff(cat, vec![old_style, gone_small], &[1]))
        .await
        .unwrap();
    let active: Vec<_> = again
        .periods
        .iter()
        .filter(|p| p.active)
        .map(|p| p.id)
        .collect();
    assert_eq!(active, vec![ids[1], ids[0]]);
    assert!(
        !again
            .periods
            .iter()
            .find(|p| p.id == ids[2])
            .unwrap()
            .active
    );

    let restored = conn
        .tariffs()
        .update(
            created.id,
            &tariff(
                cat,
                vec![NewPeriod {
                    id: Some(ids[2]),
                    ..period(30, 499, 34_900, 250)
                }],
                &[1],
            ),
        )
        .await;
    assert!(
        matches!(restored, Ok(ref t) if t.periods.iter().any(|p| p.id == ids[2] && p.active && p.traffic_limit_bytes.is_none()))
    );

    assert!(matches!(
        conn.tariffs()
            .update(
                created.id,
                &tariff(cat, vec![period(30, 1, 1, 1), period(30, 2, 2, 2)], &[1])
            )
            .await,
        Err(StoreError::Invalid(_))
    ));
    let mut twins_ids = vec![period(30, 1, 1, 1), period(90, 2, 2, 2)];
    twins_ids[0].id = Some(ids[0]);
    twins_ids[1].id = Some(ids[0]);
    assert!(matches!(
        conn.tariffs()
            .update(created.id, &tariff(cat, twins_ids, &[1]))
            .await,
        Err(StoreError::Invalid(_))
    ));

    drop(conn);
    db.cleanup().await;
}
