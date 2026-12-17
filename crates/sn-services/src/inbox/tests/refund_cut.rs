use super::actions::{Bought, action, buy, clocked_kit, confirm, subscription_audit};
use super::*;
use crate::FixedClock;
use crate::autorenew::AutoRenewReport;
use chrono::Duration as Span;
use sn_domain::subscription::{Subscription, SubscriptionStatus};
use sn_remnawave::UserStatus;
use sn_remnawave::fake::Fault;
use sn_store::RefundActionStatus;

const CUT: RefundSubscriptionAction = RefundSubscriptionAction::Cut;
const KEEP: RefundSubscriptionAction = RefundSubscriptionAction::Keep;
const DISABLE: RefundSubscriptionAction = RefundSubscriptionAction::Disable;

struct Shop {
    kit: Kit,
    clock: Arc<FixedClock>,
    kassa: Arc<Kassa>,
    admin: AdminId,
    tariff: Tariff,
}

async fn shop() -> Option<Shop> {
    let kassa = Arc::new(Kassa::default());
    let (kit, clock) = clocked_kit(kassa.clone()).await?;
    kit.remna.refuse_past_expiry();
    let admin = admin(&kit).await;
    let tariff = standard(&kit.services).await;
    Some(Shop {
        kit,
        clock,
        kassa,
        admin,
        tariff,
    })
}

impl Shop {
    async fn bought(&self, telegram: i64, days: u32, left: Span) -> Bought {
        let client_id = client(&self.kit.services, telegram).await;
        let mut bought = buy(&self.kit, client_id, &self.tariff, days, None).await;
        bought.subscription = self.until(&bought, Utc::now() + left).await;
        self.clock.set(Utc::now());
        bought
    }

    async fn until(&self, bought: &Bought, at: DateTime<Utc>) -> Subscription {
        let status = if at > Utc::now() {
            SubscriptionStatus::Active
        } else {
            SubscriptionStatus::Expired
        };
        let at = DateTime::from_timestamp(at.timestamp(), 0).unwrap();
        expire_in(&self.kit, &bought.subscription, at, status).await
    }

    async fn refund(
        &self,
        bought: &Bought,
        action: RefundSubscriptionAction,
        stop: Option<bool>,
    ) -> RefundResult {
        let command = RefundCommand {
            stop_autorenew: stop,
            ..refund_command(None, action, Some("Не нужен"))
        };
        self.kit
            .services
            .inbox()
            .refund(bought.payment.id, &command, self.admin)
            .await
            .unwrap()
    }

    fn at_once(&self) {
        *self.kassa.refund_completed.lock().unwrap() = true;
    }

    async fn expire_at(&self, bought: &Bought) -> DateTime<Utc> {
        remna_user(&self.kit, &bought.subscription).await.expire_at
    }

    async fn stored(&self, bought: &Bought) -> Subscription {
        let mut conn = self.kit.services.store().conn().await.unwrap();
        conn.subscriptions()
            .get(bought.subscription.id)
            .await
            .unwrap()
    }

    async fn retry(&self) -> RefundPollReport {
        self.kit.services.inbox().poll_refunds(10).await.unwrap()
    }

    async fn renewed(&self, after: Span) -> AutoRenewReport {
        self.kit
            .services
            .autorenew()
            .run_due(Utc::now() + after)
            .await
            .unwrap()
    }

    async fn grace(&self, days: u32) {
        let mut settings = self.kit.services.settings().autorenew;
        settings.grace_days = days;
        {
            let mut conn = self.kit.services.store().conn().await.unwrap();
            conn.settings()
                .set(
                    keys::AUTORENEW,
                    &serde_json::to_value(settings).unwrap(),
                    None,
                )
                .await
                .unwrap();
        }
        self.kit.services.reload().await.unwrap();
        self.kit.services.set_remna(Some(self.kit.remna.clone()));
    }

    async fn credit(&self, client_id: ClientId, minor: i64) {
        credit(&self.kit.services, client_id, minor).await;
    }

    async fn balance(&self, client_id: ClientId) -> i64 {
        balance(&self.kit.services, client_id).await
    }

    async fn stops(&self, bought: &Bought) -> Vec<serde_json::Value> {
        let mut conn = self.kit.services.store().conn().await.unwrap();
        conn.audit()
            .for_entity("subscription", bought.subscription.id.0, 50)
            .await
            .unwrap()
            .into_iter()
            .filter(|r| r.action == "subscription.autorenew_stopped")
            .map(|r| r.details)
            .collect()
    }

    async fn done(self) {
        self.kit.db.cleanup().await;
    }
}

fn ends_in_a_minute(at: DateTime<Utc>) -> bool {
    let left = at - Utc::now();
    left > Span::seconds(20) && left <= Span::seconds(61)
}

#[tokio::test]
async fn снятие_дней_до_конца_заканчивает_подписку_за_минуту() {
    let Some(shop) = shop().await else { return };
    shop.at_once();
    let bought = shop.bought(7_701, 30, Span::days(27)).await;
    let refunded = shop.refund(&bought, CUT, None).await;
    assert!(!refunded.pending);
    assert_eq!(refunded.subscription_error, None);
    let at = shop.expire_at(&bought).await;
    assert!(ends_in_a_minute(at), "{at}");
    assert_eq!(shop.stored(&bought).await.mirror.expire_at, Some(at));
    assert_eq!(
        subscription_audit(&shop.kit, &bought.subscription).await,
        vec!["subscription.refund_action".to_string()]
    );
    shop.done().await;
}

#[tokio::test]
async fn снятие_дней_до_конца_после_ответа_кассы() {
    let Some(shop) = shop().await else { return };
    let bought = shop.bought(7_702, 30, Span::days(27)).await;
    assert!(shop.refund(&bought, CUT, None).await.pending);
    confirm(&shop.kit, &bought, "kr-1").await;
    let state = action(&shop.kit, &bought).await;
    assert_eq!(state.status, RefundActionStatus::Done, "{state:?}");
    assert!(ends_in_a_minute(shop.expire_at(&bought).await));
    shop.done().await;
}

#[tokio::test]
async fn снятие_дней_не_удлиняет_подписку_которой_осталось_меньше_минуты() {
    let Some(shop) = shop().await else { return };
    shop.at_once();
    for (n, left) in [(0, Span::seconds(30)), (1, Span::hours(-2))] {
        let bought = shop.bought(7_703 + n, 30, left).await;
        let before = shop.expire_at(&bought).await;
        let updates = shop.kit.remna.calls_of("update_user").len();
        let refunded = shop.refund(&bought, CUT, None).await;
        assert_eq!(refunded.subscription_error, None);
        assert_eq!(shop.expire_at(&bought).await, before);
        assert_eq!(shop.kit.remna.calls_of("update_user").len(), updates);
    }
    shop.done().await;
}

#[tokio::test]
async fn повтор_через_минуту_час_и_сутки_рассчитывает_срок_заново() {
    let Some(shop) = shop().await else { return };
    let gaps = [Span::seconds(62), Span::hours(1), Span::days(1)];
    for (n, gap) in gaps.into_iter().enumerate() {
        let bought = shop
            .bought(7_710 + i64::try_from(n).unwrap(), 30, Span::days(20))
            .await;
        let before = shop.expire_at(&bought).await;
        shop.clock.set(Utc::now() - gap);
        assert!(shop.refund(&bought, CUT, None).await.pending);
        shop.kit.remna.fail_on("update_user", Fault::Unavailable);
        confirm(&shop.kit, &bought, &format!("kr-{}", n + 1)).await;
        let waiting = action(&shop.kit, &bought).await;
        assert_eq!(waiting.status, RefundActionStatus::Pending, "{gap}");
        assert!(waiting.target_expire_at.unwrap() <= Utc::now(), "{gap}");
        assert_eq!(shop.expire_at(&bought).await, before);
        shop.clock.set(Utc::now());
        let report = shop.retry().await;
        assert_eq!(report.actions_done, 1, "{gap}: {report:?}");
        let at = shop.expire_at(&bought).await;
        assert!(ends_in_a_minute(at), "{gap}: {at}");
        let done = action(&shop.kit, &bought).await;
        assert_eq!(done.status, RefundActionStatus::Done);
        assert_eq!(done.target_expire_at, Some(at));
        assert_eq!(done.base_expire_at, waiting.base_expire_at);
    }
    shop.done().await;
}

#[tokio::test]
async fn потерянный_ответ_при_снятии_дней_не_меняет_срок_второй_раз() {
    let Some(shop) = shop().await else { return };
    let bought = shop.bought(7_720, 30, Span::days(20)).await;
    shop.clock.set(Utc::now() - Span::hours(2));
    assert!(shop.refund(&bought, CUT, None).await.pending);
    shop.kit.remna.fail_on("update_user", Fault::Unavailable);
    confirm(&shop.kit, &bought, "kr-1").await;
    let planned = action(&shop.kit, &bought).await.target_expire_at.unwrap();
    shop.until(&bought, planned).await;
    let updates = shop.kit.remna.calls_of("update_user").len();
    shop.clock.set(Utc::now());
    assert_eq!(shop.retry().await.actions_done, 1);
    assert_eq!(shop.kit.remna.calls_of("update_user").len(), updates);
    assert_eq!(shop.expire_at(&bought).await, planned);
    assert_eq!(
        action(&shop.kit, &bought).await.status,
        RefundActionStatus::Done
    );
    shop.done().await;
}

#[tokio::test]
async fn потерянный_ответ_при_немедленном_возврате_не_считается_ошибкой() {
    let Some(shop) = shop().await else { return };
    shop.at_once();
    let bought = shop.bought(7_721, 30, Span::days(20)).await;
    shop.kit
        .remna
        .fail_on("update_user", Fault::TimeoutAfterApply);
    let refunded = shop.refund(&bought, CUT, None).await;
    assert_eq!(refunded.subscription_error, None);
    let at = shop.expire_at(&bought).await;
    assert!(ends_in_a_minute(at), "{at}");
    assert_eq!(shop.stored(&bought).await.mirror.expire_at, Some(at));
    shop.done().await;
}

async fn old_plan(shop: &Shop, bought: &Bought, status: &str) {
    let mut conn = shop.kit.services.store().conn().await.unwrap();
    let next = (status == "pending").then(Utc::now);
    sqlx::query(
        "UPDATE provider_refunds SET action_status = $2, action_next_at = $3, action_attempts = 4, \
         action_base_expire_at = $4, action_target_expire_at = $5, action_error = 'expireAt' \
         WHERE payment_id = $1",
    )
    .bind(bought.payment.id.0)
    .bind(status)
    .bind(next)
    .bind(bought.subscription.mirror.expire_at)
    .bind(Utc::now() - Span::days(2))
    .execute(conn.conn())
    .await
    .unwrap();
}

#[tokio::test]
async fn заявка_застрявшая_до_обновления_доделывается_а_ручная_ждёт_решения() {
    let Some(shop) = shop().await else { return };
    let mut waiting = Vec::new();
    for (n, status) in [(0, "pending"), (1, "failed")] {
        let bought = shop.bought(7_730 + n, 30, Span::days(20)).await;
        assert!(shop.refund(&bought, CUT, None).await.pending);
        shop.kit.remna.fail_on("update_user", Fault::Unavailable);
        confirm(&shop.kit, &bought, &format!("kr-{}", n + 1)).await;
        old_plan(&shop, &bought, status).await;
        waiting.push(bought);
    }
    shop.clock.set(Utc::now() + Span::seconds(1));
    let before = shop.expire_at(&waiting[1]).await;
    let report = shop.retry().await;
    assert_eq!((report.actions_done, report.actions_failed), (1, 0));
    assert!(ends_in_a_minute(
        shop.expire_at(&waiting[0]).await - Span::seconds(1)
    ));
    assert_eq!(shop.expire_at(&waiting[1]).await, before);
    let manual = action(&shop.kit, &waiting[1]).await;
    assert_eq!(manual.status, RefundActionStatus::Failed);
    let request = provider_refunds(&shop.kit, waiting[1].payment.id).await[0].id;
    let inbox = shop.kit.services.inbox();
    assert_eq!(
        inbox
            .retry_refund_action(request, shop.admin)
            .await
            .unwrap(),
        RefundActionOutcome::Done
    );
    shop.done().await;
}

async fn charged_again(shop: &Shop, bought: &Bought) -> Vec<bool> {
    let client_id = bought.payment.client_id;
    let mut out = Vec::new();
    for hours in [1, 25] {
        let before = shop.balance(client_id).await;
        shop.renewed(Span::hours(hours)).await;
        out.push(shop.balance(client_id).await < before);
    }
    out
}

#[tokio::test]
async fn после_возврата_с_галочкой_автопродление_не_списывает() {
    let Some(shop) = shop().await else { return };
    shop.at_once();
    for (n, action) in [(0, CUT), (1, KEEP), (2, DISABLE)] {
        let bought = shop.bought(7_740 + n, 30, Span::hours(20)).await;
        shop.credit(bought.payment.client_id, 10_000).await;
        assert!(shop.stored(&bought).await.autorenew.enabled);
        let refunded = shop.refund(&bought, action, Some(true)).await;
        assert_eq!(refunded.subscription_error, None);
        let state = shop.stored(&bought).await.autorenew;
        assert!(!state.enabled, "{action:?}");
        assert_eq!(state.period_id, bought.subscription.autorenew.period_id);
        assert_eq!(charged_again(&shop, &bought).await, [false, false]);
        let stops = shop.stops(&bought).await;
        assert_eq!(stops.len(), 1, "{stops:?}");
        assert_eq!(stops[0]["reason"], "refund");
        assert_eq!(
            stops[0]["client_id"],
            serde_json::json!(bought.payment.client_id)
        );
    }
    shop.done().await;
}

#[tokio::test]
async fn после_возврата_без_галочки_автопродление_работает_как_раньше() {
    let Some(shop) = shop().await else { return };
    shop.at_once();
    for (n, stop) in [(0, None), (1, Some(false))] {
        let bought = shop.bought(7_750 + n, 30, Span::hours(20)).await;
        shop.credit(bought.payment.client_id, 10_000).await;
        assert_eq!(
            shop.refund(&bought, CUT, stop).await.subscription_error,
            None
        );
        assert!(shop.stored(&bought).await.autorenew.enabled);
        assert!(charged_again(&shop, &bought).await[0]);
        assert!(shop.stops(&bought).await.is_empty());
    }
    shop.done().await;
}

#[tokio::test]
async fn отключённая_возвратом_подписка_не_списывает_и_без_галочки() {
    let Some(shop) = shop().await else { return };
    shop.at_once();
    let bought = shop.bought(7_755, 30, Span::hours(20)).await;
    shop.credit(bought.payment.client_id, 10_000).await;
    shop.refund(&bought, DISABLE, None).await;
    assert_eq!(
        remna_user(&shop.kit, &bought.subscription).await.status,
        UserStatus::Disabled
    );
    assert!(shop.stored(&bought).await.autorenew.enabled);
    assert_eq!(charged_again(&shop, &bought).await, [false, false]);
    shop.done().await;
}

#[tokio::test]
async fn выбор_про_автопродление_ждёт_подтверждения_кассы() {
    let Some(shop) = shop().await else { return };
    for (n, action) in [(0, CUT), (1, KEEP), (2, DISABLE)] {
        let bought = shop.bought(7_760 + n, 30, Span::days(20)).await;
        assert!(shop.refund(&bought, action, Some(true)).await.pending);
        let stored = provider_refunds(&shop.kit, bought.payment.id).await;
        assert_eq!(stored[0].stop_autorenew, Some(true));
        assert!(shop.stored(&bought).await.autorenew.enabled);
        shop.kit.remna.fail_on("update_user", Fault::Unavailable);
        confirm(&shop.kit, &bought, &format!("kr-{}", n + 1)).await;
        assert!(
            !shop.stored(&bought).await.autorenew.enabled,
            "{action:?}: сбой Remnawave не оставляет автопродление включённым"
        );
        assert_eq!(shop.stops(&bought).await.len(), 1);
    }
    let silent = shop.bought(7_765, 30, Span::days(20)).await;
    assert!(shop.refund(&silent, KEEP, None).await.pending);
    assert_eq!(
        provider_refunds(&shop.kit, silent.payment.id).await[0].stop_autorenew,
        None
    );
    confirm(&shop.kit, &silent, "kr-4").await;
    assert!(shop.stored(&silent).await.autorenew.enabled);
    shop.done().await;
}

#[tokio::test]
async fn отклонённый_кассой_возврат_не_трогает_автопродление() {
    let Some(shop) = shop().await else { return };
    let bought = shop.bought(7_766, 30, Span::days(20)).await;
    shop.refund(&bought, CUT, Some(true)).await;
    let declined = WebhookOutcome {
        event_key: "refund:kr-1".into(),
        ..outcome(&bought.payment, ProviderStatus::RefundDeclined)
    };
    shop.kit
        .services
        .inbox()
        .apply_outcome(KASSA, &declined)
        .await
        .unwrap();
    assert!(shop.stored(&bought).await.autorenew.enabled);
    assert!(shop.stops(&bought).await.is_empty());
    shop.done().await;
}

#[tokio::test]
async fn окно_возврата_знает_включено_ли_автопродление() {
    let Some(shop) = shop().await else { return };
    let bought = shop.bought(7_767, 30, Span::days(20)).await;
    let inbox = shop.kit.services.inbox();
    let options = inbox.refund_options(bought.payment.id).await.unwrap();
    assert!(options.autorenew);
    assert_eq!(options.renewal, None);
    let ops = shop.kit.services.subscriptions();
    ops.set_autorenew(
        bought.subscription.id,
        false,
        None,
        crate::Actor::Admin(shop.admin),
    )
    .await
    .unwrap();
    let options = inbox.refund_options(bought.payment.id).await.unwrap();
    assert!(!options.autorenew);
    shop.refund(&bought, KEEP, Some(true)).await;
    confirm(&shop.kit, &bought, "kr-1").await;
    assert!(shop.stops(&bought).await.is_empty());
    shop.done().await;
}

#[tokio::test]
async fn договор_платёжки_возврат_не_отменяет_и_окно_об_этом_говорит() {
    let Some(shop) = shop().await else { return };
    shop.at_once();
    let bought = shop.bought(7_768, 30, Span::days(20)).await;
    {
        let mut conn = shop.kit.services.store().conn().await.unwrap();
        sqlx::query(
            "INSERT INTO provider_subscriptions (provider, external_id, client_id, subscription_id, first_payment_id, days, \
             offer_id, periodicity, every_text, name, amount_minor, currency, email, status) \
             VALUES ($1, 'c-1', $2, $3, $4, 30, '', 'MONTHLY', 'каждый месяц', 'Стандарт', 699, 'USD', \
             'buyer@example.com', 'active')",
        )
        .bind(KASSA)
        .bind(bought.payment.client_id.0)
        .bind(bought.subscription.id.0)
        .bind(bought.payment.id.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let inbox = shop.kit.services.inbox();
    let options = inbox.refund_options(bought.payment.id).await.unwrap();
    assert!(!options.autorenew);
    assert_eq!(
        options.renewal.as_deref(),
        Some("Касса с подтверждением возвратов")
    );
    {
        let mut conn = shop.kit.services.store().conn().await.unwrap();
        sqlx::query("UPDATE provider_subscriptions SET status = 'cancelling'")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let options = inbox.refund_options(bought.payment.id).await.unwrap();
    assert_eq!((options.autorenew, options.renewal), (false, None));
    shop.refund(&bought, KEEP, Some(true)).await;
    assert!(shop.stored(&bought).await.autorenew.enabled);
    assert!(shop.stops(&bought).await.is_empty());
    shop.done().await;
}

#[tokio::test]
async fn обрезанной_до_конца_подписке_отсрочка_не_выдаётся() {
    let Some(shop) = shop().await else { return };
    shop.at_once();
    shop.grace(3).await;
    for (n, left) in [(0, Span::days(20)), (1, Span::minutes(-10))] {
        let bought = shop.bought(7_770 + n, 30, left).await;
        shop.refund(&bought, CUT, Some(true)).await;
        let at = shop.expire_at(&bought).await;
        for hours in [1, 6] {
            assert_eq!(shop.renewed(Span::hours(hours)).await.graced, 0, "{left}");
        }
        assert_eq!(shop.expire_at(&bought).await, at);
    }
    let pending = shop.bought(7_772, 30, Span::days(20)).await;
    *shop.kassa.refund_completed.lock().unwrap() = false;
    shop.refund(&pending, CUT, Some(true)).await;
    confirm(&shop.kit, &pending, "kr-1").await;
    let at = shop.expire_at(&pending).await;
    assert!(ends_in_a_minute(at));
    assert_eq!(shop.renewed(Span::hours(1)).await.graced, 0);
    assert_eq!(shop.expire_at(&pending).await, at);
    shop.done().await;
}

#[tokio::test]
async fn убранным_админом_дням_отсрочка_не_возвращает_доступ() {
    let Some(shop) = shop().await else { return };
    shop.grace(3).await;
    let ops = shop.kit.services.subscriptions();
    let actor = crate::Actor::Admin(shop.admin);
    let removed = shop.bought(7_774, 30, Span::days(5)).await;
    ops.remove_days(removed.subscription.id, 30, actor)
        .await
        .unwrap();
    let undone = shop.bought(7_775, 30, Span::days(-2)).await;
    ops.add_days(undone.subscription.id, 7, actor)
        .await
        .unwrap();
    ops.undo_add_days(undone.subscription.id, 1, actor)
        .await
        .unwrap();
    let part = shop.bought(7_776, 30, Span::days(5)).await;
    ops.remove_days(part.subscription.id, 4, actor)
        .await
        .unwrap();
    assert_eq!(shop.renewed(Span::hours(1)).await.graced, 0);
    for bought in [&removed, &undone] {
        assert!(ends_in_a_minute(shop.expire_at(bought).await));
    }
    shop.until(&part, Utc::now() - Span::minutes(5)).await;
    assert_eq!(shop.renewed(Span::zero()).await.graced, 1);
    shop.done().await;
}

#[tokio::test]
async fn отсрочка_остаётся_если_после_возврата_дни_ещё_есть() {
    let Some(shop) = shop().await else { return };
    shop.at_once();
    shop.grace(3).await;
    let bought = shop.bought(7_773, 30, Span::days(32)).await;
    shop.refund(&bought, CUT, Some(true)).await;
    let left = shop.expire_at(&bought).await - Utc::now();
    assert!(left > Span::days(1) && left < Span::days(3), "{left}");
    shop.until(&bought, Utc::now() - Span::minutes(5)).await;
    assert_eq!(shop.renewed(Span::zero()).await.graced, 1);
    shop.done().await;
}

async fn save_card(shop: &Shop, client_id: ClientId) {
    let sealed = shop
        .kit
        .services
        .secrets()
        .unwrap()
        .seal_str(&saved_method_context(client_id, KASSA), "pm-1")
        .unwrap();
    let mut conn = shop.kit.services.store().conn().await.unwrap();
    conn.saved_methods()
        .save(client_id, KASSA, &sealed, Some("Visa •• 4242"))
        .await
        .unwrap();
}

fn disputed(payment: &Payment, key: &str, status: ProviderStatus) -> WebhookOutcome {
    WebhookOutcome {
        event_key: key.into(),
        signal: Some(OutcomeSignal::Notice {
            notice: ProviderNotice::new(
                NoticeKind::Chargeback,
                "Покупатель оспорил оплату в банке",
            ),
        }),
        ..outcome(payment, status)
    }
}

#[tokio::test]
async fn после_чарджбэка_карта_больше_не_списывается() {
    let Some(shop) = shop().await else { return };
    *shop.kassa.charges_cards.lock().unwrap() = true;
    let bought = shop.bought(7_780, 30, Span::hours(20)).await;
    let neighbour = shop.bought(7_781, 30, Span::hours(20)).await;
    for bought in [&bought, &neighbour] {
        save_card(&shop, bought.payment.client_id).await;
    }
    for _ in 0..2 {
        shop.kit
            .services
            .inbox()
            .apply_outcome(
                KASSA,
                &disputed(&bought.payment, "cb-1", ProviderStatus::Refunded),
            )
            .await
            .unwrap();
    }
    shop.renewed(Span::hours(1)).await;
    let charged: Vec<String> = {
        let charges = shop.kassa.charges.lock().unwrap();
        charges.iter().map(|c| c.description.clone()).collect()
    };
    assert_eq!(charged.len(), 1, "{charged:?}");
    assert!(!shop.stored(&bought).await.autorenew.enabled);
    assert!(shop.stored(&neighbour).await.autorenew.enabled);
    let stops = shop.stops(&bought).await;
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert_eq!(stops[0]["reason"], "chargeback");
    shop.done().await;
}
