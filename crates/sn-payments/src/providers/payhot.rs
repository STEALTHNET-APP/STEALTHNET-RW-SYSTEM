use crate::api_address::{API_URL, ApiAddress};
use crate::error::{PaymentError, PaymentResult};
use crate::json::Json;
use crate::payer_phone::PayerPhone;
use crate::provider::*;
use crate::util;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use sn_domain::money::{Amount, Currency, PayCurrency};
use sn_domain::payment::{NoticeKind, providers};
use sn_domain::settings::SettingField;
use uuid::Uuid;

const BRAND: &str = "PayHot";
const ADDRESS: ApiAddress = ApiAddress::new("https://app.pay.hot");
const RESERVE: &str = "https://gapi.pay.hot";
const API_KEY: &str = "api_key";
const WEBHOOK_SECRET: &str = "webhook_secret";
const PREVIOUS_SECRET: &str = "previous_webhook_secret";
const KEY_PREFIX: &str = "phk_";
const TEST_PREFIX: &str = "phk_test_";
const SECRET_PREFIX: &str = "whsec_";
const VALUE_MAX: usize = 512;
const RETURN_MAX: usize = 2048;
const WINDOW_SECONDS: i64 = 5 * 60;
const DRIFT_WARN_SECONDS: i64 = 60;
const STAMP_DIGITS: usize = 12;
const SIGNATURE_HEADER: &str = "payhot-signature";
const LIVE_PAYMENTS: &str = "/api/v2/payments";
const SANDBOX_PAYMENTS: &str = "/api/v2/sandbox/payments";
const RATES: &str = "/api/v2/exchange-rates?purpose=presentment";
const CRYPTO_CODE: &str = "crypto";
const WHERE_KEY: &str = "API-ключ выпускается в кабинете PayHot в настройках проекта, нужна группа прав «Платежи». Рабочий ключ начинается с phk_v2_, тестовый — с phk_test_v2_";
const WHERE_SECRET: &str = "Секрет уведомлений — Webhook signing secret адреса уведомлений в разделе Webhook кабинета PayHot, начинается с whsec_. PayHot показывает его один раз, при создании адреса";
const SBP: PayMethod = PayMethod::new("sbp", "СБП", "Через приложение банка");
const RUB_CARD: PayMethod = PayMethod::new("card", "Карта", "Карты российских банков");
const USD_CARD: PayMethod = PayMethod::new("card", "Карта", "Банковская карта");
const CRYPTO: PayMethod = PayMethod::new(CRYPTO_CODE, "Криптовалюта", "Перевод с криптокошелька");
const APPLE_PAY: PayMethod = PayMethod::new("applepay", "Apple Pay", "С iPhone, iPad или Mac");
const GOOGLE_PAY: PayMethod = PayMethod::new("googlepay", "Google Pay", "С телефона на Android");
const SBERPAY_CODE: &str = "sberpay";
const SBERPAY: PayMethod = PayMethod::new(SBERPAY_CODE, "SberPay", "Через СберБанк Онлайн");
const RUB_METHODS: [PayMethod; 6] = [SBP, RUB_CARD, CRYPTO, APPLE_PAY, GOOGLE_PAY, SBERPAY];
const USD_METHODS: [PayMethod; 3] = [USD_CARD, APPLE_PAY, GOOGLE_PAY];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Live,
    Sandbox,
}

struct Keys<'a> {
    key: &'a str,
    mode: Mode,
}

impl Keys<'_> {
    fn payments(&self) -> &'static str {
        match self.mode {
            Mode::Live => LIVE_PAYMENTS,
            Mode::Sandbox => SANDBOX_PAYMENTS,
        }
    }
}

fn printable(value: &str) -> bool {
    !value.is_empty() && value.len() <= VALUE_MAX && value.bytes().all(|b| b.is_ascii_graphic())
}

fn without_bearer(raw: &str) -> &str {
    let trimmed = raw.trim();
    match trimmed.get(..7) {
        Some(prefix) if prefix.eq_ignore_ascii_case("bearer ") => {
            trimmed.get(7..).unwrap_or_default().trim()
        }
        _ => trimmed,
    }
}

fn keys(config: &ProviderConfig) -> PaymentResult<Keys<'_>> {
    let key = without_bearer(config.require(API_KEY)?);
    if !printable(key) {
        return Err(PaymentError::NotConfigured(
            "API-ключ PayHot вставлен с лишними символами: нужен ключ одной строкой, без пробелов и переносов".into(),
        ));
    }
    if key.starts_with(SECRET_PREFIX) {
        return Err(PaymentError::NotConfigured(
            "в поле API-ключа PayHot вставлен секрет уведомлений (whsec_…): API-ключ начинается с phk_v2_ или phk_test_v2_".into(),
        ));
    }
    let mode = if key.starts_with(TEST_PREFIX) {
        Mode::Sandbox
    } else {
        Mode::Live
    };
    Ok(Keys { key, mode })
}

fn secrets(config: &ProviderConfig) -> PaymentResult<Vec<&str>> {
    let mut found = vec![config.require(WEBHOOK_SECRET)?];
    found.extend(config.get(PREVIOUS_SECRET));
    for secret in &found {
        if !printable(secret) {
            return Err(PaymentError::NotConfigured(
                "секрет уведомлений PayHot вставлен с лишними символами: нужен секрет целиком, одной строкой".into(),
            ));
        }
        if secret.starts_with(KEY_PREFIX) {
            return Err(PaymentError::NotConfigured(
                "в поле секрета уведомлений PayHot вставлен API-ключ (phk_…): секрет начинается с whsec_".into(),
            ));
        }
    }
    Ok(found)
}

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

struct Signed {
    sent: String,
    digests: Vec<Vec<u8>>,
}

fn signed_header(raw: &str) -> Option<Signed> {
    let mut sent = None;
    let mut digests = Vec::new();
    for part in raw.split(',').filter(|part| !part.trim().is_empty()) {
        let (name, value) = part.split_once('=')?;
        let value = value.trim();
        match name.trim() {
            "t" if sent.is_none()
                && !value.is_empty()
                && value.len() <= STAMP_DIGITS
                && value.bytes().all(|b| b.is_ascii_digit()) =>
            {
                sent = Some(value.to_string());
            }
            "t" => return None,
            "v2" if value.len() == 64 => digests.push(hex::decode(value).ok()?),
            "v2" => return None,
            _ => {}
        }
    }
    let sent = sent?;
    (!digests.is_empty()).then_some(Signed { sent, digests })
}

fn verified(secrets: &[&str], signed: &Signed, body: &[u8]) -> bool {
    secrets.iter().any(|secret| {
        signed.digests.iter().any(|digest| {
            signer(secret, &signed.sent, body).is_some_and(|mac| mac.verify_slice(digest).is_ok())
        })
    })
}

fn minutes(seconds: i64) -> i64 {
    (seconds.abs() + 59) / 60
}

fn fresh(sent: &str, now: DateTime<Utc>) -> PaymentResult<()> {
    let seconds: i64 = sent
        .parse()
        .map_err(|_| util::bad("время отправки в PayHot-Signature не разобрано"))?;
    let drift = now.timestamp().saturating_sub(seconds);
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
        .and_then(Json::scalar_text)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn minor_of(object: &Json, key: &str) -> Option<i64> {
    let raw = text(object, key)?;
    if raw.len() > 18 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok()
}

fn currency_of(object: &Json) -> PaymentResult<PayCurrency> {
    match text(object, "currency")
        .map(str::to_ascii_uppercase)
        .as_deref()
    {
        Some("RUB") => Ok(PayCurrency::Rub),
        Some("USD") => Ok(PayCurrency::Usd),
        Some(other) => Err(util::bad(format!(
            "PayHot сообщил сумму в валюте «{}», а панель выставляет счета PayHot только в рублях и долларах",
            util::clip(other, 16)
        ))),
        None => Err(util::bad("в платеже PayHot нет валюты")),
    }
}

fn sandbox_event(body: &Json) -> bool {
    let marked = |object: &Json| {
        text(object, "environment").is_some_and(|e| e.eq_ignore_ascii_case("sandbox"))
    };
    text(body, "event_type").is_some_and(|e| e.to_ascii_lowercase().starts_with("sandbox."))
        || marked(body)
        || body.get("data").is_some_and(marked)
}

fn held(base: WebhookOutcome, id: &str, why: String) -> WebhookOutcome {
    WebhookOutcome {
        event_key: format!("{id}:held"),
        status: ProviderStatus::Held,
        amount: None,
        ..base
    }
    .with_notice(NoticeKind::ManualCredit, why)
}

fn settled(
    data: &Json,
    id: &str,
    base: WebhookOutcome,
    polled: bool,
) -> PaymentResult<WebhookOutcome> {
    let currency = currency_of(data)?;
    let ordered = minor_of(data, "amount_minor")
        .filter(|minor| *minor > 0)
        .ok_or_else(|| util::bad("в платеже PayHot нет суммы amount_minor"))?;
    let captured = minor_of(data, "captured_amount_minor");
    let crypto = text(data, "payment_method").is_some_and(|m| m.eq_ignore_ascii_case(CRYPTO_CODE));
    if !crypto {
        let paid = captured.map_or(ordered, |got| got.min(ordered));
        let status = if paid < ordered {
            ProviderStatus::Underpaid {
                received: Amount::new(paid, currency),
            }
        } else {
            ProviderStatus::Paid
        };
        return Ok(WebhookOutcome {
            status,
            amount: Some(Amount::new(paid, currency)),
            ..base
        });
    }
    let Some(got) = captured else {
        if polled {
            return Ok(WebhookOutcome {
                event_key: format!("{id}:awaiting_notice"),
                ..base
            });
        }
        return Ok(held(
            base,
            id,
            format!(
                "PayHot подтвердил криптооплату {id}, но не сообщил, сколько пришло на самом деле. \
                 Сверьте сумму в кабинете PayHot, затем выдайте заказ или верните деньги"
            ),
        ));
    };
    let received = Amount::new(got, currency);
    Ok(match got.cmp(&ordered) {
        std::cmp::Ordering::Less => WebhookOutcome {
            status: ProviderStatus::Underpaid { received },
            amount: Some(received),
            ..base
        },
        std::cmp::Ordering::Greater => WebhookOutcome {
            status: ProviderStatus::Overpaid { received },
            amount: Some(Amount::new(ordered, currency)),
            ..base
        },
        std::cmp::Ordering::Equal => WebhookOutcome {
            status: ProviderStatus::Paid,
            amount: Some(received),
            ..base
        },
    })
}

fn partly_refunded(data: &Json, id: &str, base: WebhookOutcome) -> WebhookOutcome {
    let refunded = data
        .get("external_refund")
        .and_then(|refund| minor_of(refund, "amount_minor"));
    let back = refunded
        .zip(currency_of(data).ok())
        .map(|(minor, currency)| Amount::new(minor, currency));
    let sum = back
        .map(|amount| format!(" на {}", util::amount_text(amount)))
        .unwrap_or_default();
    WebhookOutcome {
        event_key: format!("{id}:partially_refunded:{}", refunded.unwrap_or_default()),
        amount: back,
        ..base
    }
    .with_notice(
        NoticeKind::RefundReported,
        format!(
            "PayHot сообщил о частичном возврате оплаты {id}{sum}. Панель сама его не проводит: \
             сверьте сумму в кабинете PayHot и отметьте возврат у платежа — «Вернуть» → «Уже вернули вне панели»"
        ),
    )
}

fn outcome(data: &Json, polled: bool) -> PaymentResult<WebhookOutcome> {
    let id = util::safe_id(text(data, "id").ok_or_else(|| util::bad("в платеже PayHot нет id"))?)?;
    let status = util::clip(
        &text(data, "status")
            .ok_or_else(|| util::bad("в платеже PayHot нет status"))?
            .to_ascii_lowercase(),
        40,
    );
    let base = WebhookOutcome {
        event_key: format!("{id}:{status}"),
        payment: util::public_ref(text(data, "merchant_order_reference"))
            .or_else(|| Some(PaymentRef::ProviderTxid(id.to_string()))),
        provider_txid: Some(id.to_string()),
        status: ProviderStatus::Pending,
        amount: None,
        saved_method: None,
        reply: WebhookReply::ok(),
        signal: None,
    };
    Ok(match status.as_str() {
        "succeeded" => settled(data, id, base, polled)?,
        "failed" => WebhookOutcome {
            status: ProviderStatus::Failed,
            ..base
        },
        "cancelled" | "canceled" => WebhookOutcome {
            event_key: format!("{id}:cancelled"),
            status: ProviderStatus::Canceled,
            ..base
        },
        "refunded" => WebhookOutcome {
            status: ProviderStatus::Refunded,
            amount: minor_of(data, "amount_minor")
                .zip(currency_of(data).ok())
                .map(|(minor, currency)| Amount::new(minor, currency)),
            ..base
        },
        "partially_refunded" => partly_refunded(data, id, base),
        _ => base,
    })
}

struct ApiError {
    code: String,
    message: Option<String>,
    request_id: Option<String>,
    details: Json,
}

fn api_error(body: &[u8]) -> Option<ApiError> {
    let parsed = Json::parse(body)?;
    let error = parsed.get("error")?;
    Some(ApiError {
        code: text(error, "code")
            .map(|c| util::clip(c, 64))
            .unwrap_or_default(),
        message: text(error, "message").map(|m| util::clip(m, 200)),
        request_id: text(error, "request_id").map(|r| util::clip(r, 64)),
        details: error.get("details").cloned().unwrap_or(Json::Null),
    })
}

fn limit_text(details: &Json, key: &str, currency: PayCurrency) -> Option<String> {
    minor_of(details, key).map(|minor| util::amount_text(Amount::new(minor, currency)))
}

fn explained(error: &ApiError, billed: Option<PayCurrency>) -> String {
    let said = match error.code.as_str() {
        "payment_amount_out_of_range" => {
            let currency = currency_of(&error.details).ok().or(billed);
            match currency.map(|currency| {
                (
                    limit_text(&error.details, "minimum_amount_minor", currency),
                    limit_text(&error.details, "maximum_amount_minor", currency),
                )
            }) {
                Some((Some(min), Some(max))) => {
                    format!("сумма вне пределов этого способа оплаты PayHot: от {min} до {max}")
                }
                Some((Some(min), None)) => {
                    format!("сумма меньше допустимой для этого способа оплаты PayHot: от {min}")
                }
                Some((None, Some(max))) => {
                    format!("сумма больше допустимой для этого способа оплаты PayHot: до {max}")
                }
                _ => "сумма вне пределов этого способа оплаты PayHot".to_string(),
            }
        }
        "permission_denied" => {
            "у API-ключа PayHot нет прав на это действие: нужен ключ с группой «Платежи»"
                .to_string()
        }
        _ => error
            .message
            .clone()
            .unwrap_or_else(|| format!("PayHot отклонил запрос ({})", error.code)),
    };
    match &error.request_id {
        Some(request) => format!("{said} (request_id {request})"),
        None => said,
    }
}

fn failure(reply: &util::Reply, billed: Option<PayCurrency>) -> PaymentError {
    if reply.status == 401 {
        return PaymentError::Rejected(util::KEYS_REFUSED.into());
    }
    let message = api_error(&reply.body).map(|error| explained(&error, billed));
    reply.failure(message.as_deref())
}

fn invoice_refused(
    reply: &util::Reply,
    billed: PayCurrency,
    phone: Option<&PayerPhone>,
) -> PaymentError {
    if reply.status == 401 || !phone.is_some_and(|phone| phone.is_in(&reply.body)) {
        return failure(reply, Some(billed));
    }
    let code = api_error(&reply.body)
        .map(|error| error.code)
        .filter(|code| !code.is_empty() && !phone.is_some_and(|p| p.is_in(code.as_bytes())))
        .map(|code| format!(" ({code})"))
        .unwrap_or_default();
    reply.failure(Some(&format!(
        "PayHot отклонил номер телефона клиента{code}"
    )))
}

fn checkout_url(parsed: &Json) -> Option<&str> {
    parsed
        .get("checkout")
        .and_then(|checkout| text(checkout, "url"))
        .filter(|url| util::is_https(url))
}

fn reissue_required(parsed: &Json) -> bool {
    parsed
        .get("checkout")
        .and_then(|checkout| checkout.get("reissue_required"))
        .and_then(Json::as_bool)
        .unwrap_or(false)
}

fn payment_of(parsed: &Json) -> &Json {
    parsed.get("payment").unwrap_or(parsed)
}

fn moment(object: &Json, key: &str) -> Option<DateTime<Utc>> {
    text(object, key)
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.with_timezone(&Utc))
}

fn wire_currency(amount: Amount) -> PaymentResult<(&'static str, Currency)> {
    match amount.currency {
        PayCurrency::Rub => Ok(("RUB", Currency::Rub)),
        PayCurrency::Usd => Ok(("USD", Currency::Usd)),
        PayCurrency::Xtr => Err(PaymentError::UnsupportedCurrency(
            amount.currency.code().into(),
        )),
    }
}

fn methods_in(currency: Currency) -> &'static [PayMethod] {
    match currency {
        Currency::Rub => &RUB_METHODS,
        Currency::Usd => &USD_METHODS,
    }
}

fn chosen(currency: Currency, method: Option<&str>) -> PaymentResult<&'static PayMethod> {
    let methods = methods_in(currency);
    match method {
        None => methods
            .first()
            .ok_or_else(|| PaymentError::Rejected("этот способ оплаты недоступен".into())),
        Some(code) => methods
            .iter()
            .find(|m| m.code == code)
            .ok_or_else(|| PaymentError::Rejected("этот способ оплаты недоступен".into())),
    }
}

fn return_to(request: &InvoiceRequest) -> Option<String> {
    util::return_url(request).filter(|url| util::is_https(url) && url.len() <= RETURN_MAX)
}

struct Answer {
    reply: util::Reply,
    date: Option<DateTime<Utc>>,
}

pub struct PayHot {
    http: sn_egress::Http,
    api_base: Option<String>,
}

impl Default for PayHot {
    fn default() -> Self {
        Self::new()
    }
}

impl PayHot {
    pub fn new() -> Self {
        PayHot {
            http: http_client(providers::PAYHOT),
            api_base: None,
        }
    }

    pub fn with_api_base(api_base: impl Into<String>) -> Self {
        PayHot {
            http: http_client(providers::PAYHOT),
            api_base: Some(api_base.into().trim_end_matches('/').to_string()),
        }
    }

    fn base(&self, config: &ProviderConfig) -> String {
        match &self.api_base {
            Some(base) => base.clone(),
            None => ADDRESS.resolve(config),
        }
    }

    async fn send(
        &self,
        config: &ProviderConfig,
        keys: &Keys<'_>,
        method: reqwest::Method,
        path: &str,
        body: Option<&Json>,
        idempotency: Option<&str>,
    ) -> PaymentResult<Answer> {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base(config)))
            .header(
                reqwest::header::AUTHORIZATION,
                format!("Bearer {}", keys.key),
            )
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(key) = idempotency {
            request = request.header("Idempotency-Key", key);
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
        let body = util::response_body(response).await?;
        Ok(Answer {
            reply: util::Reply { status, body },
            date,
        })
    }

    fn routed(&self, config: &ProviderConfig, check: ConnectionCheck) -> ConnectionCheck {
        if let Some(own) = ADDRESS.own(config).filter(|_| self.api_base.is_none()) {
            check.detail(format!(
                "Запрос ушёл на свой адрес API {own}, а не на основной {}",
                ADDRESS.standard
            ))
        } else if check.status == CheckStatus::Unreachable {
            check.detail(format!(
                "Если основной адрес PayHot недоступен с сервера панели, впишите в поле «Адрес API» резервный {RESERVE}"
            ))
        } else {
            check
        }
    }

    async fn reissue(
        &self,
        config: &ProviderConfig,
        keys: &Keys<'_>,
        id: &str,
    ) -> PaymentResult<String> {
        let idempotency = (keys.mode == Mode::Sandbox)
            .then(|| format!("stealthnet-reissue-{}", Uuid::new_v4().simple()));
        let reply = self
            .send(
                config,
                keys,
                reqwest::Method::POST,
                &format!("{}/{id}/checkout-sessions", keys.payments()),
                None,
                idempotency.as_deref(),
            )
            .await?
            .reply;
        if !reply.is_success() {
            return Err(failure(&reply, None));
        }
        let parsed = reply.json()?;
        checkout_url(&parsed)
            .map(str::to_string)
            .ok_or_else(|| util::bad("PayHot не выдал новую ссылку на оплату"))
    }
}

#[async_trait]
impl PaymentProvider for PayHot {
    fn api_url(&self, config: &ProviderConfig) -> Option<String> {
        Some(self.base(config))
    }

    fn own_api_url(&self, config: &ProviderConfig) -> Option<String> {
        ADDRESS.own(config)
    }

    fn id(&self) -> &'static str {
        providers::PAYHOT
    }

    fn title(&self) -> &'static str {
        BRAND
    }

    fn currencies(&self) -> &'static [Currency] {
        &[Currency::Rub, Currency::Usd]
    }

    fn client_label(&self, currency: Currency, _config: &ProviderConfig) -> ClientLabel {
        let first = methods_in(currency).first().copied().unwrap_or(USD_CARD);
        ClientLabel {
            title: first.title,
            hint: first.hint,
        }
    }

    fn methods(&self, currency: Currency) -> Vec<PayMethod> {
        methods_in(currency).to_vec()
    }

    fn needs_phone(&self, method: Option<&str>) -> bool {
        method == Some(SBERPAY_CODE)
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::secret(
                API_KEY,
                "API-ключ",
                "Кабинет PayHot → проект → API-ключи, группа прав «Платежи». Рабочий ключ начинается с phk_v2_. С тестовым ключом phk_test_v2_ счета создаются в песочнице PayHot: деньги не списываются, а засчитываются только тестовые оплаты",
            )
            .depends(API_URL, &[], true),
            SettingField::secret(
                WEBHOOK_SECRET,
                "Секрет уведомлений",
                "Кабинет PayHot → Webhook → ваш адрес уведомлений: Webhook signing secret, начинается с whsec_. Вставьте его целиком. PayHot показывает секрет один раз, при создании адреса",
            ),
            SettingField::secret(
                PREVIOUS_SECRET,
                "Предыдущий секрет уведомлений",
                "Только на время смены секрета: ещё сутки PayHot может подписывать повторы старым секретом. Потом очистите поле",
            )
            .optional(),
            ADDRESS.field(
                "Меняйте, только если основной адрес недоступен с сервера панели: резервный адрес PayHot — https://gapi.pay.hot. Нужно только имя сервера с https://, без пути. Пустое поле — основной адрес",
            ),
        ]
    }

    fn is_configured(&self, config: &ProviderConfig) -> bool {
        self.validate_settings(config).is_ok()
    }

    fn validate_settings(&self, config: &ProviderConfig) -> PaymentResult<()> {
        util::require_fields(&self.settings_schema(), config)?;
        ADDRESS.validate(config, BRAND)?;
        keys(config)?;
        secrets(config)?;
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
        let keys = keys(config)?;
        let (code, currency) = wire_currency(request.amount)?;
        let method = chosen(currency, request.method.as_deref())?;
        if request.amount.minor <= 0 {
            return Err(PaymentError::Rejected(
                "сумма счёта PayHot должна быть больше нуля".into(),
            ));
        }
        let order = request.payment_public_id.to_string();
        let mut customer = Json::object([("id", Json::from(request.client.public_id.to_string()))]);
        if let Some(email) = util::client_email(request) {
            customer.push("email", Json::from(email));
        }
        let phone = match (
            self.needs_phone(Some(method.code)),
            request.payer_phone.as_ref(),
        ) {
            (true, Some(phone)) => Some(phone),
            (true, None) => return Err(PaymentError::PhoneRequired),
            (false, _) => None,
        };
        if let Some(phone) = phone {
            customer.push("phone", Json::from(phone.expose()));
            customer.push(
                "sberpay",
                Json::object([("front_type", Json::from("back2app"))]),
            );
        }
        let mut body = Json::object([
            ("merchant_order_reference", Json::from(order.clone())),
            ("amount_minor", Json::from(request.amount.minor.to_string())),
            ("currency", Json::from(code)),
            ("payment_method", Json::from(method.code)),
            ("customer", customer),
        ]);
        if let Some(url) = return_to(request) {
            body.push("success_return_url", Json::from(url.clone()));
            body.push("failure_return_url", Json::from(url));
        }
        let reply = self
            .send(
                config,
                &keys,
                reqwest::Method::POST,
                keys.payments(),
                Some(&body),
                Some(&format!("stealthnet-{order}")),
            )
            .await?
            .reply;
        if !reply.is_success() {
            return Err(invoice_refused(&reply, request.amount.currency, phone));
        }
        let parsed = reply.json()?;
        let payment = payment_of(&parsed);
        let id = util::safe_id(
            text(payment, "id").ok_or_else(|| util::bad("PayHot не вернул номер платежа"))?,
        )?;
        if text(payment, "merchant_order_reference").is_some_and(|o| o != order) {
            return Err(util::bad("PayHot вернул платёж другого заказа"));
        }
        if payment.get("amount_minor").is_some() {
            let billed = Amount::new(
                minor_of(payment, "amount_minor")
                    .ok_or_else(|| util::bad("PayHot вернул сумму счёта в непонятном виде"))?,
                currency_of(payment)?,
            );
            if billed != request.amount {
                return Err(util::bad(format!(
                    "PayHot выставил счёт на {} вместо {}",
                    util::amount_text(billed),
                    util::amount_text(request.amount)
                )));
            }
        }
        let pay_url = match checkout_url(&parsed) {
            Some(url) => url.to_string(),
            None if reissue_required(&parsed) => self.reissue(config, &keys, id).await?,
            None => return Err(util::bad("PayHot не вернул ссылку на оплату")),
        };
        Ok(Invoice {
            pay_url,
            external_id: Some(id.to_string()),
            expires_at: moment(payment, "expires_at"),
            payload: serde_json::json!({
                "payment_id": id,
                "method": method.code,
                "sandbox": keys.mode == Mode::Sandbox,
            }),
        })
    }

    async fn parse_webhook(
        &self,
        config: &ProviderConfig,
        request: &WebhookRequest,
    ) -> PaymentResult<WebhookOutcome> {
        let keys = keys(config)?;
        let secrets = secrets(config)?;
        if request
            .route_suffix
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            return Err(util::bad(
                "у PayHot один адрес уведомлений, без дополнительной части",
            ));
        }
        let signed = request
            .header(SIGNATURE_HEADER)
            .and_then(signed_header)
            .ok_or(PaymentError::BadSignature)?;
        if !verified(&secrets, &signed, &request.body) {
            return Err(PaymentError::BadSignature);
        }
        fresh(&signed.sent, Utc::now())?;
        let body = Json::parse(&request.body).ok_or_else(|| util::bad("тело не JSON"))?;
        let event = text(&body, "event_type")
            .map(|e| util::clip(&e.to_ascii_lowercase(), 64))
            .ok_or_else(|| util::bad("в уведомлении PayHot нет event_type"))?;
        let event_id = text(&body, "event_id").map(|e| util::clip(e, 64));
        let skip = |why: &str| {
            Ok(util::skipped(
                format!(
                    "{}:{event}:{why}",
                    event_id.as_deref().unwrap_or("no-event-id")
                ),
                None,
                None,
                WebhookReply::ok(),
            ))
        };
        if sandbox_event(&body) && keys.mode == Mode::Live {
            return skip("sandbox");
        }
        let Some(data) = body.get("data").filter(|d| matches!(d, Json::Object(_))) else {
            return Err(util::bad("в уведомлении PayHot нет data"));
        };
        if text(data, "object").is_some_and(|o| !o.eq_ignore_ascii_case("payment")) {
            return skip("other");
        }
        if text(data, "origin").is_some_and(|o| o.eq_ignore_ascii_case("recurring")) {
            return skip("recurring");
        }
        outcome(data, false)
    }

    async fn fetch_status(
        &self,
        config: &ProviderConfig,
        external_id: &str,
    ) -> PaymentResult<Option<WebhookOutcome>> {
        let keys = keys(config)?;
        let id = util::safe_id(external_id.trim())?;
        let reply = self
            .send(
                config,
                &keys,
                reqwest::Method::GET,
                &format!("{}/{id}", keys.payments()),
                None,
                None,
            )
            .await?
            .reply;
        if reply.status == 404 {
            return Ok(None);
        }
        if !reply.is_success() {
            return Err(failure(&reply, None));
        }
        let parsed = reply.json()?;
        let payment = payment_of(&parsed);
        if text(payment, "id") != Some(id) {
            return Err(util::bad("PayHot вернул другой платёж"));
        }
        outcome(payment, true).map(Some)
    }

    async fn check_connection(
        &self,
        config: &ProviderConfig,
        context: &CheckContext,
    ) -> ConnectionCheck {
        let keys = match keys(config) {
            Ok(keys) => keys,
            Err(err) => return ConnectionCheck::failed(&err),
        };
        let secrets = match secrets(config) {
            Ok(secrets) => secrets,
            Err(err) => return ConnectionCheck::failed(&err),
        };
        let mut hidden: Vec<&str> = vec![keys.key];
        hidden.extend(secrets.iter().copied());
        let path = match keys.mode {
            Mode::Live => RATES,
            Mode::Sandbox => SANDBOX_PAYMENTS,
        };
        let answer = match self
            .send(config, &keys, reqwest::Method::GET, path, None, None)
            .await
        {
            Ok(answer) => answer,
            Err(err) => {
                let mut check = self.routed(config, ConnectionCheck::failed(&err));
                check.scrub(&hidden);
                return check;
            }
        };
        let reply = &answer.reply;
        let mut check = match reply.status {
            401 => {
                let mut refused =
                    ConnectionCheck::new(CheckStatus::KeysRejected, "PayHot не принял API-ключ")
                        .detail(WHERE_KEY);
                if keys.mode == Mode::Sandbox {
                    refused = refused.detail(
                        "Тестовый ключ работает, только если в настройках проекта PayHot включён режим Sandbox, а сам ключ активен и привязан к действующей кассе",
                    );
                }
                refused
            }
            403 => {
                let mut refused = ConnectionCheck::new(
                    CheckStatus::KeysRejected,
                    "У API-ключа PayHot нет прав на платежи",
                )
                .detail(
                    "Выпустите ключ с группой прав «Платежи»: права выпущенного ключа PayHot не меняет",
                );
                if let Some(error) = api_error(&reply.body) {
                    refused =
                        refused.detail(format!("Ответ PayHot: «{}»", explained(&error, None)));
                }
                refused
            }
            _ if !reply.is_success() => ConnectionCheck::failed(&failure(reply, None)),
            _ => match reply.json() {
                Ok(parsed) if keys.mode == Mode::Sandbox || parsed.get("rates").is_some() => {
                    ConnectionCheck::ok("API-ключ принят PayHot")
                }
                Ok(_) => ConnectionCheck::failed(&util::bad(
                    "ответ не похож на PayHot: проверьте адрес API",
                )),
                Err(err) => ConnectionCheck::failed(&err),
            },
        };
        if !keys.key.starts_with(KEY_PREFIX) {
            check = check.detail(
                "Ключ PayHot обычно начинается с phk_v2_ (рабочий) или phk_test_v2_ (тестовый): проверьте, что скопирован API-ключ проекта целиком",
            );
        }
        if check.status == CheckStatus::Ok {
            check = check.detail(match keys.mode {
                Mode::Live => "Ключ рабочий: деньги списываются по-настоящему",
                Mode::Sandbox => "Ключ тестовый: счета создаются в песочнице PayHot, деньги не списываются, засчитываются только тестовые оплаты. Перед приёмом настоящих оплат вставьте рабочий ключ phk_v2_",
            });
        }
        if secrets.iter().any(|s| !s.starts_with(SECRET_PREFIX)) {
            check = check.detail(format!(
                "{WHERE_SECRET}. Если скопирована только часть секрета, подпись уведомлений не сойдётся"
            ));
        }
        if secrets.len() > 1 {
            check = check.detail(
                "Задан предыдущий секрет уведомлений: через сутки после смены секрета очистите это поле",
            );
        }
        check = match context.webhook_url.as_deref() {
            Some(address) => {
                let mut said = format!(
                    "Адрес уведомлений в разделе Webhook кабинета PayHot: {address}. Список событий можно оставить пустым — тогда придут все рабочие события."
                );
                if keys.mode == Mode::Sandbox {
                    said.push_str(
                        " Для тестового ключа отметьте события sandbox.payment.*: без отметки они не приходят.",
                    );
                }
                said.push_str(
                    " Секрет этим запросом не проверить: он проверяется на первом уведомлении",
                );
                check.detail(said)
            }
            None => check.detail(
                "Адрес панели не задан в основных настройках: PayHot некуда присылать уведомления",
            ),
        };
        if let Some(date) = answer.date {
            let drift = Utc::now().signed_duration_since(date).num_seconds();
            if drift.abs() > DRIFT_WARN_SECONDS {
                check = check.detail(format!(
                    "Часы сервера панели расходятся с PayHot на {} мин. Уведомления, отправленные больше {} минут назад по часам панели, отклоняются — сверьте время на сервере",
                    minutes(drift),
                    WINDOW_SECONDS / 60
                ));
            }
        }
        let mut check = self.routed(config, check);
        check.scrub(&hidden);
        check
    }
}

#[cfg(test)]
mod tests;
