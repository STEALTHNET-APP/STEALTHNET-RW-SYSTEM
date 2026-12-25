use super::*;
use crate::settings::{TILL_IN_USE, TILL_INCOMPLETE, TILL_UNSUPPORTED, TillUpdate, TillUsage};
use chrono::Duration as Span;
use sn_domain::access::Permission;
use sn_domain::paging::PageRequest;
use sn_domain::payment::PaymentChannels;
use sn_domain::till::Till;

const TWINS: &str = "twins";
const FIRST_KEY: &str = "first-secret";
const SECOND_KEY: &str = "second-secret";

#[derive(Default)]
struct Twins {
    calls: Mutex<Vec<(&'static str, String)>>,
    hooks: Mutex<Vec<String>>,
    status: Mutex<Option<WebhookOutcome>>,
    number: Mutex<Option<&'static str>>,
}

impl Twins {
    fn note(&self, what: &'static str, config: &ProviderConfig) -> PaymentResult<()> {
        let secret = config.require("secret")?;
        self.calls.lock().unwrap().push((what, secret.to_string()));
        Ok(())
    }

    fn take(&self) -> Vec<(&'static str, String)> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

#[async_trait::async_trait]
impl PaymentProvider for Twins {
    fn id(&self) -> &'static str {
        TWINS
    }

    fn title(&self) -> &'static str {
        "Две кассы"
    }

    fn currencies(&self) -> &'static [Currency] {
        &Currency::ALL
    }

    fn client_label(&self, _currency: Currency, _config: &ProviderConfig) -> ClientLabel {
        ClientLabel {
            title: "Карта",
            hint: "Тестовая касса",
        }
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::secret("secret", "Секрет", "Кабинет кассы"),
            SettingField::text("shop", "ID кассы", "Кабинет кассы"),
        ]
    }

    fn enabled_by_default(&self) -> bool {
        true
    }

    fn accepts_http_webhooks(&self) -> bool {
        true
    }

    fn supports_refunds(&self) -> bool {
        true
    }

    fn supports_refund_polling(&self) -> bool {
        true
    }

    fn supports_recurring(&self) -> bool {
        true
    }

    async fn create_invoice(
        &self,
        config: &ProviderConfig,
        request: &InvoiceRequest,
    ) -> PaymentResult<Invoice> {
        self.note("invoice", config)?;
        self.hooks.lock().unwrap().push(request.webhook_url.clone());
        Ok(Invoice {
            pay_url: format!("https://twins.example.com/{}", request.payment_public_id),
            external_id: Some(match *self.number.lock().unwrap() {
                Some(number) => number.to_string(),
                None => format!("t-{}", request.payment_id),
            }),
            expires_at: None,
            payload: serde_json::json!({}),
        })
    }

    async fn cancel_invoice(
        &self,
        config: &ProviderConfig,
        _invoice: &sn_payments::IssuedInvoice<'_>,
    ) -> PaymentResult<()> {
        self.note("cancel", config)
    }

    async fn parse_webhook(
        &self,
        config: &ProviderConfig,
        request: &WebhookRequest,
    ) -> PaymentResult<WebhookOutcome> {
        let secret = config.require("secret")?;
        if request.header("x-secret") != Some(secret) {
            return Err(PaymentError::BadSignature);
        }
        let body: serde_json::Value = serde_json::from_slice(&request.body)
            .map_err(|e| PaymentError::BadPayload(e.to_string()))?;
        let text = |key: &str| body.get(key).and_then(|v| v.as_str()).map(str::to_string);
        Ok(WebhookOutcome {
            event_key: text("event").unwrap_or_default(),
            payment: text("payment")
                .and_then(|p| Uuid::parse_str(&p).ok())
                .map(PaymentRef::PublicId)
                .or_else(|| text("txid").map(PaymentRef::ProviderTxid)),
            provider_txid: text("txid"),
            status: if text("status").as_deref() == Some("refunded") {
                ProviderStatus::Refunded
            } else {
                ProviderStatus::Paid
            },
            amount: body
                .get("amount")
                .and_then(serde_json::Value::as_i64)
                .map(|minor| Amount::new(minor, PayCurrency::Usd)),
            saved_method: text("card").map(|token| SavedMethod {
                token,
                title: Some("Visa •• 4242".into()),
            }),
            reply: WebhookReply::ok(),
            signal: None,
        })
    }

    async fn fetch_status(
        &self,
        config: &ProviderConfig,
        _external_id: &str,
    ) -> PaymentResult<Option<WebhookOutcome>> {
        self.note("status", config)?;
        Ok(self.status.lock().unwrap().clone())
    }

    async fn refund(
        &self,
        config: &ProviderConfig,
        request: &RefundRequest,
    ) -> PaymentResult<RefundOutcome> {
        self.note("refund", config)?;
        Ok(RefundOutcome {
            provider_refund_id: Some(format!("tr-{}", request.payment_id)),
            completed: false,
        })
    }

    async fn fetch_refund(
        &self,
        config: &ProviderConfig,
        _provider_refund_id: &str,
    ) -> PaymentResult<Option<WebhookOutcome>> {
        self.note("refund_status", config)?;
        Ok(None)
    }

    async fn charge_saved(
        &self,
        config: &ProviderConfig,
        request: &InvoiceRequest,
        token: &str,
    ) -> PaymentResult<WebhookOutcome> {
        self.note("charge", config)?;
        assert_eq!(token, "card-2");
        Ok(WebhookOutcome {
            event_key: format!("charge:{}", request.payment_id),
            payment: Some(PaymentRef::Payment(request.payment_id)),
            provider_txid: Some(format!("tc-{}", request.payment_id)),
            status: ProviderStatus::Paid,
            amount: Some(request.amount),
            saved_method: None,
            reply: WebhookReply::ok(),
            signal: None,
        })
    }
}

struct Stand {
    kit: Kit,
    twins: Arc<Twins>,
    admin: AdminId,
    clock: Arc<crate::FixedClock>,
}

fn places(bot: bool, miniapp: bool, cabinet: bool) -> PaymentChannels {
    PaymentChannels {
        bot,
        miniapp,
        cabinet,
    }
}

fn keys_of(secret: &str) -> serde_json::Map<String, serde_json::Value> {
    serde_json::json!({ "secret": secret, "shop": "100" })
        .as_object()
        .cloned()
        .unwrap()
}

async fn stand() -> Option<Stand> {
    let twins = Arc::new(Twins::default());
    let clock = Arc::new(crate::FixedClock::new(Utc::now()));
    let kit = kassa_kit_with(
        Arc::new(Kassa::default()),
        clock.clone(),
        vec![twins.clone()],
    )
    .await?;
    let admin = admin(&kit).await;
    kit.services
        .settings_ops()
        .update_provider(
            TWINS,
            &crate::settings::ProviderUpdate {
                config: keys_of(FIRST_KEY),
                ..Default::default()
            },
            admin,
        )
        .await
        .unwrap();
    Some(Stand {
        kit,
        twins,
        admin,
        clock,
    })
}

impl Stand {
    async fn till(&self, update: TillUpdate) -> ServiceResult<sn_payments::TillView> {
        self.kit
            .services
            .settings_ops()
            .update_till(TWINS, &update, self.admin, &Permission::ALL)
            .await
            .map(|details| details.provider.second.unwrap())
    }

    async fn second(&self, spots: PaymentChannels) {
        self.till(TillUpdate {
            enabled: Some(true),
            places: Some(spots),
            config: keys_of(SECOND_KEY),
            clear: Vec::new(),
        })
        .await
        .unwrap();
    }

    async fn topup(&self, client_id: ClientId, channel: Channel) -> Payment {
        let result = self
            .kit
            .services
            .checkout()
            .topup(
                client_id,
                Money::new(1_000, Currency::Usd),
                TWINS,
                None,
                channel,
            )
            .await
            .unwrap();
        let CheckoutResult::Redirect { payment_id, .. } = result else {
            panic!("ожидался счёт");
        };
        let mut conn = self.kit.services.store().conn().await.unwrap();
        conn.payments().by_public_id(payment_id).await.unwrap()
    }

    async fn hook(&self, till: Till, secret: &str, body: serde_json::Value) -> String {
        self.kit
            .services
            .inbox()
            .handle(InboundWebhook {
                provider: TWINS.into(),
                till,
                request: WebhookRequest {
                    headers: vec![("x-secret".into(), secret.into())],
                    body: Bytes::from(body.to_string()),
                    remote_ip: "203.0.113.9".parse().ok(),
                    route_suffix: None,
                    query: None,
                },
            })
            .await
            .ok();
        self.journal().await.pop().unwrap().1
    }

    async fn now(&self, id: PaymentId) -> Payment {
        payment(&self.kit, id).await
    }

    async fn journal(&self) -> Vec<(i32, String, Option<i64>)> {
        let mut conn = self.kit.services.store().conn().await.unwrap();
        sqlx::query_as("SELECT till, outcome, payment_id FROM webhook_inbox ORDER BY id")
            .fetch_all(conn.conn())
            .await
            .unwrap()
    }
}

fn paid(payment: &Payment, event: &str, txid: &str) -> serde_json::Value {
    serde_json::json!({
        "event": event,
        "payment": payment.public_id.to_string(),
        "txid": txid,
        "amount": payment.amount.minor,
    })
}

fn with(what: &'static str, secret: &str) -> (&'static str, String) {
    (what, secret.to_string())
}

#[tokio::test]
async fn место_оплаты_выбирает_кассу_и_платёж_её_помнит() {
    let Some(stand) = stand().await else { return };
    let buyer = client(&stand.kit.services, 2110).await;
    let alone = stand.topup(buyer, Channel::Bot).await;
    assert_eq!(alone.till, Till::FIRST);
    assert_eq!(
        stand.twins.hooks.lock().unwrap().last().unwrap(),
        &format!("{PUBLIC_URL}/api/webhooks/pay/twins")
    );
    stand.second(places(true, true, false)).await;
    stand.twins.take();
    for (channel, till, key) in [
        (Channel::Bot, Till::SECOND, SECOND_KEY),
        (Channel::Miniapp, Till::SECOND, SECOND_KEY),
        (Channel::Cabinet, Till::FIRST, FIRST_KEY),
    ] {
        let payment = stand.topup(buyer, channel).await;
        assert_eq!(payment.till, till, "{channel:?}");
        assert!(
            stand.twins.take().contains(&with("invoice", key)),
            "{channel:?}"
        );
        let expected = if till.is_first() { "" } else { "/2" };
        assert_eq!(
            stand.twins.hooks.lock().unwrap().last().unwrap(),
            &format!("{PUBLIC_URL}/api/webhooks/pay/twins{expected}")
        );
    }
    stand
        .till(TillUpdate {
            places: Some(places(true, false, false)),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(stand.topup(buyer, Channel::Miniapp).await.till, Till::FIRST);
    stand
        .till(TillUpdate {
            enabled: Some(false),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(stand.topup(buyer, Channel::Bot).await.till, Till::FIRST);
    stand.kit.db.cleanup().await;
}

#[tokio::test]
async fn статус_отмена_и_возврат_идут_ключами_своей_кассы_даже_после_отключения() {
    let Some(stand) = stand().await else { return };
    let inbox = stand.kit.services.inbox();
    stand.second(places(true, false, false)).await;
    let buyer = client(&stand.kit.services, 2111).await;
    let other = client(&stand.kit.services, 2112).await;
    let bot = stand.topup(buyer, Channel::Bot).await;
    let site = stand.topup(other, Channel::Cabinet).await;
    stand
        .till(TillUpdate {
            enabled: Some(false),
            ..Default::default()
        })
        .await
        .unwrap();
    stand.twins.take();
    for (payment, key) in [(&bot, SECOND_KEY), (&site, FIRST_KEY)] {
        *stand.twins.status.lock().unwrap() = Some(paid_by(payment, "same-number"));
        inbox.poll_payment(payment.id).await.unwrap();
        assert_eq!(stand.twins.take(), vec![with("status", key)]);
        assert_eq!(stand.now(payment.id).await.status, PaymentStatus::Paid);
        inbox
            .refund(
                payment.id,
                &refund_command(None, RefundSubscriptionAction::Keep, Some("Не нужен")),
                stand.admin,
            )
            .await
            .unwrap();
        assert_eq!(stand.twins.take(), vec![with("refund", key)]);
    }
    stand.clock.set(Utc::now() + Span::hours(1));
    inbox.poll_refunds(10).await.unwrap();
    let mut asked = stand.twins.take();
    asked.sort();
    assert_eq!(
        asked,
        vec![
            with("refund_status", FIRST_KEY),
            with("refund_status", SECOND_KEY)
        ]
    );
    stand.clock.set(Utc::now());
    stand
        .till(TillUpdate {
            enabled: Some(true),
            ..Default::default()
        })
        .await
        .unwrap();
    let waiting = stand.topup(buyer, Channel::Bot).await;
    stand.twins.take();
    stand
        .kit
        .services
        .clients()
        .cancel_payment(buyer, waiting.public_id)
        .await
        .unwrap();
    assert_eq!(stand.twins.take(), vec![with("cancel", SECOND_KEY)]);
    stand.kit.db.cleanup().await;
}

#[tokio::test]
async fn чужая_подпись_не_меняет_платёж_а_чужой_адрес_не_мешает() {
    let Some(stand) = stand().await else { return };
    stand.second(places(true, false, false)).await;
    let buyer = client(&stand.kit.services, 2113).await;
    *stand.twins.number.lock().unwrap() = Some("n-1");
    let bot = stand.topup(buyer, Channel::Bot).await;
    let site = stand.topup(buyer, Channel::Cabinet).await;

    for till in [Till::FIRST, Till::SECOND] {
        assert_eq!(
            stand
                .hook(till, FIRST_KEY, paid(&bot, &format!("wrong-{till}"), "n-1"))
                .await,
            InboxOutcome::RejectedBusiness.as_str()
        );
        assert_eq!(
            stand
                .hook(
                    till,
                    SECOND_KEY,
                    paid(&site, &format!("wrong-site-{till}"), "n-1")
                )
                .await,
            InboxOutcome::RejectedBusiness.as_str()
        );
    }
    for id in [bot.id, site.id] {
        assert_eq!(stand.now(id).await.status, PaymentStatus::Pending);
    }
    assert_eq!(balance(&stand.kit.services, buyer).await, 0);

    assert_eq!(
        stand
            .hook(Till::FIRST, SECOND_KEY, paid(&bot, "ok-bot", "n-1"))
            .await,
        InboxOutcome::Accepted.as_str()
    );
    assert_eq!(
        stand
            .hook(Till::SECOND, FIRST_KEY, paid(&site, "ok-site", "n-1"))
            .await,
        InboxOutcome::Accepted.as_str()
    );
    let (bot, site) = (stand.now(bot.id).await, stand.now(site.id).await);
    assert_eq!(
        (bot.status, site.status),
        (PaymentStatus::Paid, PaymentStatus::Paid)
    );
    assert_eq!(bot.provider_txid, site.provider_txid);
    assert_eq!(balance(&stand.kit.services, buyer).await, 2_000);

    let refund = serde_json::json!({
        "event": "back-1", "txid": "n-1", "status": "refunded", "amount": 1_000
    });
    stand.hook(Till::SECOND, SECOND_KEY, refund).await;
    assert_eq!(stand.now(bot.id).await.status, PaymentStatus::Refunded);
    assert_eq!(stand.now(site.id).await.status, PaymentStatus::Paid);
    let journal = stand.journal().await;
    assert_eq!(
        journal.iter().map(|row| row.0).collect::<Vec<_>>(),
        vec![1, 2, 1, 2, 2, 1, 2]
    );
    assert_eq!(journal[4].2, Some(bot.id.0));
    assert_eq!(journal[5].2, Some(site.id.0));
    let page = stand
        .kit
        .services
        .inbox()
        .journal(&Default::default(), PageRequest::new(None, None))
        .await
        .unwrap();
    assert_eq!(page.items[0].provider_title, "Две кассы, вторая касса");
    assert_eq!(page.items[1].provider_title, "Две кассы");
    stand.kit.db.cleanup().await;
}

#[tokio::test]
async fn одинаковое_событие_двух_касс_не_считается_повтором() {
    let Some(stand) = stand().await else { return };
    stand.second(places(true, false, false)).await;
    let buyer = client(&stand.kit.services, 2114).await;
    *stand.twins.number.lock().unwrap() = Some("55");
    stand.topup(buyer, Channel::Bot).await;
    stand.topup(buyer, Channel::Cabinet).await;
    let body = serde_json::json!({ "event": "e-1", "txid": "55", "amount": 1_000 });
    for (till, key) in [(Till::FIRST, FIRST_KEY), (Till::SECOND, SECOND_KEY)] {
        assert_eq!(
            stand.hook(till, key, body.clone()).await,
            InboxOutcome::Accepted.as_str()
        );
        stand.hook(till, key, body.clone()).await;
    }
    assert_eq!(balance(&stand.kit.services, buyer).await, 2_000);
    assert_eq!(stand.journal().await.len(), 2);
    stand.kit.db.cleanup().await;
}

#[tokio::test]
async fn карта_списывается_ключами_кассы_где_сохранена() {
    let Some(stand) = stand().await else { return };
    let services = &stand.kit.services;
    stand.second(places(true, false, false)).await;
    let buyer = client(services, 2115).await;
    let bot = stand.topup(buyer, Channel::Bot).await;
    let mut body = paid(&bot, "card", &format!("t-{}", bot.id));
    body["card"] = "card-2".into();
    stand.hook(Till::SECOND, SECOND_KEY, body).await;
    let card = || async {
        let mut conn = services.store().conn().await.unwrap();
        conn.saved_methods().active(buyer, TWINS).await.unwrap()
    };
    assert_eq!(card().await.unwrap().till, Till::SECOND);

    stand
        .till(TillUpdate {
            enabled: Some(false),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(services.autorenew().has_saved_card(buyer).await.unwrap());
    services.set_remna(Some(stand.kit.remna.clone()));
    let tariff = standard(services).await;
    let current = provision(&stand.kit, buyer, &tariff, 90).await;
    stand.twins.take();
    let left = balance(services, buyer).await;
    {
        let mut tx = services.store().begin().await.unwrap();
        tx.ledger()
            .append(&NewLedgerEntry {
                client_id: buyer,
                wallet: Wallet::Main,
                amount: Money::new(-left, Currency::Usd),
                kind: LedgerKind::AdminAdjust,
                order_id: None,
                payment_id: None,
                admin_id: Some(stand.admin),
                comment: Some("обнуление".into()),
                idempotency_key: None,
            })
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.subscriptions()
            .set_autorenew(
                current.id,
                sn_domain::subscription::AutoRenewState {
                    enabled: true,
                    ..current.autorenew
                },
            )
            .await
            .unwrap();
    }
    let due = current.mirror.expire_at.unwrap() - Span::hours(2);
    stand.clock.set(due);
    services.autorenew().run_due(due).await.unwrap();
    assert_eq!(stand.twins.take(), vec![with("charge", SECOND_KEY)]);
    let charge = by_shop(&stand, Till::SECOND, "tc-").await;
    assert_eq!(charge.status, PaymentStatus::Paid);

    let removed = services
        .settings_ops()
        .remove_till(TWINS, true, stand.admin)
        .await
        .unwrap();
    assert!(removed.provider.second.is_none());
    assert!(!services.autorenew().has_saved_card(buyer).await.unwrap());
    stand.kit.db.cleanup().await;
}

async fn by_shop(stand: &Stand, till: Till, prefix: &str) -> Payment {
    let mut conn = stand.kit.services.store().conn().await.unwrap();
    let id: i64 = sqlx::query_scalar(
        "SELECT id FROM payments WHERE till = $1 AND provider_txid LIKE $2 || '%' ORDER BY id DESC LIMIT 1",
    )
    .bind(till.number())
    .bind(prefix)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    conn.payments().get(PaymentId(id)).await.unwrap()
}

#[tokio::test]
async fn вторая_касса_сохраняется_черновиком_а_включается_только_заполненной() {
    let Some(stand) = stand().await else { return };
    let ops = stand.kit.services.settings_ops();
    let draft = stand
        .till(TillUpdate {
            places: Some(places(true, true, false)),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!((draft.number, draft.enabled), (Till::SECOND, false));
    let refused = stand
        .till(TillUpdate {
            enabled: Some(true),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), TILL_INCOMPLETE);
    let buyer = client(&stand.kit.services, 2116).await;
    assert_eq!(stand.topup(buyer, Channel::Bot).await.till, Till::FIRST);

    stand.second(places(true, true, false)).await;
    let view = ops.provider(TWINS).unwrap().provider;
    let shown = serde_json::to_string(&view).unwrap();
    assert!(!shown.contains(FIRST_KEY) && !shown.contains(SECOND_KEY));
    let bot = stand.topup(buyer, Channel::Bot).await;
    assert_eq!(bot.till, Till::SECOND);
    assert_eq!(
        ops.till_usage(TWINS).await.unwrap(),
        TillUsage {
            invoices: 1,
            ..TillUsage::default()
        }
    );
    let kept = ops
        .remove_till(TWINS, false, stand.admin)
        .await
        .unwrap_err();
    assert_eq!(kept.code(), TILL_IN_USE);
    ops.remove_till(TWINS, true, stand.admin).await.unwrap();
    {
        let mut conn = stand.kit.services.store().conn().await.unwrap();
        let key = secret_keys::provider("twins.2", "secret");
        assert!(conn.secrets().get(&key).await.unwrap().is_none());
    }
    stand.twins.take();
    stand.kit.services.inbox().poll_payment(bot.id).await.ok();
    assert!(stand.twins.take().is_empty());
    assert_eq!(stand.now(bot.id).await.status, PaymentStatus::Pending);
    let next = stand.till(TillUpdate::default()).await.unwrap();
    assert_eq!(next.number, Till::SECOND.next());

    for id in [providers::CRYPTOPAY, KASSA] {
        ops.update_till(id, &TillUpdate::default(), stand.admin, &Permission::ALL)
            .await
            .unwrap();
    }
    let single = ops
        .update_till(
            providers::BALANCE,
            &TillUpdate::default(),
            stand.admin,
            &Permission::ALL,
        )
        .await;
    assert!(single.is_err());
    assert_eq!(TILL_UNSUPPORTED, "settings.till_unsupported");
    stand.kit.db.cleanup().await;
}
