use super::*;
use chrono::{Duration, Utc};
use sn_domain::ids::{RemnaUserId, SquadId};
use sn_domain::subscription::{
    AutoRenewState, RemnaLink, RemnaMirror, SubscriptionKind, SubscriptionStatus,
};
use sn_domain::tariff::Tariff;
use sn_domain::traffic::{GIB, TrafficReset};
use sn_store::NewSubscription;

pub(super) async fn terms(db: &TestDb) -> Tariff {
    let mut conn = db.store.conn().await.unwrap();
    let category = conn
        .tariffs()
        .create_category(&NewCategory {
            name: "Подписка".into(),
            sort: 0,
            visible: true,
        })
        .await
        .unwrap()
        .id;
    let period = |sort: i32, days: u32, usd: i64, own: Option<u64>| NewPeriod {
        id: None,
        traffic_limit_bytes: own.map(|gb| gb * GIB),
        days,
        prices: CurrencyPrices {
            usd: Some(usd),
            rub: Some(usd * 100),
        },
        stars: None,
        sort,
        active: true,
    };
    conn.tariffs()
        .create(&NewTariff {
            traffic_addon: None,
            category_id: category,
            name: "Стандарт".into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: 3,
                extra: None,
            },
            traffic: TrafficPolicy {
                limit_bytes: Some(100 * GIB),
                reset: TrafficReset::Month,
            },
            squads: vec![SquadId(uuid::Uuid::from_u128(1))],
            external_squad: None,
            periods: vec![
                period(0, 30, 149, Some(50)),
                period(1, 30, 199, None),
                period(2, 30, 349, Some(250)),
                period(3, 90, 549, None),
            ],
        })
        .await
        .unwrap()
}

fn plain(list: Vec<String>) -> Vec<String> {
    list.into_iter().map(|s| s.replace('\u{a0}', " ")).collect()
}

#[tokio::test]
async fn у_сроков_в_кнопках_объём_а_при_продлении_первым_купленный_срок() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let tariff = terms(&db).await;
    handle_update(&ctx, text_update(1, 931, "/start")).await;
    handle_update(&ctx, callback_update(2, 931, "buy")).await;
    let text = last_text(&server).await.replace('\u{a0}', " ");
    assert!(
        text.contains("Трафик: зависит от срока, сброс 1-го числа"),
        "{text}"
    );
    let labels = plain(last_labels(&server).await);
    assert_eq!(
        labels[..4],
        [
            "30 дней · 50 ГБ — $1.49",
            "30 дней · 100 ГБ — $1.99",
            "30 дней · 250 ГБ — $3.49",
            "90 дней · 100 ГБ — $5.49, $1.83 в месяц, выгоднее на 8%",
        ]
    );

    let client = client_of(&services, 931).await.unwrap().id;
    let bought = tariff.periods[2].id;
    {
        let mut conn = db.store.conn().await.unwrap();
        let sub = conn
            .subscriptions()
            .create(&NewSubscription {
                client_id: client,
                tariff_id: Some(tariff.id),
                kind: SubscriptionKind::Paid,
                extra_devices: 0,
                autorenew: AutoRenewState {
                    enabled: false,
                    period_id: Some(bought),
                    pinned: false,
                },
            })
            .await
            .unwrap();
        conn.subscriptions()
            .link_remna(
                sub.id,
                &RemnaLink {
                    user_id: RemnaUserId(sub.id.0),
                    username: format!("user_{}", sub.id),
                    short_uuid: None,
                },
            )
            .await
            .unwrap();
        conn.subscriptions()
            .apply_mirror(
                sub.id,
                &RemnaMirror {
                    status: Some(SubscriptionStatus::Active),
                    expire_at: Some(Utc::now() + Duration::days(20)),
                    ..RemnaMirror::default()
                },
            )
            .await
            .unwrap();
    }
    handle_update(&ctx, callback_update(3, 931, "buy")).await;
    let text = last_text(&server).await.replace('\u{a0}', " ");
    assert!(text.contains("Трафик: 250 ГБ, сброс 1-го числа"), "{text}");
    let labels = plain(last_labels(&server).await);
    assert_eq!(labels[0], "30 дней · 250 ГБ — $3.49", "{labels:?}");
    assert_eq!(labels[1], "30 дней · 50 ГБ — $1.49", "{labels:?}");
    assert_eq!(last_buttons(&server).await[0], format!("p:{bought}"));
    db.cleanup().await;
}

#[tokio::test]
async fn без_своего_трафика_у_сроков_кнопки_прежние() {
    let Some((db, _services, server, ctx)) = setup().await else {
        return;
    };
    let tariff = terms(&db).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query("UPDATE tariff_periods SET traffic_limit_bytes = NULL, active = (days = 90 OR id = $1) WHERE tariff_id = $2")
            .bind(tariff.periods[1].id.0)
            .bind(tariff.id.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    handle_update(&ctx, text_update(1, 932, "/start")).await;
    handle_update(&ctx, callback_update(2, 932, "buy")).await;
    let text = last_text(&server).await.replace('\u{a0}', " ");
    assert!(text.contains("Трафик: 100 ГБ, сброс 1-го числа"), "{text}");
    let labels = plain(last_labels(&server).await);
    assert_eq!(labels[0], "30 дней — $1.99", "{labels:?}");
    db.cleanup().await;
}
