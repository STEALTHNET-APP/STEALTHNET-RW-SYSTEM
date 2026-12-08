use crate::error::{PaymentError, PaymentResult};
use crate::json::Json;
use crate::provider::*;
use crate::util;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use sn_domain::money::{Amount, Currency, PayCurrency};
use sn_domain::payment::{NoticeKind, providers};
use sn_domain::settings::SettingField;

const API: &str = "https://api.rivarapay.io";
const PREFIX: &str = "/api/v1";
const API_KEY: &str = "api_key";
const WEBHOOK_SECRET: &str = "webhook_secret";
const LIVE_PREFIX: &str = "live_";
const TEST_PREFIX: &str = "test_";
const KEY_MAX: usize = 512;
const EMAIL_MAX: usize = 254;
const DESCRIPTION_MAX: usize = 500;
const RETURN_MAX: usize = 512;
const REASON_MAX: usize = 240;
const WINDOW_SECONDS: i64 = 300;
const DRIFT_WARN_SECONDS: i64 = 60;
const CANCEL_REASON: &str = "Счёт отменён в панели";
const SBP: PayMethod = PayMethod::new("sbp", "СБП", "Через приложение банка");
const CARD: PayMethod = PayMethod::new("card", "Карта", "Карты российских банков");
const INTL_CARD: PayMethod =
    PayMethod::new("intl_card", "Иностранная карта", "Карты зарубежных банков");
const CRYPTO: PayMethod = PayMethod::new("crypto", "Криптовалюта", "Перевод с криптокошелька");
const PAGE: PayMethod = PayMethod::new(
    "page",
    "Все способы",
    "Способ выбирается на странице оплаты",
);
const CHANNELS: [(PayMethod, Option<&str>); 5] = [
    (SBP, Some("SBP")),
    (CARD, Some("CARD_RU")),
    (INTL_CARD, Some("CARD_INTERNATIONAL")),
    (CRYPTO, Some("CRYPTO")),
    (PAGE, None),
];
const LABEL: ClientLabel = ClientLabel {
    title: "Карта или СБП",
    hint: "Способ выбирается на странице оплаты",
};

pub fn signature(secret: &str, sent: &str, body: &[u8]) -> String {
    signer(secret, sent, body)
        .map(|mac| hex::encode(mac.finalize().into_bytes()))
        .unwrap_or_default()
}

fn signer(secret: &str, sent: &str, body: &[u8]) -> Option<Hmac<Sha256>> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).ok()?;
    mac.update(sent.as_bytes());
    mac.update(b".");
    mac.update(body);
    Some(mac)
}

fn verify(secret: &str, sent: &str, body: &[u8], header: &str) -> bool {
    let Ok(expected) = hex::decode(header.trim()) else {
        return false;
    };
    signer(secret, sent, body).is_some_and(|mac| mac.verify_slice(&expected).is_ok())
}

fn sent_at(raw: &str) -> Option<DateTime<Utc>> {
    if raw.is_empty() || raw.len() > 12 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    DateTime::from_timestamp(raw.parse().ok()?, 0)
}

fn minutes(seconds: i64) -> i64 {
    (seconds.abs() + 59) / 60
}

fn fresh(raw: &str, now: DateTime<Utc>) -> PaymentResult<()> {
    let sent =
        sent_at(raw).ok_or_else(|| util::bad("время отправки в X-Timestamp не разобрано"))?;
    let drift = now.signed_duration_since(sent).num_seconds();
    if drift.abs() <= WINDOW_SECONDS {
        return Ok(());
    }
    let window = WINDOW_SECONDS / 60;
    Err(util::bad(if drift > 0 {
        format!(
            "отправлено {} мин назад, а принимаются уведомления не старше {window} мин: \
             это повтор старого уведомления или часы сервера панели спешат",
            minutes(drift)
        )
    } else {
        format!(
            "время отправки на {} мин впереди часов сервера панели: часы сервера отстают",
            minutes(drift)
        )
    }))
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
        Some(Json::Bool(flag)) => *flag,
        Some(other) => other
            .scalar_text()
            .is_some_and(|t| t.trim() == "1" || t.trim().eq_ignore_ascii_case("true")),
        None => false,
    }
}

fn money(value: Option<&Json>) -> PaymentResult<Amount> {
    let value = value
        .filter(|v| !matches!(v, Json::Null))
        .ok_or_else(|| util::bad("нет суммы"))?;
    let currency =
        util::pay_currency(text(value, "currency").ok_or_else(|| util::bad("нет валюты"))?)?;
    let minor = value
        .get("amount")
        .and_then(Json::scalar_text)
        .map(str::trim)
        .filter(|raw| !raw.is_empty() && raw.len() <= 18 && raw.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|raw| raw.parse::<i64>().ok())
        .ok_or_else(|| util::bad("сумма не разобрана"))?;
    Ok(Amount::new(minor, currency))
}

fn key_ok(value: &str) -> bool {
    value.len() <= KEY_MAX && value.bytes().all(|b| b.is_ascii_graphic())
}

fn test_key(config: &ProviderConfig) -> bool {
    config
        .get(API_KEY)
        .is_some_and(|k| k.starts_with(TEST_PREFIX))
}

fn channel(chosen: Option<&str>) -> PaymentResult<Option<&'static str>> {
    match chosen {
        None => Ok(None),
        Some(code) => CHANNELS
            .iter()
            .find(|(method, _)| method.code == code)
            .map(|(_, wire)| *wire)
            .ok_or_else(|| PaymentError::Rejected("этот способ оплаты недоступен".into())),
    }
}

fn buyer_email(request: &InvoiceRequest) -> String {
    if let Some(email) =
        util::client_email(request).filter(|e| e.is_ascii() && e.len() <= EMAIL_MAX)
    {
        return email.to_string();
    }
    if let Some(telegram) = request.client.telegram_id.filter(|id| *id > 0) {
        return format!("{telegram}@telegram.org");
    }
    let host = reqwest::Url::parse(&request.webhook_url)
        .ok()
        .and_then(|url| url.domain().map(str::to_ascii_lowercase))
        .filter(|host| host.contains('.'))
        .unwrap_or_else(|| "telegram.org".into());
    format!("client{}@{host}", request.client.client_id.0)
}

fn identity(request: &InvoiceRequest, email: &str) -> Json {
    match request.client.telegram_id.filter(|id| *id > 0) {
        Some(telegram) => Json::object([
            ("type", Json::from("telegram_id")),
            ("value", Json::from(telegram.to_string())),
        ]),
        None => Json::object([("type", Json::from("email")), ("value", Json::from(email))]),
    }
}

fn back_url(request: &InvoiceRequest) -> Option<String> {
    util::return_url(request).filter(|url| util::is_https(url) && url.len() <= RETURN_MAX)
}

struct Problem {
    code: String,
    message: Option<String>,
    details: Option<Json>,
}

fn problem(reply: &util::Reply) -> Option<Problem> {
    let parsed = Json::parse(&reply.body)?;
    let error = parsed.get("error")?;
    Some(Problem {
        code: text(error, "code").unwrap_or_default().to_ascii_uppercase(),
        message: text(error, "message").map(|m| util::clip(m, 200)),
        details: error.get("details").cloned(),
    })
}

fn rubles(details: Option<&Json>, key: &str) -> Option<String> {
    let raw = details?.get(key)?.scalar_text()?.trim();
    let minor = raw.parse::<i64>().ok().filter(|m| *m >= 0)?;
    Some(util::amount_text(Amount::new(minor, PayCurrency::Rub)))
}

fn out_of_range(details: Option<&Json>) -> String {
    let limit = rubles(details, "limit");
    let bound = details.and_then(|d| text(d, "bound"));
    let method = details.and_then(|d| text(d, "method")).is_some();
    match (bound, limit) {
        (Some("min"), Some(limit)) if method => {
            format!("этот способ оплаты RivaraPay принимает от {limit}")
        }
        (Some("max"), Some(limit)) if method => {
            format!("этот способ оплаты RivaraPay принимает до {limit}")
        }
        (Some("min"), Some(limit)) => {
            format!("сумма меньше минимальной для магазина RivaraPay: {limit}")
        }
        (Some("max"), Some(limit)) => {
            format!("сумма больше максимальной для магазина RivaraPay: {limit}")
        }
        (Some("maxDailyAmount"), _) => {
            "исчерпан дневной лимит суммы платежей магазина RivaraPay".into()
        }
        (Some("maxDailyCount"), _) => {
            "исчерпан дневной лимит числа платежей магазина RivaraPay".into()
        }
        _ => "сумма вне лимитов магазина RivaraPay".into(),
    }
}

fn failure(reply: &util::Reply) -> PaymentError {
    let found = problem(reply);
    let code = found.as_ref().map(|p| p.code.as_str()).unwrap_or_default();
    let message = found.as_ref().and_then(|p| p.message.clone());
    let details = found.as_ref().and_then(|p| p.details.as_ref());
    let known = match (reply.status, code) {
        (401, _) => Some(util::KEYS_REFUSED.to_string()),
        (403, _) => Some(
            "у API-ключа RivaraPay нет нужного права: выпустите ключ с правами payments:read и payments:write"
                .into(),
        ),
        (429 | 500..=599, _) => None,
        (_, "AMOUNT_OUT_OF_RANGE") => Some(out_of_range(details)),
        (_, "MERCHANT_NOT_ACTIVE") => Some("магазин RivaraPay не активен".into()),
        (_, "PAYMENT_METHOD_UNAVAILABLE" | "PROVIDER_UNAVAILABLE") => {
            Some("в магазине RivaraPay не подключён этот способ оплаты".into())
        }
        (_, "CURRENCY_NOT_SUPPORTED") => Some("RivaraPay не принимает рубли в этом магазине".into()),
        (_, "CONFLICT") => Some("в RivaraPay уже есть счёт с этим номером заказа".into()),
        (_, "IDEMPOTENCY_IN_PROGRESS") => {
            Some("RivaraPay ещё обрабатывает такой же запрос, повторите позже".into())
        }
        (_, "IDEMPOTENCY_KEY_REUSED") => {
            Some("RivaraPay уже получила другой запрос с этим номером, повторите действие".into())
        }
        (_, "INVALID_STATE_TRANSITION") => {
            Some("RivaraPay не может сделать это в текущем статусе платежа".into())
        }
        _ => None,
    };
    match (reply.status, known) {
        (429 | 500..=599, _) => PaymentError::Http {
            status: reply.status,
        },
        (_, Some(known)) => PaymentError::Rejected(known),
        _ => reply.failure(message.as_deref()),
    }
}

fn refund_failure(reply: &util::Reply) -> PaymentError {
    let found = problem(reply);
    let details = found.as_ref().and_then(|p| p.details.as_ref());
    match (reply.status, found.as_ref().map(|p| p.code.as_str())) {
        (404, _) => PaymentError::Rejected("платёж не найден в RivaraPay".into()),
        (_, Some("AMOUNT_OUT_OF_RANGE")) => {
            PaymentError::Rejected(match rubles(details, "remaining") {
                Some(remaining) => {
                    format!("в RivaraPay по этому платежу можно вернуть не больше {remaining}")
                }
                None => "RivaraPay не приняла сумму возврата: она больше остатка платежа".into(),
            })
        }
        (_, Some("INSUFFICIENT_BALANCE")) => {
            PaymentError::Rejected(match rubles(details, "available") {
                Some(available) => format!(
                    "на балансе RivaraPay не хватает денег на возврат: доступно {available}"
                ),
                None => "на балансе RivaraPay не хватает денег на возврат".into(),
            })
        }
        (_, Some("INVALID_STATE_TRANSITION")) => PaymentError::Rejected(
            "RivaraPay возвращает деньги только по оплаченному платежу".into(),
        ),
        _ => failure(reply),
    }
}

fn test_intent(intent: &Json) -> bool {
    intent.get("livemode").and_then(Json::as_bool) == Some(false)
}

fn intent_outcome(intent: &Json) -> PaymentResult<WebhookOutcome> {
    let id = util::safe_id(text(intent, "id").ok_or_else(|| util::bad("нет id платежа"))?)?;
    let status = text(intent, "status")
        .ok_or_else(|| util::bad("нет статуса платежа"))?
        .to_ascii_uppercase();
    let status = util::clip(&status, 32);
    let reference = util::public_ref(text(intent, "merchantOrderId"))
        .or_else(|| Some(PaymentRef::ProviderTxid(id.to_string())));
    if test_intent(intent) {
        return Ok(util::skipped(
            format!("{id}:{}:test", status.to_ascii_lowercase()),
            reference,
            Some(id.to_string()),
            WebhookReply::ok(),
        ));
    }
    let amount = money(intent.get("amount"));
    let outcome =
        |event_key: String, state: ProviderStatus, amount: Option<Amount>| WebhookOutcome {
            event_key,
            payment: reference.clone(),
            provider_txid: Some(id.to_string()),
            status: state,
            amount,
            saved_method: None,
            reply: WebhookReply::ok(),
            signal: None,
        };
    Ok(match status.as_str() {
        "SUCCEEDED" => outcome(format!("{id}:paid"), ProviderStatus::Paid, Some(amount?)),
        "FAILED" => outcome(format!("{id}:failed"), ProviderStatus::Failed, amount.ok()),
        "CANCELED" | "EXPIRED" => outcome(
            format!("{id}:{}", status.to_ascii_lowercase()),
            ProviderStatus::Canceled,
            amount.ok(),
        ),
        "REFUNDED" | "PARTIALLY_REFUNDED" => {
            let paid = amount?;
            let back = money(intent.get("refunded"))
                .ok()
                .filter(|a| a.minor > 0 && a.currency == paid.currency)
                .unwrap_or(paid);
            outcome(
                format!("{id}:returned:{}", back.minor),
                ProviderStatus::Pending,
                Some(back),
            )
            .with_notice(
                NoticeKind::RefundReported,
                format!(
                    "По платежу {id} RivaraPay уже вернула {} из {}, поэтому панель не засчитывает его сама. \
                     Если оплата ещё не засчитана, сверьте платёж в кабинете RivaraPay",
                    util::amount_text(back),
                    util::amount_text(paid)
                ),
            )
        }
        other => outcome(
            format!("{id}:{}", other.to_ascii_lowercase()),
            ProviderStatus::Pending,
            None,
        ),
    })
}

fn unconfirmed(intent: &Json) -> PaymentError {
    PaymentError::Rejected(format!(
        "RivaraPay ещё не подтвердила оплату: статус «{}»",
        util::clip(text(intent, "status").unwrap_or_default(), 32)
    ))
}

fn closed_notice(
    body: &Json,
    id: &str,
    reference: Option<PaymentRef>,
    status: &str,
) -> WebhookOutcome {
    WebhookOutcome {
        event_key: format!("{id}:{status}"),
        payment: reference.or_else(|| Some(PaymentRef::ProviderTxid(id.to_string()))),
        provider_txid: Some(id.to_string()),
        status: ProviderStatus::Canceled,
        amount: util::json_amount(body.get("amount"), body.get("currency")).ok(),
        saved_method: None,
        reply: WebhookReply::ok(),
        signal: None,
    }
}

fn refund_notice(
    body: &Json,
    payment: Option<&str>,
    reference: Option<PaymentRef>,
) -> PaymentResult<WebhookOutcome> {
    let refund = util::safe_id(text(body, "refund_id").ok_or_else(|| util::bad("нет refund_id"))?)?;
    let status = text(body, "status")
        .ok_or_else(|| util::bad("нет status"))?
        .to_ascii_lowercase();
    let status = util::clip(&status, 32);
    let reference = reference.or_else(|| payment.map(|p| PaymentRef::ProviderTxid(p.to_string())));
    let Some(reference) = reference else {
        if text(body, "order_id").is_some() {
            return Ok(util::skipped(
                format!("refund:{refund}:{status}"),
                None,
                None,
                WebhookReply::ok(),
            ));
        }
        return Err(util::bad("нет order_id"));
    };
    let outcome = |state: ProviderStatus, amount: Option<Amount>| WebhookOutcome {
        event_key: format!("refund:{refund}"),
        payment: Some(reference.clone()),
        provider_txid: payment.map(str::to_string),
        status: state,
        amount,
        saved_method: None,
        reply: WebhookReply::ok(),
        signal: None,
    };
    let amount = util::json_amount(body.get("amount"), body.get("currency"));
    Ok(match status.as_str() {
        "succeeded" | "refunded" => {
            let refunded = amount?;
            outcome(
                ProviderStatus::PartiallyRefunded { refunded },
                Some(refunded),
            )
        }
        "failed" => outcome(ProviderStatus::RefundDeclined, amount.ok()),
        _ => util::skipped(
            format!("refund:{refund}:{status}"),
            Some(reference),
            payment.map(str::to_string),
            WebhookReply::ok(),
        ),
    })
}

struct Answer {
    reply: util::Reply,
    date: Option<DateTime<Utc>>,
}

pub struct RivaraPay {
    http: sn_egress::Http,
    api_base: String,
}

impl Default for RivaraPay {
    fn default() -> Self {
        Self::new()
    }
}

impl RivaraPay {
    pub fn new() -> Self {
        Self::with_api_base(API)
    }

    pub fn with_api_base(api_base: impl Into<String>) -> Self {
        RivaraPay {
            http: http_client(providers::RIVARAPAY),
            api_base: api_base.into().trim_end_matches('/').to_string(),
        }
    }

    async fn call(
        &self,
        config: &ProviderConfig,
        method: reqwest::Method,
        path: &str,
        body: Option<&Json>,
        idempotency: Option<&str>,
    ) -> PaymentResult<Answer> {
        let key = config.require(API_KEY)?;
        let mut request = self
            .http
            .request(method, format!("{}{PREFIX}{path}", self.api_base))
            .header("X-API-Key", key)
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(idempotency) = idempotency {
            request = request.header("Idempotency-Key", idempotency);
        }
        if let Some(body) = body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body.to_bytes());
        }
        let response = request.send().await.map_err(PaymentError::transport)?;
        let status = response.status().as_u16();
        let date = response
            .headers()
            .get(reqwest::header::DATE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| DateTime::parse_from_rfc2822(v.trim()).ok())
            .map(|d| d.with_timezone(&Utc));
        let body = response.bytes().await.map_err(PaymentError::transport)?;
        Ok(Answer {
            reply: util::Reply { status, body },
            date,
        })
    }

    async fn intent(&self, config: &ProviderConfig, id: &str) -> PaymentResult<Option<Json>> {
        let id = util::safe_id(id.trim())?;
        let reply = self
            .call(
                config,
                reqwest::Method::GET,
                &format!("/payment-intents/{id}"),
                None,
                None,
            )
            .await?
            .reply;
        if reply.status == 404 {
            return Ok(None);
        }
        if !reply.is_success() {
            return Err(failure(&reply));
        }
        let parsed = reply.json()?;
        if text(&parsed, "id") != Some(id) {
            return Err(util::bad("RivaraPay вернула другой платёж"));
        }
        Ok(Some(parsed))
    }

    async fn paid_notice(
        &self,
        config: &ProviderConfig,
        body: &Json,
        id: &str,
    ) -> PaymentResult<WebhookOutcome> {
        let intent = self
            .intent(config, id)
            .await?
            .ok_or_else(|| util::bad("RivaraPay не знает платёж из уведомления"))?;
        if text(&intent, "merchantOrderId") != text(body, "order_id") {
            return Err(util::bad(
                "номер заказа в уведомлении и в RivaraPay не совпал",
            ));
        }
        let outcome = intent_outcome(&intent)?;
        let settled = test_intent(&intent)
            || outcome.status == ProviderStatus::Paid
            || outcome.signal.is_some();
        if !settled {
            return Err(unconfirmed(&intent));
        }
        Ok(outcome)
    }
}

#[async_trait]
impl PaymentProvider for RivaraPay {
    fn api_url(&self, _config: &ProviderConfig) -> Option<String> {
        Some(self.api_base.clone())
    }

    fn id(&self) -> &'static str {
        providers::RIVARAPAY
    }

    fn title(&self) -> &'static str {
        "RivaraPay"
    }

    fn currencies(&self) -> &'static [Currency] {
        &[Currency::Rub]
    }

    fn client_label(&self, _currency: Currency, _config: &ProviderConfig) -> ClientLabel {
        LABEL
    }

    fn methods(&self, currency: Currency) -> Vec<PayMethod> {
        match currency {
            Currency::Rub => CHANNELS.iter().map(|(method, _)| *method).collect(),
            Currency::Usd => Vec::new(),
        }
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::secret(
                API_KEY,
                "API-ключ",
                "Выпускается в кабинете RivaraPay: ключ вида live_…, показывается один раз; нужны права payments:read и payments:write. С тестовым ключом test_… счета тестовые и панель их не засчитывает",
            ),
            SettingField::secret(
                WEBHOOK_SECRET,
                "Секрет вебхука",
                "В кабинете RivaraPay добавьте адрес уведомлений панели и вставьте сюда секрет этого адреса. По нему панель проверяет, что уведомление прислала RivaraPay",
            ),
        ]
    }

    fn is_configured(&self, config: &ProviderConfig) -> bool {
        self.validate_settings(config).is_ok()
    }

    fn validate_settings(&self, config: &ProviderConfig) -> PaymentResult<()> {
        util::require_fields(&self.settings_schema(), config)?;
        for (key, title) in [(API_KEY, "API-ключ"), (WEBHOOK_SECRET, "Секрет вебхука")]
        {
            if !config.get(key).is_some_and(key_ok) {
                return Err(PaymentError::NotConfigured(format!(
                    "{title} RivaraPay вставлен с лишними символами: нужны латинские буквы, цифры и знаки без пробелов"
                )));
            }
        }
        if !config
            .get(API_KEY)
            .is_some_and(|k| k.starts_with(LIVE_PREFIX) || k.starts_with(TEST_PREFIX))
        {
            return Err(PaymentError::NotConfigured(
                "API-ключ RivaraPay начинается с live_ или test_: возможно, в это поле попал секрет вебхука".into(),
            ));
        }
        Ok(())
    }

    fn accepts_http_webhooks(&self) -> bool {
        true
    }

    fn supports_refunds(&self) -> bool {
        true
    }

    async fn create_invoice(
        &self,
        config: &ProviderConfig,
        request: &InvoiceRequest,
    ) -> PaymentResult<Invoice> {
        util::require_currency(request.amount, PayCurrency::Rub)?;
        let wire = channel(request.method.as_deref())?;
        let order = request.payment_public_id.to_string();
        let email = buyer_email(request);
        let mut body = Json::object([
            ("amount", Json::number(request.amount.units())),
            ("currency", Json::from("RUB")),
            ("customerEmail", Json::from(email.clone())),
            ("userIdentity", identity(request, &email)),
            ("merchantOrderId", Json::from(order.clone())),
            (
                "description",
                Json::from(util::clip(&request.description, DESCRIPTION_MAX)),
            ),
        ]);
        if let Some(code) = wire {
            body.push("allowedMethods", Json::Array(vec![Json::from(code)]));
        }
        if let Some(url) = back_url(request) {
            body.push("returnUrl", Json::from(url));
        }
        let reply = self
            .call(
                config,
                reqwest::Method::POST,
                "/payment-intents",
                Some(&body),
                Some(&order),
            )
            .await?
            .reply;
        if !reply.is_success() {
            return Err(failure(&reply));
        }
        let parsed = reply.json()?;
        let id = util::safe_id(
            text(&parsed, "id").ok_or_else(|| util::bad("RivaraPay не вернула номер платежа"))?,
        )?;
        if text(&parsed, "merchantOrderId").is_some_and(|o| o != order) {
            return Err(util::bad("RivaraPay вернула платёж другого заказа"));
        }
        let billed = money(parsed.get("amount"))?;
        if billed != request.amount {
            return Err(util::bad(format!(
                "RivaraPay выставила счёт на {} вместо {}",
                util::amount_text(billed),
                util::amount_text(request.amount)
            )));
        }
        let pay_url = text(&parsed, "checkoutUrl")
            .filter(|u| util::is_https(u))
            .ok_or_else(|| util::bad("RivaraPay не вернула ссылку на оплату"))?;
        Ok(Invoice {
            pay_url: pay_url.to_string(),
            external_id: Some(id.to_string()),
            expires_at: None,
            payload: serde_json::json!({
                "id": id,
                "status": text(&parsed, "status"),
                "livemode": parsed.get("livemode").and_then(Json::as_bool),
                "method": wire,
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
                "у RivaraPay один адрес уведомлений, без дополнительной части",
            ));
        }
        let (Some(sent), Some(signed)) =
            (request.header("x-timestamp"), request.header("x-signature"))
        else {
            return Err(PaymentError::BadSignature);
        };
        let sent = sent.trim();
        if !verify(secret, sent, &request.body, signed) {
            return Err(PaymentError::BadSignature);
        }
        fresh(sent, Utc::now())?;
        let body = Json::parse(&request.body).ok_or_else(|| util::bad("тело не JSON"))?;
        let event = text(&body, "event_type")
            .or_else(|| {
                request
                    .header("x-event-type")
                    .map(str::trim)
                    .filter(|e| !e.is_empty())
            })
            .ok_or_else(|| util::bad("нет event_type"))?;
        let event = util::clip(&event.to_ascii_lowercase(), 64);
        let payment = text(&body, "payment_id").map(util::safe_id).transpose()?;
        let reference = util::public_ref(text(&body, "order_id"));
        let subject = ["payment_id", "refund_id", "payout_id"]
            .iter()
            .find_map(|key| text(&body, key))
            .map(|s| util::clip(s, 64))
            .unwrap_or_default();
        if flagged(body.get("test")) {
            return Ok(util::skipped(
                format!("{event}:{subject}:test"),
                None,
                None,
                WebhookReply::ok(),
            ));
        }
        match event.as_str() {
            "payment.paid" => {
                let id = payment.ok_or_else(|| util::bad("нет payment_id"))?;
                self.paid_notice(config, &body, id).await
            }
            "payment.canceled" | "payment.expired" => {
                let id = payment.ok_or_else(|| util::bad("нет payment_id"))?;
                let status = event.trim_start_matches("payment.");
                Ok(closed_notice(&body, id, reference, status))
            }
            "payment.refunded" => refund_notice(&body, payment, reference),
            _ => Ok(util::skipped(
                format!("{event}:{subject}"),
                None,
                None,
                WebhookReply::ok(),
            )),
        }
    }

    async fn fetch_status(
        &self,
        config: &ProviderConfig,
        external_id: &str,
    ) -> PaymentResult<Option<WebhookOutcome>> {
        match self.intent(config, external_id).await? {
            Some(intent) => intent_outcome(&intent).map(Some),
            None => Err(PaymentError::Rejected(
                "платёж не найден в RivaraPay".into(),
            )),
        }
    }

    async fn cancel_invoice(
        &self,
        config: &ProviderConfig,
        invoice: &IssuedInvoice<'_>,
    ) -> PaymentResult<()> {
        let id = invoice
            .external_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| util::bad("нет номера платежа RivaraPay"))?;
        let id = util::safe_id(id)?;
        let reply = self
            .call(
                config,
                reqwest::Method::POST,
                &format!("/payment-intents/{id}/cancel"),
                Some(&Json::object([("reason", Json::from(CANCEL_REASON))])),
                None,
            )
            .await?
            .reply;
        if reply.is_success() {
            Ok(())
        } else {
            Err(failure(&reply))
        }
    }

    async fn refund(
        &self,
        config: &ProviderConfig,
        request: &RefundRequest,
    ) -> PaymentResult<RefundOutcome> {
        util::require_currency(request.amount, PayCurrency::Rub)?;
        let id = util::safe_id(request.provider_txid.trim())
            .map_err(|_| PaymentError::Rejected("у платежа нет номера в RivaraPay".into()))?;
        let mut body = Json::object([("amount", Json::number(request.amount.units()))]);
        if let Some(reason) = request
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
        {
            body.push("reason", Json::from(util::clip(reason, REASON_MAX)));
        }
        let reply = self
            .call(
                config,
                reqwest::Method::POST,
                &format!("/payment-intents/{id}/refunds"),
                Some(&body),
                Some(&request.key.to_string()),
            )
            .await?
            .reply;
        if !reply.is_success() {
            return Err(refund_failure(&reply));
        }
        let parsed = reply.json()?;
        let refund = util::safe_id(
            text(&parsed, "id").ok_or_else(|| util::bad("RivaraPay не вернула номер возврата"))?,
        )?;
        let completed = match text(&parsed, "status")
            .map(str::to_ascii_uppercase)
            .as_deref()
        {
            Some("SUCCEEDED") => true,
            Some("FAILED") => {
                return Err(PaymentError::Rejected("RivaraPay отклонила возврат".into()));
            }
            _ => false,
        };
        Ok(RefundOutcome {
            provider_refund_id: Some(refund.to_string()),
            completed,
        })
    }

    async fn check_connection(
        &self,
        config: &ProviderConfig,
        context: &CheckContext,
    ) -> ConnectionCheck {
        let answer = match self
            .call(
                config,
                reqwest::Method::GET,
                "/payment-intents?limit=1",
                None,
                None,
            )
            .await
        {
            Ok(answer) => answer,
            Err(err) => return ConnectionCheck::failed(&err),
        };
        let reply = &answer.reply;
        match reply.status {
            401 => {
                return ConnectionCheck::new(
                    CheckStatus::KeysRejected,
                    "RivaraPay не приняла API-ключ",
                )
                .detail(
                    "Ключ выпускается в кабинете RivaraPay и показывается один раз: если он потерян, выпустите новый",
                );
            }
            403 => {
                return ConnectionCheck::new(
                    CheckStatus::SettingsRejected,
                    "У API-ключа RivaraPay нет права читать платежи (payments:read)",
                )
                .detail("Выпустите ключ с правами payments:read и payments:write");
            }
            _ if !reply.is_success() => return ConnectionCheck::failed(&failure(reply)),
            _ => {}
        }
        match reply.json() {
            Ok(list) if list.get("data").and_then(Json::as_array).is_some() => {}
            Ok(_) => {
                return ConnectionCheck::failed(&util::bad(
                    "в ответе RivaraPay нет списка платежей",
                ));
            }
            Err(err) => return ConnectionCheck::failed(&err),
        }
        let test = test_key(config);
        let mut check = ConnectionCheck::ok(if test {
            "Тестовый API-ключ принят RivaraPay"
        } else {
            "API-ключ принят RivaraPay"
        })
        .detail(
            "Для счетов и возвратов ключу нужно ещё право payments:write: этим запросом его не проверить",
        );
        if test {
            check = check.detail(
                "Ключ test_…: счета создаются тестовыми, деньги не списываются, и панель такие оплаты не засчитывает. Для приёма оплат вставьте боевой ключ live_…",
            );
        }
        check = match context.webhook_url.as_deref() {
            Some(url) => check.detail(format!(
                "В кабинете RivaraPay добавьте адрес уведомлений {url} с событиями payment.paid, payment.canceled, payment.expired и payment.refunded и вставьте секрет этого адреса в поле «Секрет вебхука»"
            )),
            None => check.detail(
                "Адрес панели не задан в основных настройках: RivaraPay некуда присылать уведомления",
            ),
        };
        if let Some(date) = answer.date {
            let drift = Utc::now().signed_duration_since(date).num_seconds();
            if drift.abs() > DRIFT_WARN_SECONDS {
                check = check.detail(format!(
                    "Часы сервера панели расходятся с RivaraPay на {} с. Уведомления, которые разошлись с часами панели больше чем на {} минут, отклоняются — сверьте время на сервере",
                    drift.abs(),
                    WINDOW_SECONDS / 60
                ));
            }
        }
        check.detail(
            "Секрет вебхука этим запросом не проверить: он проверяется на уведомлениях, итог виден в журнале уведомлений",
        )
    }
}

#[cfg(test)]
mod tests;
