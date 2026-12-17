use super::renewal_devices::{options_on, subscribed, with_extra};
use super::*;
use sn_domain::money::{Currency, Money};

#[tokio::test]
async fn запрещённый_тариф_виден_в_списке_а_при_выборе_бот_называет_причину() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let standard = with_extra(&db, "Обычный", "Стандарт", 3).await;
    let premium = with_extra(&db, "Быстрый", "Премиум", 3).await;
    handle_update(&ctx, text_update(1, 791, "/start")).await;
    let client = client_of(&services, 791).await.unwrap();
    let choose = format!("t:{}", standard.id);
    handle_update(&ctx, callback_update(2, 791, "buy")).await;
    let list = last_buttons(&server).await;
    handle_update(&ctx, callback_update(3, 791, &choose)).await;
    let open = last_text(&server).await;
    let open_buttons = last_buttons(&server).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.client_tariff_blocks()
            .put(client.id, standard.id, Some("Раздавали доступ"), None)
            .await
            .unwrap();
    }
    handle_update(&ctx, callback_update(4, 791, "buy")).await;
    assert_eq!(last_buttons(&server).await, list);
    handle_update(&ctx, callback_update(5, 791, &choose)).await;
    let refused = last_text(&server).await;
    assert_ne!(refused, open);
    assert!(refused.contains("Стандарт"), "{refused}");
    assert!(refused.contains("Раздавали доступ"), "{refused}");
    let buttons = last_buttons(&server).await;
    assert!(!buttons.contains(&"pay".to_string()), "{buttons:?}");
    assert_ne!(buttons, open_buttons);
    handle_update(&ctx, callback_update(6, 791, &format!("t:{}", premium.id))).await;
    let other = last_text(&server).await;
    assert!(!other.contains("Раздавали доступ"), "{other}");
    assert!(other.contains("Премиум"), "{other}");
    assert!(!other.contains("недоступен"), "{other}");
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.client_tariff_blocks()
            .remove(client.id, standard.id)
            .await
            .unwrap();
    }
    handle_update(&ctx, callback_update(7, 791, &choose)).await;
    assert_eq!(last_text(&server).await, open);
    db.cleanup().await;
}

#[tokio::test]
async fn своя_цена_устройств_стоит_в_сводке_и_на_экране_выбора() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options_on(&services).await;
    let standard = with_extra(&db, "Обычный", "Стандарт", 3).await;
    let premium = with_extra(&db, "Быстрый", "Премиум", 3).await;
    handle_update(&ctx, text_update(1, 792, "/start")).await;
    let client = client_of(&services, 792).await.unwrap();
    let sub = subscribed(&db, client.id, &standard, 2, 93).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        assert!(
            conn.subscriptions()
                .set_device_price(sub, Some(standard.id), Some(Money::new(40, Currency::Usd)))
                .await
                .unwrap()
        );
    }
    handle_update(&ctx, callback_update(2, 792, "buy")).await;
    handle_update(&ctx, callback_update(3, 792, &format!("t:{}", standard.id))).await;
    handle_update(
        &ctx,
        callback_update(4, 792, &format!("p:{}", standard.periods[0].id)),
    )
    .await;
    let summary = last_text(&server).await;
    assert!(
        summary.contains("Доп. устройства: 2 × 1\u{a0}месяц — $0.80"),
        "{summary}"
    );
    assert!(summary.contains("К оплате: <b>$3.79</b>"), "{summary}");
    handle_update(&ctx, callback_update(5, 792, "dv")).await;
    let choice = last_text(&server).await;
    assert!(choice.contains("$0.40 в месяц"), "{choice}");
    handle_update(&ctx, callback_update(6, 792, &format!("t:{}", premium.id))).await;
    handle_update(
        &ctx,
        callback_update(7, 792, &format!("p:{}", premium.periods[0].id)),
    )
    .await;
    let other = last_text(&server).await;
    assert!(
        other.contains("Доп. устройства: 2 × 1\u{a0}месяц — $2.00"),
        "{other}"
    );
    db.cleanup().await;
}
