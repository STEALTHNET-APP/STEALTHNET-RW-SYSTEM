use super::*;
use crate::checkout::testkit::*;
use crate::checkout::{Channel, CheckoutRequest, CheckoutResult, ItemRequest, QuoteView};
use crate::client_tariff_blocks::{BLOCKED, BlockInput};
use crate::fulfillment::FulfillmentOutcome;
use crate::renewal_plans::plans;
use crate::{ServiceError, ServiceResult};
use chrono::Duration;
use sn_domain::DomainError;
use sn_domain::access::ClientChannel;
use sn_domain::ids::AdminId;
use sn_domain::module::ModuleId;
use sn_domain::plan::PlanKind;
use sn_domain::settings::{MultiSubscriptions, RenewalScope, keys};
use sn_domain::subscription::{AutoRenewState, SubscriptionStatus};
use sn_domain::tariff::TariffChannels;
use sn_modules::catalog::gifts::{GiftsModule, ITEM_GIFT};
use sn_modules::catalog::promo::{self, NewPromo, NewPromoValue, PromoModule};
use sn_payments::{PaymentRef, ProviderStatus, WebhookOutcome, WebhookReply};
use sn_store::NewSubscription;
use std::sync::Arc;

struct Shop {
    kit: Kit,
    admin: AdminId,
    old: Tariff,
    new: Tariff,
}

async fn shop(multi: bool, scope: RenewalScope) -> Option<Shop> {
    let kit = kit_with(vec![Arc::new(GiftsModule), Arc::new(PromoModule)]).await?;
    for module in [ModuleId::Gifts, ModuleId::Promo] {
        kit.services
            .modules()
            .set_enabled(kit.services.store(), module, true, None)
            .await
            .unwrap();
    }
    let admin = kit
        .services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap()
        .0;
    let place = category(&kit.services, "Основные").await;
    let make = |name: &'static str| {
        tariff(
            &kit.services,
            place,
            name,
            sn_domain::traffic::TrafficPolicy::UNLIMITED,
            vec![squad(1)],
        )
    };
    let old = make("Старт").await;
    let new = make("Базовый").await;
    let shop = Shop {
        kit,
        admin,
        old,
        new,
    };
    shop.rule(multi, scope).await;
    Some(shop)
}

impl Shop {
    fn services(&self) -> &Services {
        &self.kit.services
    }

    async fn rule(&self, multi: bool, scope: RenewalScope) {
        {
            let mut conn = self.services().store().conn().await.unwrap();
            conn.settings()
                .set_as(
                    keys::MULTI_SUBSCRIPTIONS,
                    &MultiSubscriptions::new(multi, scope),
                    None,
                )
                .await
                .unwrap();
        }
        self.services().reload().await.unwrap();
        self.services().set_remna(Some(self.kit.remna.clone()));
    }

    async fn sale(&self, on_sale: bool, when_hidden: Option<bool>) -> Tariff {
        self.services()
            .tariffs()
            .set_on_sale(self.old.id, on_sale, when_hidden, self.admin)
            .await
            .unwrap()
    }

    async fn renewal_only(&self) {
        let tariff = self.sale(false, Some(true)).await;
        assert!(tariff.renews_hidden());
    }

    async fn seen(&self, client: ClientId, channel: ClientChannel) -> Vec<(String, Vec<i64>)> {
        self.services()
            .checkout()
            .client_catalog(client, channel)
            .await
            .unwrap()
            .into_iter()
            .map(|o| (o.tariff.name, o.renews.iter().map(|id| id.0).collect()))
            .collect()
    }

    async fn quote(
        &self,
        client: ClientId,
        tariff: &Tariff,
        target: Option<&Subscription>,
    ) -> ServiceResult<QuoteView> {
        self.services()
            .checkout()
            .quote_in(client, &cart(tariff, 30, target), Channel::Cabinet)
            .await
    }

    async fn closed(&self, client: ClientId, target: Option<&Subscription>) {
        let refused = self.quote(client, &self.old, target).await;
        assert!(
            matches!(
                refused,
                Err(ServiceError::Domain(DomainError::TariffNotOnSale(_)))
            ),
            "{refused:?}"
        );
        let started = self
            .services()
            .checkout()
            .start(client, &self.bill(&self.old, target))
            .await;
        assert!(
            matches!(
                started,
                Err(ServiceError::Domain(DomainError::TariffNotOnSale(_)))
            ),
            "{started:?}"
        );
    }

    fn bill(&self, tariff: &Tariff, target: Option<&Subscription>) -> CheckoutRequest {
        CheckoutRequest {
            cart: cart(tariff, 30, target),
            provider: TEST_PAY.into(),
            method: None,
            channel: Channel::Cabinet,
            return_url: None,
        }
    }

    async fn reread(&self, subscription: &Subscription) -> Subscription {
        let mut conn = self.services().store().conn().await.unwrap();
        conn.subscriptions().get(subscription.id).await.unwrap()
    }

    async fn renew(&self, client: ClientId, tariff: &Tariff, held: &Subscription) -> Subscription {
        credit(self.services(), client, 10_000).await;
        let order = buy_with_balance(self.services(), client, cart(tariff, 30, Some(held))).await;
        let done = self.services().fulfillment().run(order.id).await.unwrap();
        assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
        self.reread(held).await
    }
}

fn only(name: &str) -> (String, Vec<i64>) {
    (name.into(), Vec::new())
}

#[tokio::test]
async fn свой_скрытый_тариф_продлевает_только_тот_у_кого_он_есть() {
    for multi in [false, true] {
        let Some(shop) = shop(multi, RenewalScope::Any).await else {
            return;
        };
        let alice = client(shop.services(), 8_201).await;
        let bob = client(shop.services(), 8_202).await;
        let held = provision(&shop.kit, alice, &shop.old, 30).await;

        shop.sale(false, None).await;
        assert_eq!(
            shop.seen(alice, ClientChannel::Cabinet).await,
            [only("Базовый")]
        );
        shop.closed(alice, Some(&held)).await;

        shop.renewal_only().await;
        for channel in [
            ClientChannel::Cabinet,
            ClientChannel::Miniapp,
            ClientChannel::Bot,
        ] {
            assert_eq!(
                shop.seen(alice, channel).await,
                [("Старт".into(), vec![held.id.0]), only("Базовый")]
            );
            assert_eq!(shop.seen(bob, channel).await, [only("Базовый")]);
        }
        let public = shop.services().checkout().public_catalog().await.unwrap();
        assert_eq!(public.len(), 1);
        assert_eq!(public[0].tariff.name, "Базовый");

        let quoted = shop.quote(alice, &shop.old, Some(&held)).await.unwrap();
        assert_eq!(quoted.kind, PlanKind::Renewal);
        assert_eq!(quoted.quote.total.minor, 299);
        assert_eq!(quoted.leaves_hidden, None);
        let renewed = shop.renew(alice, &shop.old, &held).await;
        assert_eq!(renewed.tariff_id, Some(shop.old.id));
        assert_eq!(
            renewed.mirror.expire_at.unwrap() - held.mirror.expire_at.unwrap(),
            Duration::days(30)
        );

        shop.closed(bob, None).await;
        assert!(matches!(
            shop.quote(bob, &shop.old, Some(&held)).await,
            Err(ServiceError::NotFound(_))
        ));
        if multi {
            shop.closed(alice, None).await;
            let second = provision(&shop.kit, alice, &shop.new, 30).await;
            shop.closed(alice, Some(&second)).await;
            shop.quote(alice, &shop.old, Some(&held)).await.unwrap();
        }
        shop.kit.db.cleanup().await;
    }
}

#[tokio::test]
async fn после_перехода_на_другой_тариф_вернуться_может_только_администратор() {
    let Some(shop) = shop(true, RenewalScope::Any).await else {
        return;
    };
    let alice = client(shop.services(), 8_211).await;
    let held = provision(&shop.kit, alice, &shop.old, 30).await;
    let calm = shop.quote(alice, &shop.new, Some(&held)).await.unwrap();
    assert_eq!(calm.leaves_hidden, None);
    shop.sale(false, None).await;
    let calm = shop.quote(alice, &shop.new, Some(&held)).await.unwrap();
    assert_eq!(calm.leaves_hidden, None);

    shop.renewal_only().await;
    let warned = shop.quote(alice, &shop.new, Some(&held)).await.unwrap();
    assert_eq!(warned.leaves_hidden.as_deref(), Some("Старт"));
    let fresh = shop.quote(alice, &shop.new, None).await.unwrap();
    assert_eq!(fresh.leaves_hidden, None);
    let pick = |target, tariff: &Tariff| choice(shop.services(), alice, target, tariff.id);
    assert_eq!(
        pick(Some(held.id), &shop.new).await.unwrap(),
        Some(Choice::Leaves("Старт".into()))
    );
    assert_eq!(
        pick(Some(held.id), &shop.old).await.unwrap(),
        Some(Choice::Stays)
    );
    assert_eq!(pick(None, &shop.new).await.unwrap(), None);

    let moved = shop.renew(alice, &shop.new, &held).await;
    assert_eq!(moved.tariff_id, Some(shop.new.id));
    assert_eq!(
        shop.seen(alice, ClientChannel::Cabinet).await,
        [only("Базовый")]
    );
    shop.closed(alice, Some(&moved)).await;

    let granted = shop
        .services()
        .clients()
        .grant(
            alice,
            &serde_json::from_value(serde_json::json!({
                "tariff_id": shop.old.id, "days": 30, "subscription_id": held.id
            }))
            .unwrap(),
            crate::Actor::Admin(shop.admin),
        )
        .await
        .unwrap();
    let order = order_by_public_id(shop.services(), granted.order_id).await;
    shop.services().fulfillment().run(order.id).await.unwrap();
    let back = shop.reread(&held).await;
    assert_eq!(back.tariff_id, Some(shop.old.id));
    shop.quote(alice, &shop.old, Some(&back)).await.unwrap();
    shop.kit.db.cleanup().await;
}

#[tokio::test]
async fn пробная_закрытая_и_давно_закончившаяся_подписка_не_дают_права() {
    let Some(shop) = shop(true, RenewalScope::Any).await else {
        return;
    };
    shop.renewal_only().await;
    let trier = client(shop.services(), 8_221).await;
    let trial = {
        let mut conn = shop.services().store().conn().await.unwrap();
        conn.subscriptions()
            .create(&NewSubscription {
                client_id: trier,
                tariff_id: Some(shop.old.id),
                kind: SubscriptionKind::Trial,
                extra_devices: 0,
                autorenew: AutoRenewState::default(),
            })
            .await
            .unwrap()
    };
    shop.closed(trier, Some(&trial)).await;
    shop.closed(trier, None).await;
    assert_eq!(
        shop.seen(trier, ClientChannel::Cabinet).await,
        [only("Базовый")]
    );

    shop.sale(true, None).await;
    let alice = client(shop.services(), 8_222).await;
    let held = provision(&shop.kit, alice, &shop.old, 30).await;
    shop.renewal_only().await;
    let ended = |days| {
        expire_in(
            &shop.kit,
            &held,
            moment(-Duration::days(days)),
            SubscriptionStatus::Expired,
        )
    };
    let fresh = ended(89).await;
    assert_eq!(shop.seen(alice, ClientChannel::Cabinet).await.len(), 2);
    shop.quote(alice, &shop.old, Some(&fresh)).await.unwrap();
    let late = ended(91).await;
    assert_eq!(
        shop.seen(alice, ClientChannel::Cabinet).await,
        [only("Базовый")]
    );
    shop.closed(alice, Some(&late)).await;
    assert_eq!(
        shop.quote(alice, &shop.new, Some(&late))
            .await
            .unwrap()
            .leaves_hidden,
        None
    );

    let near = ended(1).await;
    sqlx::query("UPDATE subscriptions SET ended_at = now() WHERE id = $1")
        .bind(near.id.0)
        .execute(shop.services().store().pool())
        .await
        .unwrap();
    assert_eq!(
        shop.seen(alice, ClientChannel::Cabinet).await,
        [only("Базовый")]
    );
    shop.closed(alice, Some(&near)).await;
    shop.kit.db.cleanup().await;
}

#[tokio::test]
async fn снятый_срок_закрытый_клиенту_тариф_и_каналы_действуют_как_обычно() {
    let Some(shop) = shop(true, RenewalScope::Any).await else {
        return;
    };
    let alice = client(shop.services(), 8_231).await;
    let held = provision(&shop.kit, alice, &shop.old, 30).await;
    shop.renewal_only().await;
    {
        let mut conn = shop.services().store().conn().await.unwrap();
        conn.tariffs()
            .set_channels(
                shop.old.id,
                TariffChannels {
                    bot: false,
                    ..TariffChannels::default()
                },
            )
            .await
            .unwrap();
    }
    assert_eq!(
        shop.seen(alice, ClientChannel::Bot).await,
        [only("Базовый")]
    );
    assert_eq!(shop.seen(alice, ClientChannel::Cabinet).await.len(), 2);

    let quarter = shop.old.periods.iter().find(|p| p.days == 90).unwrap().id;
    sqlx::query("UPDATE tariff_periods SET active = false WHERE id = $1")
        .bind(quarter.0)
        .execute(shop.services().store().pool())
        .await
        .unwrap();
    let removed = shop
        .services()
        .checkout()
        .quote_in(alice, &cart(&shop.old, 90, Some(&held)), Channel::Cabinet)
        .await;
    assert!(
        matches!(
            removed,
            Err(ServiceError::Domain(DomainError::PeriodInactive(_)))
        ),
        "{removed:?}"
    );

    sqlx::query("UPDATE tariff_categories SET visible = false")
        .execute(shop.services().store().pool())
        .await
        .unwrap();
    assert_eq!(
        shop.seen(alice, ClientChannel::Cabinet).await,
        [("Старт".to_string(), vec![held.id.0])]
    );

    shop.services()
        .client_tariff_blocks()
        .put(
            alice,
            &BlockInput {
                tariff_ids: vec![shop.old.id],
                reason: None,
            },
            shop.admin,
        )
        .await
        .unwrap();
    let blocked = shop.quote(alice, &shop.old, Some(&held)).await.unwrap_err();
    assert_eq!(blocked.code(), BLOCKED);
    shop.kit.db.cleanup().await;
}

#[tokio::test]
async fn правило_продления_не_отдаёт_скрытый_тариф_другим_подпискам() {
    let Some(shop) = shop(true, RenewalScope::Own).await else {
        return;
    };
    let alice = client(shop.services(), 8_241).await;
    let held = provision(&shop.kit, alice, &shop.old, 30).await;
    let other = provision(&shop.kit, alice, &shop.new, 30).await;
    shop.renewal_only().await;
    for (scope, own, rest) in [
        (RenewalScope::Own, vec![shop.old.id], vec![shop.new.id]),
        (
            RenewalScope::Category,
            vec![shop.old.id, shop.new.id],
            vec![shop.new.id],
        ),
    ] {
        shop.rule(true, scope).await;
        let offers = shop
            .services()
            .checkout()
            .catalog_in(Some(ClientChannel::Cabinet), Some(alice))
            .await
            .unwrap();
        let plans = plans(shop.services(), alice, &offers)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(plans.subscriptions[&held.id], own, "{scope:?}");
        assert_eq!(plans.subscriptions[&other.id], rest, "{scope:?}");
        assert_eq!(plans.fresh, [shop.new.id], "{scope:?}");
        assert_eq!(plans.keep(None, offers.clone()).len(), 1);
        assert_eq!(keep(shop.services(), None, offers.clone()).len(), 1);
        assert_eq!(
            keep(shop.services(), Some(other.id), offers.clone()).len(),
            1
        );
        assert_eq!(keep(shop.services(), Some(held.id), offers).len(), 2);
        shop.quote(alice, &shop.old, Some(&held)).await.unwrap();
        shop.quote(alice, &shop.old, Some(&other))
            .await
            .unwrap_err();
    }
    shop.kit.db.cleanup().await;
}

#[tokio::test]
async fn подарок_и_промокод_не_открывают_скрытый_тариф() {
    let Some(shop) = shop(true, RenewalScope::Any).await else {
        return;
    };
    let alice = client(shop.services(), 8_251).await;
    let bob = client(shop.services(), 8_252).await;
    let held = provision(&shop.kit, alice, &shop.old, 30).await;
    shop.renewal_only().await;
    let month = shop.old.periods.iter().find(|p| p.days == 30).unwrap().id;
    let gift = ItemRequest {
        module: ModuleId::Gifts,
        kind: ITEM_GIFT.into(),
        payload: serde_json::json!({ "tariff_id": shop.old.id, "period_id": month }),
        subscription_id: None,
        promo_code: None,
    };
    for client in [alice, bob] {
        assert!(
            shop.services()
                .checkout()
                .quote_item(client, &gift)
                .await
                .is_err()
        );
    }
    promo::create(
        &shop.services().module_context(),
        &NewPromo {
            code: "SECRET50".into(),
            value: NewPromoValue::Percent { percent: 50 },
            max_uses: None,
            per_client: 1,
            valid_from: None,
            valid_until: None,
            first_purchase_only: false,
            tariff_ids: vec![shop.old.id],
            note: None,
            first_tariff_id: None,
            scope: Default::default(),
            others_only: false,
        },
        None,
    )
    .await
    .unwrap();
    let coded = |target: Option<&Subscription>| {
        let mut cart = cart(&shop.old, 30, target);
        cart.promo_code = Some("SECRET50".into());
        cart
    };
    let checkout = shop.services().checkout();
    assert!(
        checkout
            .quote_in(bob, &coded(None), Channel::Cabinet)
            .await
            .is_err()
    );
    let cheaper = checkout
        .quote_in(alice, &coded(Some(&held)), Channel::Cabinet)
        .await
        .unwrap();
    assert_eq!(cheaper.quote.total.minor, 149);
    shop.kit.db.cleanup().await;
}

#[tokio::test]
async fn выставленный_счёт_оплачивается_и_после_скрытия_тарифа() {
    let Some(shop) = shop(true, RenewalScope::Any).await else {
        return;
    };
    let bob = client(shop.services(), 8_261).await;
    let CheckoutResult::Redirect {
        payment_id,
        order_id,
        ..
    } = shop
        .services()
        .checkout()
        .start(bob, &shop.bill(&shop.old, None))
        .await
        .unwrap()
    else {
        panic!("ожидалась ссылка на оплату");
    };
    shop.renewal_only().await;
    let found = {
        let mut conn = shop.services().store().conn().await.unwrap();
        conn.payments().by_public_id(payment_id).await.unwrap()
    };
    shop.services()
        .inbox()
        .apply_outcome(
            TEST_PAY,
            &WebhookOutcome {
                event_key: format!("paid:{}", found.id),
                payment: Some(PaymentRef::Payment(found.id)),
                provider_txid: found.provider_txid.clone(),
                status: ProviderStatus::Paid,
                amount: Some(found.amount),
                saved_method: None,
                reply: WebhookReply::ok(),
                signal: None,
            },
        )
        .await
        .unwrap();
    let paid = order_by_public_id(shop.services(), order_id).await;
    let done = shop.services().fulfillment().run(paid.id).await.unwrap();
    assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
    let paid = order(shop.services(), paid.id).await;
    let issued = subscription(shop.services(), &paid).await;
    assert_eq!(issued.tariff_id, Some(shop.old.id));
    assert!(!paid.snapshot.unwrap().renewal.when_hidden);
    shop.quote(bob, &shop.old, Some(&issued)).await.unwrap();
    shop.kit.db.cleanup().await;
}

#[tokio::test]
async fn прежний_переключатель_продажи_работает_по_старому() {
    let Some(shop) = shop(false, RenewalScope::Any).await else {
        return;
    };
    let hidden = shop.sale(false, None).await;
    assert!(!hidden.on_sale && !hidden.renews_hidden());
    shop.renewal_only().await;
    assert!(shop.sale(false, None).await.renews_hidden());
    let open = shop.sale(true, Some(true)).await;
    assert!(open.on_sale && open.renewal.is_default());
    assert!(!shop.sale(false, None).await.renews_hidden());
    assert!(!shop.sale(false, Some(false)).await.renews_hidden());
    shop.kit.db.cleanup().await;
}
