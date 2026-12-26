use super::*;
use crate::checkout::testkit::*;
use sn_domain::ids::AdminId;
use sn_domain::settings::{SharedRemna, keys};
use sn_domain::tariff::Tariff;
use sn_domain::traffic::TrafficPolicy;
use sn_remnawave::{ExternalSquad, ExternalSquadInfo};
use uuid::Uuid;

pub(super) fn external(n: u128, name: &str) -> ExternalSquad {
    ExternalSquad {
        uuid: Uuid::from_u128(0xe000_0000_0000_4000_8000_0000_0000_0000 + n),
        name: name.into(),
        view_position: 0,
        info: ExternalSquadInfo::default(),
        subscription_settings: None,
        hwid_settings: None,
        custom_remarks: None,
        subpage_config_uuid: None,
    }
}

pub(super) async fn share(kit: &Kit, squad: Option<&ExternalSquad>) {
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::REMNA_SHARED,
                &SharedRemna {
                    external_squad: squad.map(|s| SquadId(s.uuid)),
                    ..SharedRemna::default()
                },
                None,
            )
            .await
            .unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
}

async fn pin(kit: &Kit, tariff: &Tariff, squad: &ExternalSquad) {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query("UPDATE tariffs SET external_squad_uuid = $1 WHERE id = $2")
        .bind(squad.uuid)
        .bind(tariff.id.0)
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn renew(kit: &Kit, client_id: ClientId, tariff: &Tariff, subscription: &Subscription) {
    credit(&kit.services, client_id, 10_000).await;
    let order = buy_with_balance(
        &kit.services,
        client_id,
        cart(tariff, 30, Some(subscription)),
    )
    .await;
    let done = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
}

#[tokio::test]
async fn без_общей_remnawave_выдача_внешний_сквад_не_трогает() {
    let Some(kit) = kit().await else { return };
    kit.remna.set_external_squads(vec![external(1, "Панель А")]);
    let client_id = client(&kit.services, 7101).await;
    let tariff = standard(&kit.services).await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    assert_eq!(
        remna_user(&kit, &subscription).await.external_squad_uuid,
        None
    );
    assert!(!kit.remna.calls().iter().any(|c| c == "external_squads"));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn сквад_панели_получают_новые_и_продлённые_подписки() {
    let Some(kit) = kit().await else { return };
    let panel = external(1, "Панель А");
    let own = external(2, "Премиум А");
    kit.remna
        .set_external_squads(vec![panel.clone(), own.clone(), external(3, "Панель Б")]);
    share(&kit, Some(&panel)).await;
    let client_id = client(&kit.services, 7102).await;
    let basic = standard(&kit.services).await;
    let subscription = provision(&kit, client_id, &basic, 30).await;
    assert_eq!(
        remna_user(&kit, &subscription).await.external_squad_uuid,
        Some(panel.uuid)
    );
    set_user(&kit, &subscription, |user| user.external_squad_uuid = None).await;
    renew(&kit, client_id, &basic, &subscription).await;
    assert_eq!(
        remna_user(&kit, &subscription).await.external_squad_uuid,
        Some(panel.uuid)
    );

    let category = category(&kit.services, "Премиум").await;
    let premium = tariff(
        &kit.services,
        category,
        "Премиум",
        TrafficPolicy::UNLIMITED,
        vec![squad(1)],
    )
    .await;
    pin(&kit, &premium, &own).await;
    let other = client(&kit.services, 7103).await;
    let pinned = provision(&kit, other, &premium, 30).await;
    assert_eq!(
        remna_user(&kit, &pinned).await.external_squad_uuid,
        Some(own.uuid)
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_сквада_в_remnawave_выдача_ждёт_проверки() {
    let Some(kit) = kit().await else { return };
    let panel = external(1, "Панель А");
    kit.remna.set_external_squads(vec![panel.clone()]);
    share(&kit, Some(&panel)).await;
    kit.remna.set_external_squads(Vec::new());
    let client_id = client(&kit.services, 7104).await;
    let tariff = standard(&kit.services).await;
    credit(&kit.services, client_id, 10_000).await;
    let order = buy_with_balance(&kit.services, client_id, cart(&tariff, 30, None)).await;
    let outcome = kit.services.fulfillment().run(order.id).await.unwrap();
    match outcome {
        FulfillmentOutcome::Review { reason } => {
            assert!(reason.contains("внешнего сквада"), "{reason}")
        }
        other => panic!("{other:?}"),
    }
    assert!(kit.remna.users().is_empty());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn смена_сквада_тарифа_доходит_до_выданных_подписок_только_в_общем_режиме() {
    let Some(kit) = kit().await else { return };
    let panel = external(1, "Панель А");
    let own = external(2, "Премиум А");
    kit.remna
        .set_external_squads(vec![panel.clone(), own.clone()]);
    share(&kit, Some(&panel)).await;
    let client_id = client(&kit.services, 7105).await;
    let basic = standard(&kit.services).await;
    let subscription = provision(&kit, client_id, &basic, 30).await;
    let admin = kit.services.tariffs();

    pin(&kit, &basic, &own).await;
    let pinned = admin.get(basic.id).await.unwrap();
    let report = admin.apply_to_subscribers(&basic, &pinned).await.unwrap();
    assert!(report.external);
    assert_eq!((report.users, report.failed), (1, 0));
    assert_eq!(
        remna_user(&kit, &subscription).await.external_squad_uuid,
        Some(own.uuid)
    );

    share(&kit, None).await;
    pin(&kit, &basic, &panel).await;
    let back = admin.get(basic.id).await.unwrap();
    let report = admin.apply_to_subscribers(&pinned, &back).await.unwrap();
    assert!(!report.external);
    assert_eq!(report.users, 0);
    assert_eq!(
        remna_user(&kit, &subscription).await.external_squad_uuid,
        Some(own.uuid)
    );
    kit.db.cleanup().await;
}

fn input_of(tariff: &Tariff) -> crate::tariffs::TariffInput {
    crate::tariffs::TariffInput {
        category_id: tariff.category_id,
        name: tariff.name.clone(),
        description: tariff.description.clone(),
        on_sale: tariff.on_sale,
        sort: tariff.sort,
        devices: crate::tariffs::DevicesInput {
            included: tariff.devices.included,
            extra: tariff
                .devices
                .extra
                .as_ref()
                .map(|extra| crate::tariffs::ExtraDevicesInput {
                    max: extra.max,
                    monthly: extra.monthly,
                    monthly_stars: extra.monthly_stars,
                    offer_new: Some(extra.offer_new),
                }),
        },
        traffic: tariff.traffic,
        traffic_addon: tariff.traffic_addon.clone(),
        squads: tariff.squads.clone(),
        external_squad: tariff.external_squad,
        periods: tariff
            .periods
            .iter()
            .map(|p| crate::tariffs::PeriodInput {
                id: None,
                traffic_limit_bytes: None,
                days: p.days,
                prices: p.prices,
                stars: p.stars,
                sort: p.sort,
                active: p.active,
            })
            .collect(),
        device_discounts: tariff.device_discounts.clone(),
        renewal: None,
        texts: None,
    }
}

#[tokio::test]
async fn прежний_внешний_сквад_тарифа_не_мешает_сохранению_а_новый_сверяется() {
    let Some(kit) = kit().await else { return };
    let panel = external(1, "Панель А");
    let old = external(9, "Из прежней Remnawave");
    kit.remna.set_external_squads(vec![panel.clone()]);
    let basic = standard(&kit.services).await;
    pin(&kit, &basic, &old).await;
    let admin = kit.services.tariffs();
    let legacy = admin.get(basic.id).await.unwrap();
    let mut input = input_of(&legacy);
    input.name = "Стандарт 2".into();
    let saved = admin.update(basic.id, &input, AdminId(1)).await.unwrap();
    assert_eq!(saved.external_squad, Some(SquadId(old.uuid)));

    input.external_squad = Some(SquadId(Uuid::from_u128(0xbad)));
    let err = admin
        .update(basic.id, &input, AdminId(1))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("внешнего сквада"), "{err}");
    input.external_squad = Some(SquadId(panel.uuid));
    let saved = admin.update(basic.id, &input, AdminId(1)).await.unwrap();
    assert_eq!(saved.external_squad, Some(SquadId(panel.uuid)));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn пробный_период_с_пропавшим_сквадом_выдаётся_после_выбора_нового() {
    let Some(kit) = kit().await else { return };
    let panel = external(1, "Панель А");
    kit.remna.set_external_squads(vec![panel.clone()]);
    share(&kit, Some(&panel)).await;
    set_trial_variants(&kit, vec![trial_variant(1, "", true, 3, 1, &[77])]).await;
    let client_id = client(&kit.services, 7110).await;
    let order_id = kit
        .services
        .checkout()
        .start_trial(client_id, None)
        .await
        .unwrap();
    match kit.services.fulfillment().run(order_id).await.unwrap() {
        FulfillmentOutcome::Review { reason } => {
            assert!(reason.contains("Тарифы → Пробный период"), "{reason}")
        }
        other => panic!("{other:?}"),
    }
    assert!(kit.remna.users().is_empty());

    set_trial_variants(&kit, vec![trial_variant(1, "", true, 3, 1, &[2])]).await;
    let done = kit.services.fulfillment().run(order_id).await.unwrap();
    assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
    let order = order(&kit.services, order_id).await;
    assert_eq!(order.snapshot.as_ref().unwrap().squads, vec![squad(2)]);
    let subscription = subscription(&kit.services, &order).await;
    let user = remna_user(&kit, &subscription).await;
    assert_eq!(user.squad_ids(), vec![squad(2)]);
    assert_eq!(user.external_squad_uuid, Some(panel.uuid));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn у_вариантов_пробного_периода_новый_сквад_берётся_по_названию() {
    let Some(kit) = kit().await else { return };
    let variants = |europe: u128| {
        vec![
            trial_variant(1, "Азия", true, 3, 1, &[1]),
            trial_variant(2, "Европа", true, 3, 1, &[europe]),
        ]
    };
    set_trial_variants(&kit, variants(77)).await;
    let client_id = client(&kit.services, 7111).await;
    let order_id = kit
        .services
        .checkout()
        .start_trial(client_id, Some(2))
        .await
        .unwrap();
    let held = kit.services.fulfillment().run(order_id).await.unwrap();
    assert!(
        matches!(held, FulfillmentOutcome::Review { .. }),
        "{held:?}"
    );

    set_trial_variants(&kit, variants(3)).await;
    let done = kit.services.fulfillment().run(order_id).await.unwrap();
    assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
    let order = order(&kit.services, order_id).await;
    let subscription = subscription(&kit.services, &order).await;
    assert_eq!(
        remna_user(&kit, &subscription).await.squad_ids(),
        vec![squad(3)]
    );
    kit.db.cleanup().await;
}
