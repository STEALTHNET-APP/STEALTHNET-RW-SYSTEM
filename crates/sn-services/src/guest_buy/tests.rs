use super::*;
use crate::checkout::testkit::*;
use crate::error::ServiceError;
use crate::inbox::{AcceptResult, RefundCommand};
use crate::scenario_tests::mail::{Letters, configure_with, fake_smtp, readable};
use crate::{Clock, FixedClock};
use sn_domain::access::{ClientChannel, ClientPrincipal};
use sn_domain::ids::AdminId;
use sn_domain::payment::{RefundMethod, RefundSubscriptionAction};
use sn_domain::tariff::Tariff;
use sn_modules::catalog::analytics;
use sn_modules::catalog::mail::MailModule;
use sn_payments::{PaymentRef, ProviderStatus, WebhookOutcome, WebhookReply};
use sn_remnawave::RemnawaveApi;
use std::sync::Arc;

struct Shop {
    kit: Kit,
    clock: Arc<FixedClock>,
    letters: Letters,
    tariff: Tariff,
    admin: AdminId,
}

async fn switch(kit: &Kit, on: bool) {
    let mut access = kit.services.settings().client_access;
    access.guest_buy = on;
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set_as(sn_domain::settings::keys::CLIENT_ACCESS, &access, None)
            .await
            .unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
}

async fn shop() -> Option<Shop> {
    let clock = Arc::new(FixedClock::new(moment(Duration::zero())));
    let kit = kit_clocked(
        vec![Arc::new(MailModule), Arc::new(promo::PromoModule)],
        clock.clone(),
    )
    .await?;
    let admin = kit
        .services
        .auth()
        .upsert_owner("owner@example.com", "длинный пароль 1")
        .await
        .unwrap()
        .0;
    let (port, letters) = fake_smtp().await;
    configure_with(&kit.services, admin, port, serde_json::json!({})).await;
    let tariff = standard(&kit.services).await;
    switch(&kit, true).await;
    Some(Shop {
        kit,
        clock,
        letters,
        tariff,
        admin,
    })
}

fn meta() -> RequestMeta {
    RequestMeta {
        ip: Some("192.0.2.10".into()),
        user_agent: None,
    }
}

fn code<T>(result: ServiceResult<T>) -> String {
    match result {
        Ok(_) => "ok".into(),
        Err(ServiceError::Rejected { code, .. }) => code.to_string(),
        Err(err) => format!("{err:?}"),
    }
}

impl Shop {
    fn buy(&self) -> GuestBuy<'_> {
        self.kit.services.guest_buy()
    }

    fn cart(&self, days: u32) -> GuestCart {
        GuestCart {
            tariff_id: self.tariff.id,
            period_id: self
                .tariff
                .periods
                .iter()
                .find(|p| p.days == days)
                .unwrap()
                .id,
            promo_code: None,
        }
    }

    fn form(&self, email: &str) -> GuestCheckout {
        GuestCheckout {
            email: email.into(),
            provider: TEST_PAY.into(),
            method: None,
            ..GuestCheckout::default()
        }
    }

    async fn start(&self, email: &str, secret: Option<&str>) -> GuestStarted {
        self.buy()
            .start(&self.cart(90), &self.form(email), secret, &meta())
            .await
            .unwrap()
    }

    async fn payments(&self, order: Uuid) -> Vec<Payment> {
        let order = order_by_public_id(&self.kit.services, order).await;
        let mut conn = self.kit.services.store().conn().await.unwrap();
        conn.payments().for_order(order.id).await.unwrap()
    }

    async fn pay(&self, order: Uuid) -> Payment {
        let payment = self.payments(order).await.remove(0);
        self.settle(&payment).await;
        payment
    }

    async fn settle(&self, payment: &Payment) -> AcceptResult {
        self.kit
            .services
            .inbox()
            .apply_outcome(
                TEST_PAY,
                &WebhookOutcome {
                    event_key: format!("paid:{}", payment.id),
                    payment: Some(PaymentRef::Payment(payment.id)),
                    provider_txid: Some(format!("tp-{}", payment.id)),
                    status: ProviderStatus::Paid,
                    amount: Some(payment.amount),
                    saved_method: None,
                    reply: WebhookReply::ok(),
                    signal: None,
                },
            )
            .await
            .unwrap()
    }

    async fn deliver(&self, order: Uuid) {
        let id = order_by_public_id(&self.kit.services, order).await.id;
        self.kit.services.fulfillment().run(id).await.unwrap();
    }

    async fn post(&self) -> Vec<JobPayload> {
        let queued = jobs(&self.kit.services).await;
        {
            let mut conn = self.kit.services.store().conn().await.unwrap();
            sqlx::query("UPDATE jobs SET status = 'done' WHERE status = 'running'")
                .execute(sn_store::Db::conn(&mut conn))
                .await
                .unwrap();
        }
        for job in &queued {
            match job {
                JobPayload::GuestLetter { purchase_id, note } => {
                    self.buy().send_letter(*purchase_id, *note).await.unwrap();
                }
                JobPayload::GuestResend { email } => {
                    self.buy().run_resend(email).await.unwrap();
                }
                _ => {}
            }
        }
        queued
    }

    async fn bought(&self, email: &str) -> GuestStarted {
        let started = self.start(email, None).await;
        self.pay(started.order_id).await;
        self.deliver(started.order_id).await;
        self.post().await;
        started
    }

    async fn view(&self, started: &GuestStarted) -> GuestOrder {
        self.buy()
            .order(Some(&started.secret), started.order_id)
            .await
            .unwrap()
    }

    fn sent(&self) -> Vec<String> {
        self.letters.lock().unwrap().clone()
    }

    fn last(&self) -> String {
        readable(self.sent().last().unwrap())
    }

    async fn guest(&self, started: &GuestStarted) -> ClientId {
        order_by_public_id(&self.kit.services, started.order_id)
            .await
            .client_id
    }

    async fn member(&self, telegram: i64, email: &str, verified: bool) -> ClientPrincipal {
        let id = client(&self.kit.services, telegram).await;
        let mut tx = self.kit.services.store().begin().await.unwrap();
        tx.clients()
            .add_identity(
                id,
                &NewIdentity::new(IdentityKind::Email, email, verified).unwrap(),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        ClientPrincipal {
            client_id: id,
            channel: ClientChannel::Cabinet,
            full_access: true,
            session_id: None,
        }
    }

    fn later(&self, by: Duration) {
        self.clock.set(self.clock.now() + by);
    }

    async fn emails(&self, id: ClientId) -> Vec<(String, bool)> {
        let mut conn = self.kit.services.store().conn().await.unwrap();
        conn.clients()
            .identities(id)
            .await
            .unwrap()
            .into_iter()
            .map(|i| (i.value, i.verified))
            .collect()
    }
}

fn token_in(letter: &str) -> String {
    let at = letter.find("/buy/enter#").expect("нет ссылки входа") + "/buy/enter#".len();
    letter[at..at + SECRET_LEN].to_string()
}

fn refund(method: RefundMethod) -> RefundCommand {
    RefundCommand {
        amount: None,
        method,
        subscription_action: RefundSubscriptionAction::Keep,
        reason: None,
        key: None,
        outside: false,
        stop_autorenew: None,
    }
}

#[tokio::test]
async fn выключенная_покупка_ничего_не_создаёт() {
    let Some(shop) = shop().await else { return };
    switch(&shop.kit, false).await;
    assert!(!shop.buy().open());
    let quote = shop.buy().quote(&shop.cart(90), None, None, &meta()).await;
    assert_eq!(code(quote.map(|_| ())), OFF);
    let started = shop
        .buy()
        .start(&shop.cart(90), &shop.form("new@example.com"), None, &meta())
        .await;
    assert_eq!(code(started.map(|_| ())), OFF);
    let mut conn = shop.kit.services.store().conn().await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM clients")
        .fetch_one(sn_store::Db::conn(&mut conn))
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn оплата_выдаёт_ключ_на_экран_и_в_письмо_а_вход_открывает_кабинет() {
    let Some(shop) = shop().await else { return };
    let started = shop.start("New@Example.com", None).await;
    assert_eq!(shop.view(&started).await.state, GuestState::Waiting);
    assert!(shop.view(&started).await.key.is_none());
    assert!(shop.sent().is_empty());
    let invoice = shop.kit.pay.invoices.lock().unwrap()[0].clone();
    assert!(!format!("{:?}", invoice.return_url).contains(&started.secret));
    shop.pay(started.order_id).await;
    assert_eq!(shop.view(&started).await.state, GuestState::Preparing);
    shop.deliver(started.order_id).await;
    let queued = shop.post().await;
    assert!(
        !queued
            .iter()
            .any(|job| matches!(job, JobPayload::Notify { .. }))
    );
    let view = shop.view(&started).await;
    assert_eq!(view.state, GuestState::Ready);
    assert_eq!(view.email.as_deref(), Some("new@example.com"));
    assert_eq!(view.letter, Some(LetterState::Sent));
    let key = view.key.clone().unwrap();
    let link = shop
        .buy()
        .open_link(Some(&started.secret), started.order_id)
        .await
        .unwrap();
    let on_screen = link.path.strip_prefix("/open-app#").unwrap();
    let page = shop
        .kit
        .services
        .device_links()
        .open(on_screen)
        .await
        .unwrap();
    assert_eq!(page.subscription_url.as_deref(), Some(key.as_str()));
    assert_eq!(shop.sent().len(), 1);
    let letter = shop.last();
    assert!(letter.contains(&key), "{letter}");
    let at = letter.find("/open-app#").unwrap() + "/open-app#".len();
    let in_letter = letter[at..at + SECRET_LEN + 1].to_string();
    assert_eq!(
        (link.expires_at - shop.clock.now()).num_hours(),
        SCREEN_HOURS
    );
    let guest = shop.guest(&started).await;
    assert!(shop.emails(guest).await.is_empty());
    let token = token_in(&letter);
    let Entered::Session(_) = shop.buy().enter(&token, &meta()).await.unwrap() else {
        panic!("ожидался вход");
    };
    assert_eq!(
        shop.emails(guest).await,
        vec![("new@example.com".to_string(), true)]
    );
    assert_eq!(
        code(shop.buy().enter(&token, &meta()).await.map(|_| ())),
        "guest_buy.link"
    );
    assert!(
        shop.kit
            .services
            .device_links()
            .open(&in_letter)
            .await
            .is_ok()
    );
    let after = shop.view(&started).await;
    assert_eq!(after.state, GuestState::Closed);
    assert!(after.entered && after.key.is_none() && after.email.is_none() && !after.can_change);
    assert_eq!(
        code(
            shop.buy()
                .change_email(Some(&started.secret), started.order_id, "thief@example.com")
                .await
        ),
        "guest_buy.entered"
    );
}

#[tokio::test]
async fn занятая_почта_неотличима_до_письма_и_ничего_не_меняет_у_владельца() {
    let Some(shop) = shop().await else { return };
    let owner = shop.member(501, "busy@example.com", true).await;
    let free = shop.start("free@example.com", None).await;
    let busy = shop.start("busy@example.com", None).await;
    let shape = |view: GuestOrder| {
        let mut value = serde_json::to_value(view).unwrap();
        for key in [
            "number",
            "email",
            "payment_id",
            "pay_url",
            "key",
            "expire_at",
        ] {
            let present = !value[key].is_null();
            value[key] = serde_json::json!(present);
        }
        value
    };
    assert_eq!(shape(shop.view(&free).await), shape(shop.view(&busy).await));
    for started in [&free, &busy] {
        shop.pay(started.order_id).await;
        shop.deliver(started.order_id).await;
    }
    shop.post().await;
    assert_eq!(shape(shop.view(&free).await), shape(shop.view(&busy).await));
    assert_ne!(shop.guest(&busy).await, owner.client_id);
    let letters: Vec<String> = shop.sent().iter().map(|l| readable(l)).collect();
    assert_eq!(letters.len(), 2);
    assert_eq!(
        letters.iter().filter(|l| l.contains("/buy/enter#")).count(),
        1
    );
    let mut conn = shop.kit.services.store().conn().await.unwrap();
    assert!(
        conn.subscriptions()
            .by_client(owner.client_id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn чужой_заказ_по_номеру_не_открывается() {
    let Some(shop) = shop().await else { return };
    let started = shop.bought("one@example.com").await;
    let other = shop.start("two@example.com", None).await;
    let stranger = "0".repeat(SECRET_LEN);
    for secret in [
        None,
        Some("x"),
        Some(stranger.as_str()),
        Some(&*other.secret),
    ] {
        assert_eq!(
            code(shop.buy().order(secret, started.order_id).await.map(|_| ())),
            NOT_FOUND
        );
        assert_eq!(
            code(shop.buy().resend(secret, started.order_id).await),
            NOT_FOUND
        );
        assert_eq!(
            code(
                shop.buy()
                    .open_link(secret, started.order_id)
                    .await
                    .map(|_| ())
            ),
            NOT_FOUND
        );
        assert_eq!(
            code(
                shop.buy()
                    .change_email(secret, started.order_id, "thief@example.com")
                    .await
            ),
            NOT_FOUND
        );
    }
    assert_eq!(
        code(
            shop.buy()
                .order(Some(&started.secret), Uuid::new_v4())
                .await
                .map(|_| ())
        ),
        NOT_FOUND
    );
}

#[tokio::test]
async fn повторное_оплатить_даёт_тот_же_счёт_и_двойной_сигнал_не_выдаёт_дважды() {
    let Some(shop) = shop().await else { return };
    let first = shop.start("typo@example.com", None).await;
    let again = shop.start("right@example.com", Some(&first.secret)).await;
    assert_eq!(first.order_id, again.order_id);
    assert_eq!(first.pay_url, again.pay_url);
    assert_eq!(shop.kit.pay.invoices.lock().unwrap().len(), 1);
    let payment = shop.pay(first.order_id).await;
    assert_eq!(
        shop.settle(&payment).await,
        AcceptResult::AlreadyApplied {
            payment_id: payment.id
        }
    );
    shop.deliver(first.order_id).await;
    shop.deliver(first.order_id).await;
    shop.post().await;
    assert_eq!(shop.sent().len(), 1);
    assert_eq!(
        shop.view(&first).await.email.as_deref(),
        Some("right@example.com")
    );
    let guest = shop.guest(&first).await;
    let mut conn = shop.kit.services.store().conn().await.unwrap();
    assert_eq!(
        conn.subscriptions().by_client(guest).await.unwrap().len(),
        1
    );
}

#[tokio::test]
async fn поздняя_оплата_старого_счёта_не_теряется() {
    let Some(shop) = shop().await else { return };
    let first = shop.start("late@example.com", None).await;
    let old = shop.payments(first.order_id).await.remove(0);
    let second = shop
        .buy()
        .start(
            &shop.cart(30),
            &shop.form("late@example.com"),
            Some(&first.secret),
            &meta(),
        )
        .await
        .unwrap();
    assert_ne!(first.order_id, second.order_id);
    shop.later(Duration::days(2));
    shop.settle(&old).await;
    shop.deliver(first.order_id).await;
    shop.post().await;
    assert_eq!(shop.sent().len(), 1);
    assert_eq!(shop.view(&first).await.state, GuestState::Ready);
}

#[tokio::test]
async fn возврат_виден_на_странице_и_приходит_письмом_но_не_на_баланс() {
    let Some(shop) = shop().await else { return };
    let started = shop.bought("back@example.com").await;
    let payment = shop.payments(started.order_id).await.remove(0);
    let inbox = shop.kit.services.inbox();
    assert_eq!(
        code(
            inbox
                .refund(payment.id, &refund(RefundMethod::Balance), shop.admin)
                .await
                .map(|_| ())
        ),
        "refund.guest_balance"
    );
    inbox
        .refund(payment.id, &refund(RefundMethod::Provider), shop.admin)
        .await
        .unwrap();
    shop.post().await;
    assert_eq!(shop.sent().len(), 2);
    assert!(shop.last().contains("Мы вернули"), "{}", shop.last());
    let view = shop.view(&started).await;
    assert_eq!(view.state, GuestState::Refunded);
    assert!(view.key.is_none() && !view.can_change);
}

#[tokio::test]
async fn смена_почты_гасит_прежнее_письмо_и_прежний_ключ() {
    let Some(shop) = shop().await else { return };
    let started = shop.bought("wrong@example.com").await;
    let before = shop.view(&started).await.key.unwrap();
    let old = shop
        .buy()
        .open_link(Some(&started.secret), started.order_id)
        .await
        .unwrap()
        .path;
    let old = old.strip_prefix("/open-app#").unwrap();
    let token = token_in(&shop.last());
    shop.buy()
        .change_email(Some(&started.secret), started.order_id, "good@example.com")
        .await
        .unwrap();
    shop.post().await;
    let view = shop.view(&started).await;
    assert_eq!(view.email.as_deref(), Some("good@example.com"));
    assert_ne!(view.key.as_deref(), Some(before.as_str()));
    assert!(!shop.last().contains(&before));
    assert_eq!(
        code(shop.kit.services.device_links().open(old).await.map(|_| ())),
        crate::device_links::EXPIRED
    );
    assert_eq!(
        code(shop.buy().enter(&token, &meta()).await.map(|_| ())),
        "guest_buy.link"
    );
    let fresh = token_in(&shop.last());
    assert!(matches!(
        shop.buy().enter(&fresh, &meta()).await.unwrap(),
        Entered::Session(_)
    ));
}

#[tokio::test]
async fn экран_закрывается_через_сутки_а_вход_из_письма_через_неделю() {
    let Some(shop) = shop().await else { return };
    let started = shop.bought("slow@example.com").await;
    let token = token_in(&shop.last());
    shop.later(Duration::hours(SCREEN_HOURS));
    let view = shop.view(&started).await;
    assert_eq!(view.state, GuestState::Closed);
    assert!(view.key.is_none() && view.email.is_none());
    assert_eq!(
        code(
            shop.buy()
                .change_email(Some(&started.secret), started.order_id, "x@example.com")
                .await
        ),
        NOT_FOUND
    );
    shop.later(Duration::days(LOGIN_DAYS));
    assert_eq!(
        code(shop.buy().enter(&token, &meta()).await.map(|_| ())),
        "guest_buy.link"
    );
}

#[tokio::test]
async fn повтор_по_почте_отвечает_одинаково_и_шлёт_только_на_почту_покупки() {
    let Some(shop) = shop().await else { return };
    shop.bought("have@example.com").await;
    for email in ["have@example.com", "none@example.com"] {
        shop.buy()
            .resend_by_email(email, None, &meta())
            .await
            .unwrap();
    }
    shop.post().await;
    assert_eq!(shop.sent().len(), 1);
    shop.post().await;
    assert_eq!(shop.sent().len(), 2);
    assert!(
        shop.last().contains("have@example.com") || shop.sent()[1].contains("have@example.com")
    );
    for email in ["have@example.com", "none@example.com"] {
        for _ in 0..2 {
            shop.buy()
                .resend_by_email(email, None, &meta())
                .await
                .unwrap();
        }
        assert_ne!(
            code(shop.buy().resend_by_email(email, None, &meta()).await),
            "ok"
        );
    }
}

#[tokio::test]
async fn после_переноса_повтор_отвечает_так_же_но_ключ_остаётся_только_в_кабинете() {
    let Some(shop) = shop().await else { return };
    let owner = shop.member(651, "moved@example.com", true).await;
    let started = shop.bought("moved@example.com").await;
    shop.bought("open@example.com").await;
    let subscription_id = subscription(
        &shop.kit.services,
        &order_by_public_id(&shop.kit.services, started.order_id).await,
    )
    .await
    .id;
    let ask = |email: &'static str| {
        let buy = shop.buy();
        async move { buy.resend_by_email(email, None, &meta()).await }
    };
    let before = shop.sent().len();
    ask("moved@example.com").await.unwrap();
    shop.post().await;
    shop.post().await;
    assert_eq!(shop.sent().len(), before + 1);

    let offers = shop.buy().offers(&owner).await.unwrap();
    assert_eq!(
        shop.buy().join(&owner, offers[0].id).await.unwrap(),
        JoinWay::Subscription
    );
    shop.post().await;
    let before = shop.sent().len();
    for email in ["moved@example.com", "nobody@example.com"] {
        ask(email).await.unwrap();
    }
    shop.post().await;
    let queued = shop.post().await;
    assert!(
        !queued
            .iter()
            .any(|job| matches!(job, JobPayload::GuestLetter { .. }))
    );
    assert_eq!(shop.sent().len(), before);
    ask("open@example.com").await.unwrap();
    shop.post().await;
    shop.post().await;
    assert_eq!(shop.sent().len(), before + 1);

    let mut conn = shop.kit.services.store().conn().await.unwrap();
    let owned = conn
        .subscriptions()
        .by_client(owner.client_id)
        .await
        .unwrap();
    assert_eq!(
        owned.iter().map(|s| s.id).collect::<Vec<_>>(),
        [subscription_id]
    );
}

#[tokio::test]
async fn счетов_с_одного_адреса_не_больше_предела() {
    let Some(shop) = shop().await else { return };
    let limit = rules::GUEST_BUY_IP.limit;
    for n in 0..limit {
        shop.start(&format!("n{n}@example.com"), None).await;
    }
    let refused = shop
        .buy()
        .start(
            &shop.cart(90),
            &shop.form("more@example.com"),
            None,
            &meta(),
        )
        .await;
    assert_ne!(code(refused.map(|_| ())), "ok");
    let other = RequestMeta {
        ip: Some("198.51.100.7".into()),
        user_agent: None,
    };
    shop.buy()
        .start(&shop.cart(90), &shop.form("more@example.com"), None, &other)
        .await
        .unwrap();
}

#[tokio::test]
async fn покупку_добавляет_только_владелец_подтверждённой_почты() {
    let Some(shop) = shop().await else { return };
    let unverified = shop.member(601, "mine@example.com", false).await;
    shop.bought("mine@example.com").await;
    assert!(shop.buy().offers(&unverified).await.unwrap().is_empty());
    let stranger = shop.member(602, "other@example.com", true).await;
    assert!(shop.buy().offers(&stranger).await.unwrap().is_empty());
    {
        let mut conn = shop.kit.services.store().conn().await.unwrap();
        sqlx::query(
            "UPDATE client_identities SET verified = true WHERE value = 'mine@example.com'",
        )
        .execute(sn_store::Db::conn(&mut conn))
        .await
        .unwrap();
    }
    let owner = unverified;
    let offers = shop.buy().offers(&owner).await.unwrap();
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].way, JoinWay::Subscription);
    assert_eq!(
        code(shop.buy().join(&stranger, offers[0].id).await.map(|_| ())),
        "guest_buy.join"
    );
    let link = shop.last();
    let at = link.find("/open-app#").unwrap() + "/open-app#".len();
    let link = link[at..at + SECRET_LEN + 1].to_string();
    shop.buy().join(&owner, offers[0].id).await.unwrap();
    assert!(shop.kit.services.device_links().open(&link).await.is_ok());
    let mut conn = shop.kit.services.store().conn().await.unwrap();
    assert_eq!(
        conn.subscriptions()
            .by_client(owner.client_id)
            .await
            .unwrap()
            .len(),
        1
    );
    drop(conn);
    assert!(shop.buy().offers(&owner).await.unwrap().is_empty());
    assert_ne!(
        code(shop.buy().join(&owner, offers[0].id).await.map(|_| ())),
        "ok"
    );
}

#[tokio::test]
async fn дни_складываются_один_раз_с_подпиской_того_же_тарифа() {
    let Some(shop) = shop().await else { return };
    let owner = shop.member(701, "twice@example.com", true).await;
    let own = provision(&shop.kit, owner.client_id, &shop.tariff, 30).await;
    let before = remna_user(&shop.kit, &own).await.expire_at;
    let started = shop.bought("twice@example.com").await;
    let guest_subscription = subscription(
        &shop.kit.services,
        &order_by_public_id(&shop.kit.services, started.order_id).await,
    )
    .await;
    shop.later(Duration::hours(1));
    let offers = shop.buy().offers(&owner).await.unwrap();
    assert_eq!((offers[0].way, offers[0].days), (JoinWay::Days, 90));
    assert_eq!(
        shop.buy().join(&owner, offers[0].id).await.unwrap(),
        JoinWay::Days
    );
    assert_eq!(
        (remna_user(&shop.kit, &own).await.expire_at - before).num_days(),
        90
    );
    assert_eq!(
        code(shop.buy().join(&owner, offers[0].id).await.map(|_| ())),
        "guest_buy.join"
    );
    assert_eq!(
        (remna_user(&shop.kit, &own).await.expire_at - before).num_days(),
        90
    );
    let mut conn = shop.kit.services.store().conn().await.unwrap();
    assert!(
        conn.subscriptions()
            .get(guest_subscription.id)
            .await
            .unwrap()
            .ended_at
            .is_some()
    );
}

#[tokio::test]
async fn аналитика_считает_добавленную_покупку_за_новым_владельцем() {
    let Some(shop) = shop().await else { return };
    let separate = shop.member(711, "separate@example.com", true).await;
    let summed = shop.member(712, "summed@example.com", true).await;
    provision(&shop.kit, summed.client_id, &shop.tariff, 30).await;
    let store = shop.kit.services.store().clone();
    let currency = shop.kit.services.settings().currency;
    for (owner, email, way) in [
        (&separate, "separate@example.com", JoinWay::Subscription),
        (&summed, "summed@example.com", JoinWay::Days),
    ] {
        let started = shop.bought(email).await;
        let guest = shop.guest(&started).await;
        let order = order_by_public_id(&shop.kit.services, started.order_id).await;
        analytics::spans::refresh(&store, currency, None)
            .await
            .unwrap();
        shop.later(Duration::hours(1));
        let offers = shop.buy().offers(owner).await.unwrap();
        assert_eq!(shop.buy().join(owner, offers[0].id).await.unwrap(), way);
        for _ in 0..2 {
            let done = analytics::spans::refresh(&store, currency, None)
                .await
                .unwrap();
            assert!(!done.full);
            let mut conn = store.conn().await.unwrap();
            for table in ["analytics_spans", "analytics_payments"] {
                let owners: Vec<i64> = sqlx::query_scalar(&format!(
                    "SELECT client_id FROM {table} WHERE order_id = $1"
                ))
                .bind(order.id.0)
                .fetch_all(sn_store::Db::conn(&mut conn))
                .await
                .unwrap();
                assert_eq!(owners, [owner.client_id.0], "{table}");
            }
            let left: i64 = sqlx::query_scalar(
                "SELECT (SELECT count(*) FROM analytics_spans WHERE client_id = $1) \
                      + (SELECT count(*) FROM analytics_islands WHERE client_id = $1) \
                      + (SELECT count(*) FROM analytics_terms WHERE client_id = $1) \
                      + (SELECT count(*) FROM analytics_clients WHERE client_id = $1)",
            )
            .bind(guest.0)
            .fetch_one(sn_store::Db::conn(&mut conn))
            .await
            .unwrap();
            assert_eq!(left, 0);
        }
    }
}

#[tokio::test]
async fn секреты_не_видны_в_отладочном_выводе_и_журнале() {
    let Some(shop) = shop().await else { return };
    let started = shop.bought("quiet@example.com").await;
    let key = shop.view(&started).await.key.unwrap();
    let guest = shop.guest(&started).await;
    let mut conn = shop.kit.services.store().conn().await.unwrap();
    let purchase = conn
        .guest_purchases()
        .by_client(guest)
        .await
        .unwrap()
        .unwrap();
    assert!(!format!("{purchase:?}").contains("quiet@example.com"));
    let audit: Vec<String> = sqlx::query_scalar("SELECT details::text FROM audit_log")
        .fetch_all(sn_store::Db::conn(&mut conn))
        .await
        .unwrap();
    for row in audit {
        assert!(!row.contains(&key) && !row.contains(&started.secret));
        assert!(!row.contains("quiet@example.com"), "{row}");
    }
}

#[tokio::test]
async fn промокод_первой_покупки_просит_войти() {
    let Some(shop) = shop().await else { return };
    {
        let ctx = shop.kit.services.module_context();
        for (name, first) in [("FIRST", true), ("ANY10", false)] {
            promo::create(
                &ctx,
                &promo::NewPromo {
                    code: name.into(),
                    value: promo::NewPromoValue::Percent { percent: 10 },
                    max_uses: None,
                    per_client: 1,
                    valid_from: None,
                    valid_until: None,
                    first_purchase_only: first,
                    tariff_ids: Vec::new(),
                    note: None,
                    first_tariff_id: None,
                    scope: Default::default(),
                    others_only: false,
                },
                None,
            )
            .await
            .unwrap();
        }
    }
    let with = |code: &str| GuestCart {
        promo_code: Some(code.into()),
        ..shop.cart(90)
    };
    assert_eq!(
        code(
            shop.buy()
                .quote(&with("first"), None, None, &meta())
                .await
                .map(|_| ())
        ),
        LOGIN_FIRST
    );
    let (quote, secret) = shop
        .buy()
        .quote(&with("any10"), None, None, &meta())
        .await
        .unwrap();
    assert!(quote.total.minor < quote.price.minor);
    assert!(secret.is_some());
}

#[tokio::test]
async fn номер_для_оплаты_спрашивается_до_счёта_и_не_сохраняется() {
    let Some(shop) = shop().await else { return };
    crate::checkout::phone_tests::offer_loan(&shop.kit).await;
    *shop.kit.pay.phone_method.lock().unwrap() = Some("card");
    let quote = shop
        .buy()
        .quote(&shop.cart(90), None, None, &meta())
        .await
        .unwrap()
        .0;
    let card = quote
        .methods
        .iter()
        .find(|m| m.method.as_deref() == Some("card"))
        .unwrap();
    assert!(card.needs_phone);
    let form = |phone: Option<&str>| GuestCheckout {
        method: Some("card".into()),
        phone: phone.map(str::to_string),
        ..shop.form("phone@example.com")
    };
    for (phone, expected) in [
        (Some("+7999"), "payment.phone_invalid"),
        (Some(" "), "payment.phone_required"),
        (None, "payment.phone_required"),
    ] {
        let err = shop
            .buy()
            .start(&shop.cart(90), &form(phone), None, &meta())
            .await
            .err()
            .unwrap();
        assert_eq!(err.code(), expected);
    }
    assert!(shop.kit.pay.invoices.lock().unwrap().is_empty());

    let first = shop
        .buy()
        .start(
            &shop.cart(90),
            &form(Some("8 999 123-45-67")),
            None,
            &meta(),
        )
        .await
        .unwrap();
    let second = shop
        .buy()
        .start(
            &shop.cart(90),
            &form(Some("+79997654321")),
            Some(&first.secret),
            &meta(),
        )
        .await
        .unwrap();
    assert_ne!(
        first.pay_url, second.pay_url,
        "с другим номером нужен другой счёт"
    );
    let sent: Vec<String> = shop
        .kit
        .pay
        .invoices
        .lock()
        .unwrap()
        .iter()
        .map(|request| request.payer_phone.as_ref().unwrap().expose().to_string())
        .collect();
    assert_eq!(sent, ["+79991234567", "+79997654321"]);
    for national in ["9991234567", "9997654321"] {
        assert_eq!(
            crate::checkout::phone_tests::traces(&shop.kit, national).await,
            Vec::<String>::new()
        );
    }
}

#[tokio::test]
async fn гостю_по_приглашению_видна_цена_после_регистрации() {
    let clock = Arc::new(FixedClock::new(moment(Duration::zero())));
    let referral = Arc::new(sn_modules::catalog::referral::ReferralModule);
    let Some(kit) = kit_clocked(vec![Arc::new(MailModule), referral], clock).await else {
        return;
    };
    let tariff = standard(&kit.services).await;
    let partner = client(&kit.services, 8_801).await;
    let code = {
        let mut conn = kit.services.store().conn().await.unwrap();
        let code = sn_modules::catalog::referral::ensure_code(&mut conn, partner)
            .await
            .unwrap();
        sqlx::query("UPDATE referral_codes SET friend_percent = 10 WHERE client_id = $1")
            .bind(partner.0)
            .execute(sn_store::Db::conn(&mut conn))
            .await
            .unwrap();
        code
    };
    let period = tariff.periods.iter().find(|p| p.days == 30).unwrap();
    let full = period.price(sn_domain::money::Currency::Usd).unwrap();
    let cart = GuestCart {
        tariff_id: tariff.id,
        period_id: period.id,
        promo_code: None,
    };
    let buy = kit.services.guest_buy();
    let hint = buy
        .invitation(&cart, Some(&code), full)
        .await
        .unwrap()
        .expect("подсказка о скидке");
    assert_eq!((hint.percent, hint.total.minor), (10, 269));
    let cheaper = sn_domain::money::Money::new(200, full.currency);
    assert_eq!(
        buy.invitation(&cart, Some(&code), cheaper).await.unwrap(),
        None
    );
    for wrong in [None, Some("нет-такого"), Some("zzzzzz")] {
        assert_eq!(buy.invitation(&cart, wrong, full).await.unwrap(), None);
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn скрытый_тариф_не_покупается_без_регистрации_даже_на_почту_прежнего_клиента() {
    let Some(shop) = shop().await else { return };
    let member = shop.member(8_271, "old@example.com", true).await;
    provision(&shop.kit, member.client_id, &shop.tariff, 30).await;
    for when_hidden in [true, false] {
        shop.kit
            .services
            .tariffs()
            .set_on_sale(shop.tariff.id, false, Some(when_hidden), shop.admin)
            .await
            .unwrap();
        let quote = shop.buy().quote(&shop.cart(90), None, None, &meta()).await;
        assert!(quote.is_err());
        for email in ["old@example.com", "new@example.com"] {
            let started = shop
                .buy()
                .start(&shop.cart(90), &shop.form(email), None, &meta())
                .await;
            assert!(started.is_err(), "{email} {when_hidden}");
        }
    }
    shop.kit.db.cleanup().await;
}

#[tokio::test]
async fn гость_назван_по_почте_покупки_в_админке_и_в_remnawave() {
    let Some(shop) = shop().await else { return };
    let mut names = Vec::new();
    for email in ["Anna.K@example.com", "anna.k@example.org"] {
        let started = shop.bought(email).await;
        let guest = shop.guest(&started).await;
        assert!(shop.emails(guest).await.is_empty());
        let card = shop.kit.services.clients().card(guest).await.unwrap();
        assert_eq!(card.login_name.as_deref(), Some("anna.k"));
        assert!(card.identities.is_empty());
        let user = card.subscriptions[0].remna.clone().unwrap();
        names.push(user.username.clone());
        let created = shop.kit.remna.get_user(user.user_id).await.unwrap();
        assert_eq!((created.username, created.email), (user.username, None));
    }
    assert_eq!(names[0], "anna_k");
    assert!(
        names[1].starts_with("anna_k") && names[1] != names[0],
        "{names:?}"
    );
}
