use crate::error::{PaymentError, PaymentResult};
use crate::json::Json;
use crate::provider::*;
use crate::util;
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use sn_domain::money::{Amount, Currency};
use sn_domain::payment::{NoticeKind, providers};
use sn_domain::settings::SettingField;

const API: &str = "https://api.anore.cc";
const PREFIX: &str = "/api/v1";
const SHOP_ID: &str = "shop_id";
const API_KEY: &str = "api_key";
const API_SECRET: &str = "api_secret";
const WEBHOOK_SECRET: &str = "webhook_secret";
const LIVE_KEY: &str = "an_live_";
const TEST_KEY: &str = "an_test_";
const TEST_INVOICE: &str = "test:";
const KEY_MAX: usize = 512;
const DESCRIPTION_MAX: usize = 255;
const URL_MAX: usize = 2048;
const EXPIRES_MAX_SECONDS: i64 = 30 * 24 * 60 * 60;
const SBP: PayMethod = PayMethod::new("sbp", "СБП", "Через приложение банка");
const CARD: PayMethod = PayMethod::new("card", "Карта", "Банковская карта");
const YOOMONEY: PayMethod = PayMethod::new("yoomoney", "ЮMoney", "Из кошелька ЮMoney");
const CRYPTO: PayMethod = PayMethod::new("crypto", "Криптовалюта", "Перевод с криптокошелька");
const PAGE: PayMethod = PayMethod::new(
    "page",
    "Все способы",
    "Способ выбирается на странице оплаты",
);
const METHODS: [PayMethod; 5] = [SBP, CARD, YOOMONEY, CRYPTO, PAGE];
const LABEL: ClientLabel = ClientLabel {
    title: "Карта или СБП",
    hint: "Способ выбирается на странице оплаты",
};

pub fn signature(secret: &str, body: &[u8]) -> String {
    Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .map(|mac| hex::encode(mac.chain_update(body).finalize().into_bytes()))
        .unwrap_or_default()
}

fn verify(secret: &str, body: &[u8], header: &str) -> bool {
    let Ok(received) = hex::decode(header.trim()) else {
        return false;
    };
    Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .is_ok_and(|mac| mac.chain_update(body).verify_slice(&received).is_ok())
}

fn text<'a>(object: &'a Json, key: &str) -> Option<&'a str> {
    object
        .get(key)
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn flagged(value: Option<&Json>) -> bool {
    match value {
        None | Some(Json::Null) | Some(Json::Bool(false)) => false,
        Some(Json::Bool(true)) => true,
        Some(other) => !other
            .scalar_text()
            .is_some_and(|t| matches!(t.trim(), "" | "0" | "false")),
    }
}

fn shop_id(config: &ProviderConfig) -> PaymentResult<Option<i64>> {
    let given = match config.0.get(SHOP_ID) {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::String(raw)) => !raw.trim().is_empty(),
        Some(_) => true,
    };
    if !given {
        return Ok(None);
    }
    config
        .integer(SHOP_ID)
        .filter(|&id| id > 0)
        .map(Some)
        .ok_or_else(|| {
            PaymentError::NotConfigured("ID магазина Anore — целое число больше 0".into())
        })
}

fn account_key(key: &str) -> bool {
    key.starts_with(LIVE_KEY) || key.starts_with(TEST_KEY)
}

fn test_key(config: &ProviderConfig) -> bool {
    config
        .get(API_KEY)
        .is_some_and(|key| key.starts_with(TEST_KEY))
}

fn key_ok(value: &str) -> bool {
    value.len() <= KEY_MAX && value.bytes().all(|b| b.is_ascii_graphic())
}

fn foreign_shop(config: &ProviderConfig, body: &Json) -> bool {
    let Ok(Some(ours)) = shop_id(config) else {
        return false;
    };
    body.get("shopId")
        .and_then(Json::scalar_text)
        .is_some_and(|theirs| theirs.trim() != ours.to_string())
}

fn payment_id(body: &Json) -> PaymentResult<&str> {
    util::safe_id(text(body, "id").ok_or_else(|| util::bad("нет номера платежа Anore"))?)
}

fn money(body: &Json) -> PaymentResult<Amount> {
    let amount = util::json_amount(body.get("amount"), body.get("currency"))?;
    if amount.minor <= 0 || amount.currency.as_currency().is_none() {
        return Err(util::bad("сумма или валюта платежа Anore не подходит"));
    }
    Ok(amount)
}

fn reference(body: &Json, id: &str) -> PaymentRef {
    util::public_ref(text(body, "orderId"))
        .unwrap_or_else(|| PaymentRef::ProviderTxid(id.to_string()))
}

fn https(url: Option<String>) -> Option<String> {
    url.filter(|url| url.len() <= URL_MAX && util::is_https(url))
}

fn expires_at(body: &Json) -> Option<DateTime<Utc>> {
    body.get("expiresIn")
        .and_then(Json::scalar_text)
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .filter(|seconds| (1..=EXPIRES_MAX_SECONDS).contains(seconds))
        .map(|seconds| Utc::now() + Duration::seconds(seconds))
}

fn failure(reply: &util::Reply) -> PaymentError {
    let body = Json::parse(&reply.body);
    let message = body
        .as_ref()
        .and_then(|body| text(body, "message").or_else(|| text(body, "error")));
    reply.failure(message)
}

fn outcome(
    id: &str,
    event: &str,
    reference: PaymentRef,
    status: ProviderStatus,
    amount: Option<Amount>,
) -> WebhookOutcome {
    WebhookOutcome {
        event_key: format!("{id}:{event}"),
        payment: Some(reference),
        provider_txid: Some(id.to_string()),
        status,
        amount,
        saved_method: None,
        reply: WebhookReply::ok(),
        signal: None,
    }
}

fn ignored(event: &str, subject: &str) -> WebhookOutcome {
    util::skipped(
        format!("{event}:{}", util::clip(subject, 64)),
        None,
        None,
        WebhookReply::ok(),
    )
}

fn payment_outcome(body: &Json) -> PaymentResult<WebhookOutcome> {
    let id = payment_id(body)?;
    if flagged(body.get("test")) {
        return Ok(ignored("test", id));
    }
    let status = text(body, "status")
        .ok_or_else(|| util::bad("нет статуса платежа Anore"))?
        .to_ascii_lowercase();
    let status = util::clip(&status, 32);
    let reference = reference(body, id);
    let refused = body.get("paid").and_then(Json::as_bool) == Some(false);
    Ok(match status.as_str() {
        "paid" if !refused => outcome(
            id,
            "paid",
            reference,
            ProviderStatus::Paid,
            Some(money(body)?),
        ),
        "expired" | "canceled" | "cancelled" => {
            outcome(id, &status, reference, ProviderStatus::Canceled, None)
        }
        "written_off" if refused => outcome(id, &status, reference, ProviderStatus::Canceled, None),
        "failed" => outcome(id, &status, reference, ProviderStatus::Failed, None),
        "written_off" => outcome(
            id,
            &status,
            reference,
            ProviderStatus::Held,
            money(body).ok(),
        )
        .with_notice(
            NoticeKind::ManualCredit,
            format!(
                "У платежа {id} в Anore статус «written_off», поэтому панель не засчитывает его сама. \
                 Сверьте платёж в кабинете Anore и решите, зачислять ли оплату"
            ),
        ),
        _ => outcome(id, &status, reference, ProviderStatus::Pending, None),
    })
}

fn refund_notice(body: &Json, event: &str) -> WebhookOutcome {
    let id = text(body, "id").and_then(|id| util::safe_id(id).ok());
    let paid = text(body, "paymentId").and_then(|id| util::safe_id(id).ok());
    let order = util::public_ref(text(body, "orderId"));
    let subject = id.or(paid).or(text(body, "orderId")).unwrap_or_default();
    let mut skipped = ignored(event, subject);
    skipped.payment = order.or_else(|| {
        paid.or(id)
            .map(|id| PaymentRef::ProviderTxid(id.to_string()))
    });
    skipped.amount = money(body).ok();
    let sum = skipped
        .amount
        .map(|amount| format!(" на {}", util::amount_text(amount)))
        .unwrap_or_default();
    skipped.with_notice(
        NoticeKind::RefundReported,
        format!(
            "Anore сообщила о возврате{sum}. Сверьте его в кабинете Anore и отметьте у платежа: \
             «Вернуть» → «Уже вернули вне панели»"
        ),
    )
}

pub struct Anore {
    http: sn_egress::Http,
    api_base: String,
}

impl Default for Anore {
    fn default() -> Self {
        Self::new()
    }
}

impl Anore {
    pub fn new() -> Self {
        Self::with_api_base(API)
    }

    pub fn with_api_base(api_base: impl Into<String>) -> Self {
        Anore {
            http: http_client(providers::ANORE),
            api_base: api_base.into().trim_end_matches('/').to_string(),
        }
    }

    async fn call(
        &self,
        config: &ProviderConfig,
        method: reqwest::Method,
        path: &str,
        invoice: Option<(&Json, &str)>,
    ) -> PaymentResult<util::Reply> {
        let mut request = self
            .http
            .request(method, format!("{}{PREFIX}{path}", self.api_base))
            .bearer_auth(config.require(API_KEY)?)
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some((body, order)) = invoice {
            let body = body.to_bytes();
            if let Some(secret) = config.get(API_SECRET) {
                request = request.header("X-ZPay-Signature", signature(secret, &body));
            }
            request = request
                .header("Idempotency-Key", order)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body);
        }
        util::send(request).await
    }

    fn read(reply: &util::Reply) -> PaymentResult<Json> {
        if !reply.is_success() {
            return Err(failure(reply));
        }
        let body = reply.json()?;
        if body.get("success").and_then(Json::as_bool) == Some(false) {
            return Err(failure(reply));
        }
        Ok(body)
    }

    async fn payment(&self, config: &ProviderConfig, id: &str) -> PaymentResult<Json> {
        let id = util::safe_id(id.trim())?;
        let reply = self
            .call(
                config,
                reqwest::Method::GET,
                &format!("/payments/{id}"),
                None,
            )
            .await?;
        if reply.status == 404 {
            return Err(PaymentError::Rejected("платёж не найден в Anore".into()));
        }
        let body = Self::read(&reply)?;
        if payment_id(&body)? != id {
            return Err(util::bad("Anore вернула другой платёж"));
        }
        if foreign_shop(config, &body) {
            return Err(util::bad("Anore вернула платёж другого магазина"));
        }
        Ok(body)
    }

    async fn paid_notice(
        &self,
        config: &ProviderConfig,
        notice: &Json,
    ) -> PaymentResult<WebhookOutcome> {
        let checked = self.payment(config, payment_id(notice)?).await?;
        if let (Some(told), Some(known)) = (text(notice, "orderId"), text(&checked, "orderId"))
            && told != known
        {
            return Err(util::bad("номер заказа в уведомлении и в Anore не совпал"));
        }
        let outcome = payment_outcome(&checked)?;
        let settled = outcome.payment.is_none()
            || matches!(outcome.status, ProviderStatus::Paid | ProviderStatus::Held);
        if !settled {
            return Err(PaymentError::Rejected(format!(
                "Anore ещё не подтвердила оплату: статус «{}»",
                util::clip(text(&checked, "status").unwrap_or_default(), 32)
            )));
        }
        Ok(outcome)
    }
}

#[async_trait]
impl PaymentProvider for Anore {
    fn api_url(&self, _config: &ProviderConfig) -> Option<String> {
        Some(self.api_base.clone())
    }

    fn id(&self) -> &'static str {
        providers::ANORE
    }

    fn title(&self) -> &'static str {
        "Anore"
    }

    fn currencies(&self) -> &'static [Currency] {
        &[Currency::Rub, Currency::Usd]
    }

    fn client_label(&self, _currency: Currency, _config: &ProviderConfig) -> ClientLabel {
        LABEL
    }

    fn methods(&self, _currency: Currency) -> Vec<PayMethod> {
        METHODS.to_vec()
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::secret(
                API_KEY,
                "API-ключ",
                "Из кабинета Anore. С ключом an_test_… оплаты не засчитываются",
            ),
            SettingField::number(
                SHOP_ID,
                "ID магазина",
                "Число из кабинета Anore. Обязателен для ключей an_live_… и an_test_…, для ключа магазина оставьте пустым",
            ),
            SettingField::secret(
                WEBHOOK_SECRET,
                "Секрет вебхука",
                "Из настроек этого магазина в кабинете Anore, раздел «Вебхуки»",
            ),
            SettingField::secret(
                API_SECRET,
                "Секрет API-ключа",
                "Заполните, только если он задан у ключа в кабинете Anore: им подписываются запросы",
            )
            .optional(),
        ]
    }

    fn is_configured(&self, config: &ProviderConfig) -> bool {
        self.validate_settings(config).is_ok()
    }

    fn validate_settings(&self, config: &ProviderConfig) -> PaymentResult<()> {
        util::require_fields(&self.settings_schema(), config)?;
        for (key, title) in [
            (API_KEY, "API-ключ"),
            (WEBHOOK_SECRET, "Секрет вебхука"),
            (API_SECRET, "Секрет API-ключа"),
        ] {
            if config.get(key).is_some_and(|value| !key_ok(value)) {
                return Err(PaymentError::NotConfigured(format!(
                    "{title} Anore вставлен с лишними символами: нужны латинские буквы, цифры и знаки без пробелов"
                )));
            }
        }
        if config.get(WEBHOOK_SECRET).is_some_and(account_key) {
            return Err(PaymentError::NotConfigured(
                "в поле «Секрет вебхука» вставлен API-ключ Anore".into(),
            ));
        }
        if shop_id(config)?.is_none() && config.get(API_KEY).is_some_and(account_key) {
            return Err(PaymentError::NotConfigured(
                "для ключа an_live_… или an_test_… укажите ID магазина Anore".into(),
            ));
        }
        Ok(())
    }

    fn accepts_http_webhooks(&self) -> bool {
        true
    }

    async fn create_invoice(
        &self,
        config: &ProviderConfig,
        request: &InvoiceRequest,
    ) -> PaymentResult<Invoice> {
        let currency = request
            .amount
            .currency
            .as_currency()
            .filter(|currency| self.currencies().contains(currency))
            .ok_or_else(|| {
                PaymentError::UnsupportedCurrency(request.amount.currency.code().into())
            })?;
        let method = match request.method.as_deref() {
            None => None,
            Some(code) => Some(
                self.method(currency, code)
                    .ok_or_else(|| PaymentError::Rejected("этот способ оплаты недоступен".into()))?
                    .code,
            )
            .filter(|code| *code != PAGE.code),
        };
        let order = request.payment_public_id.to_string();
        let (kind, value) = match request.client.telegram_id.filter(|&id| id > 0) {
            Some(id) => ("telegram_id", id.to_string()),
            None => ("external_id", request.client.public_id.to_string()),
        };
        let mut body = Json::object([
            ("amount", Json::number(request.amount.units())),
            ("currency", Json::from(currency.code().to_ascii_lowercase())),
            (
                "description",
                Json::from(util::clip(&request.description, DESCRIPTION_MAX)),
            ),
            ("orderId", Json::from(order.clone())),
            (
                "user_identity",
                Json::object([("type", Json::from(kind)), ("value", Json::from(value))]),
            ),
        ]);
        if let Some(shop) = shop_id(config)? {
            body.push("shopId", Json::from(shop));
        }
        if let Some(code) = method {
            body.push("methods", Json::Array(vec![Json::from(code)]));
        }
        if let Some(url) = https(util::return_url(request)) {
            body.push("getbackurl", Json::from(url));
        }
        if let Some(url) = https(Some(request.webhook_url.clone())) {
            body.push("callbackUrl", Json::from(url));
        }
        let reply = self
            .call(
                config,
                reqwest::Method::POST,
                "/payments",
                Some((&body, &order)),
            )
            .await?;
        let parsed = Self::read(&reply)?;
        let id = payment_id(&parsed)?;
        if text(&parsed, "orderId").is_some_and(|known| known != order) {
            return Err(util::bad("Anore вернула счёт другого заказа"));
        }
        if foreign_shop(config, &parsed) {
            return Err(util::bad("Anore вернула счёт другого магазина"));
        }
        let billed = money(&parsed)?;
        if billed != request.amount {
            return Err(util::bad(format!(
                "Anore выставила счёт на {} вместо {}",
                util::amount_text(billed),
                util::amount_text(request.amount)
            )));
        }
        let pay_url = text(&parsed, "paymentUrl")
            .filter(|url| util::is_https(url))
            .ok_or_else(|| util::bad("Anore не вернула ссылку на оплату"))?;
        let test = test_key(config) || flagged(parsed.get("test"));
        Ok(Invoice {
            pay_url: pay_url.to_string(),
            external_id: Some(if test {
                format!("{TEST_INVOICE}{id}")
            } else {
                id.to_string()
            }),
            expires_at: expires_at(&parsed),
            payload: serde_json::json!({
                "id": id,
                "status": text(&parsed, "status"),
                "test": test,
                "method": method,
            }),
        })
    }

    async fn parse_webhook(
        &self,
        config: &ProviderConfig,
        request: &WebhookRequest,
    ) -> PaymentResult<WebhookOutcome> {
        let secret = config.require(WEBHOOK_SECRET)?;
        if request
            .route_suffix
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            return Err(util::bad(
                "у Anore один адрес уведомлений, без дополнительной части",
            ));
        }
        let signed = request
            .header("anore-signature")
            .ok_or(PaymentError::BadSignature)?;
        if !verify(secret, &request.body, signed) {
            return Err(PaymentError::BadSignature);
        }
        let body = Json::parse(&request.body).ok_or_else(|| util::bad("тело не JSON"))?;
        let event = text(&body, "event").ok_or_else(|| util::bad("нет события Anore"))?;
        let event = util::clip(&event.to_ascii_lowercase(), 64);
        let subject = text(&body, "id").unwrap_or_default();
        if flagged(body.get("test")) || test_key(config) {
            return Ok(ignored(&format!("test:{event}"), subject));
        }
        if foreign_shop(config, &body) {
            return Ok(ignored(&format!("shop:{event}"), subject));
        }
        let closed = |status: ProviderStatus| -> PaymentResult<WebhookOutcome> {
            let id = payment_id(&body)?;
            let name = event.trim_start_matches("payment.");
            Ok(outcome(id, name, reference(&body, id), status, None))
        };
        match event.as_str() {
            "payment.succeeded" => self.paid_notice(config, &body).await,
            "payment.expired" | "payment.canceled" | "payment.cancelled" => {
                closed(ProviderStatus::Canceled)
            }
            "payment.failed" => closed(ProviderStatus::Failed),
            "refund.succeeded" | "payment.refunded" => Ok(refund_notice(&body, &event)),
            _ => Ok(ignored(&event, subject)),
        }
    }

    async fn fetch_status(
        &self,
        config: &ProviderConfig,
        external_id: &str,
    ) -> PaymentResult<Option<WebhookOutcome>> {
        if external_id.starts_with(TEST_INVOICE) || test_key(config) {
            return Ok(None);
        }
        payment_outcome(&self.payment(config, external_id).await?).map(Some)
    }

    async fn check_connection(
        &self,
        config: &ProviderConfig,
        context: &CheckContext,
    ) -> ConnectionCheck {
        if let Err(err) = self.validate_settings(config) {
            return ConnectionCheck::failed(&err);
        }
        let shop = shop_id(config).ok().flatten();
        let path = match shop {
            Some(shop) => format!("/payments?limit=1&offset=0&shopId={shop}"),
            None => "/payments?limit=1&offset=0".to_string(),
        };
        let reply = match self.call(config, reqwest::Method::GET, &path, None).await {
            Ok(reply) => reply,
            Err(err) => return ConnectionCheck::failed(&err),
        };
        match reply.status {
            401 => {
                return ConnectionCheck::new(
                    CheckStatus::KeysRejected,
                    "Anore не приняла API-ключ",
                )
                .detail("Скопируйте ключ целиком из кабинета Anore или выпустите новый");
            }
            404 => {
                return ConnectionCheck::new(
                    CheckStatus::SettingsRejected,
                    "Anore не нашла магазин с таким ID",
                )
                .detail(
                    "Сверьте ID магазина в кабинете Anore: он должен относиться к этому же ключу",
                );
            }
            _ => {}
        }
        let list = match Self::read(&reply) {
            Ok(list) => list,
            Err(err) => return ConnectionCheck::failed(&err),
        };
        if list.get("payments").and_then(Json::as_array).is_none() {
            return ConnectionCheck::failed(&util::bad("в ответе Anore нет списка платежей"));
        }
        if foreign_shop(config, &list) {
            return ConnectionCheck::new(
                CheckStatus::SettingsRejected,
                "API-ключ Anore относится к другому магазину",
            );
        }
        let mut check = if test_key(config) {
            ConnectionCheck::ok("Тестовый API-ключ принят Anore").detail(
                "Ключ an_test_…: счета создаются тестовыми, и панель такие оплаты не засчитывает. Для приёма оплат вставьте рабочий ключ",
            )
        } else {
            ConnectionCheck::ok("API-ключ принят Anore")
        };
        check = match context.webhook_url.as_deref() {
            Some(url) if !util::is_https(url) => check.detail(format!(
                "Адрес уведомлений {url} начинается не с https://, поэтому панель не передаёт его Anore: включите HTTPS и укажите новый адрес панели в основных настройках"
            )),
            Some(url) => check.detail(format!(
                "Адрес уведомлений {url} панель передаёт с каждым счётом"
            )),
            None => check.detail(
                "Адрес панели не задан в основных настройках: Anore некуда присылать уведомления",
            ),
        };
        check.detail(
            "Секрет вебхука этим запросом не проверить: он проверяется на уведомлениях, итог виден в журнале уведомлений",
        )
    }
}

#[cfg(test)]
mod tests;
