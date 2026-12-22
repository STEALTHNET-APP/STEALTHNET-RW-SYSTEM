use crate::error::{PaymentError, PaymentResult};
use crate::form;
use crate::json::Json;
use crate::md5;
use crate::provider::*;
use crate::util;
use async_trait::async_trait;
use sn_domain::money::{Amount, Currency, PayCurrency};
use sn_domain::payment::NoticeKind;
use sn_domain::settings::SettingField;
use std::marker::PhantomData;

const API_TOKEN: &str = "api_token";
const SHOP_ID: &str = "shop_id";
const ITEMS_CATEGORY: &str = "items_category";
const KEY_MAX: usize = 512;
const SHOP_MAX: usize = 64;
const CATEGORY_MAX: usize = 64;
const REFUND_ROUTE: &str = "refund";
const CHARGEBACK_ROUTE: &str = "chargeback";
const REFUND_PREFIX: &str = "refund:";
const SBP: PayMethod = PayMethod::new("sbp", "СБП", "Через приложение банка");
const CARD: PayMethod = PayMethod::new("card", "Карта", "Карты российских банков");
const PAGE: PayMethod = PayMethod::new(
    "page",
    "Все способы",
    "Способ выбирается на странице оплаты",
);
const CHANNELS: [(PayMethod, Option<&str>); 3] =
    [(SBP, Some("SBP")), (CARD, Some("BANK_CARD")), (PAGE, None)];
pub(super) const LABEL: ClientLabel = ClientLabel {
    title: "Карта или СБП",
    hint: "Способ выбирается на странице оплаты",
};
const LABEL_ABROAD: ClientLabel = ClientLabel {
    title: "Карта",
    hint: "Способ выбирается на странице оплаты",
};

pub trait Brand: Send + Sync + 'static {
    const ID: &'static str;
    const TITLE: &'static str;
    const API: &'static str;
    const CURRENCIES: &'static [Currency];
    const TOKEN_HINT: &'static str;
    const SHOP_HINT: &'static str;
    const ITEMS_HINT: Option<&'static str>;

    fn refusal(key: &str) -> Option<&'static str>;
}

pub fn signature(parts: &[&str], token: &str) -> String {
    let mut text = parts.join(":");
    text.push(':');
    text.push_str(token);
    md5::hex(text.as_bytes()).to_ascii_uppercase()
}

pub(super) fn signed(parts: &[&str], token: &str, received: Option<&str>) -> bool {
    received.is_some_and(|got| {
        util::secret_eq(&signature(parts, token), &got.trim().to_ascii_uppercase())
    })
}

fn key_ok(value: &str) -> bool {
    value.len() <= KEY_MAX && value.bytes().all(|b| b.is_ascii_graphic())
}

fn category_ok(value: &str) -> bool {
    value.len() <= CATEGORY_MAX
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.'))
}

fn shop_ok(value: &str) -> bool {
    value.len() <= SHOP_MAX && util::safe_id(value).is_ok()
}

fn channel(currency: PayCurrency, chosen: Option<&str>) -> PaymentResult<Option<&'static str>> {
    match chosen {
        None => Ok(None),
        Some(_) if currency != PayCurrency::Rub => Err(PaymentError::Rejected(
            "этот способ оплаты недоступен".into(),
        )),
        Some(code) => CHANNELS
            .iter()
            .find(|(method, _)| method.code == code)
            .map(|(_, wire)| *wire)
            .ok_or_else(|| PaymentError::Rejected("этот способ оплаты недоступен".into())),
    }
}

fn success(body: &Json) -> bool {
    match body.get("success") {
        Some(Json::Bool(flag)) => *flag,
        Some(Json::String(text)) => matches!(text.trim(), "true" | "1"),
        Some(Json::Number(number)) => number == "1",
        _ => false,
    }
}

fn text<'a>(object: &'a Json, key: &str) -> Option<&'a str> {
    object
        .get(key)
        .and_then(Json::scalar_text)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(super) fn plain<B: Brand>(message: &str) -> String {
    let name = B::TITLE;
    let key = message.trim();
    let key = key.strip_prefix("api:error.").unwrap_or(key);
    if let Some(reason) = B::refusal(key.trim_end_matches('.')) {
        return reason.into();
    }
    match key {
        "Unauthenticated." | "Unauthenticated" => util::KEYS_REFUSED.into(),
        "ip_access_denied" => format!(
            "{name} не пускает запросы с IP сервера панели: добавьте его в белый список API в кабинете или выключите список"
        ),
        "shop_not_found" => format!("{name} не нашла магазин с таким ID"),
        "access_denied" => {
            "у этого API-токена нет доступа к магазину: проверьте ID магазина".into()
        }
        "merchant_not_found" => format!("{name} не нашла мерчанта этого API-токена"),
        "merchant_banned" => format!("аккаунт мерчанта заблокирован в {name}"),
        "shop_not_enabled" => format!("магазин ещё не включён в {name}"),
        "invalid_amount" => format!("{name} не приняла сумму счёта"),
        "transaction_rejected" => format!("{name} отклонила операцию"),
        "payment_method_temporarily_unavailable" => {
            format!("способ оплаты в {name} временно недоступен, попробуйте позже")
        }
        "bill_not_found" => format!("счёт не найден в {name}"),
        "payment_not_found" => format!("платёж не найден в {name}"),
        "balance_not_enough" => format!("на балансе {name} не хватает денег на возврат"),
        "refund_tariff_not_found"
        | "This action is unauthorized."
        | "This action is unauthorized" => {
            format!("возвраты через API не включены: попросите поддержку {name} их подключить")
        }
        "general_error" => format!("{name} ответила внутренней ошибкой, попробуйте позже"),
        other => util::clip(other, 200),
    }
}

fn failure<B: Brand>(reply: &util::Reply, body: Option<&Json>) -> PaymentError {
    let message = body
        .and_then(|b| b.get("message").or_else(|| b.get("error")))
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(plain::<B>);
    reply.failure(message.as_deref())
}

fn unwrap_data(body: Json) -> Json {
    match body.get("data") {
        Some(inner @ Json::Object(_)) => inner.clone(),
        _ => body,
    }
}

fn currency_of<B: Brand>(object: &Json, key: &str) -> Option<Json> {
    object
        .get(key)
        .cloned()
        .or_else(|| (B::CURRENCIES == [Currency::Rub]).then(|| Json::from("RUB")))
}

fn bill_outcome<B: Brand>(bill: &Json) -> PaymentResult<WebhookOutcome> {
    let id = util::safe_id(text(bill, "id").ok_or_else(|| util::bad("нет номера счёта"))?)?;
    let status = text(bill, "status")
        .ok_or_else(|| util::bad("нет статуса счёта"))?
        .to_ascii_uppercase();
    let status = util::clip(&status, 32);
    let currency = currency_of::<B>(bill, "currency_in");
    let amount = util::json_amount(bill.get("amount"), currency.as_ref())?;
    let (event_key, state) = match status.as_str() {
        "SUCCESS" | "OVERPAID" => (format!("{id}:paid"), ProviderStatus::Paid),
        "FAIL" => (format!("{id}:fail"), ProviderStatus::Failed),
        other => (
            format!("{id}:{}", other.to_ascii_lowercase()),
            ProviderStatus::Pending,
        ),
    };
    let outcome = WebhookOutcome {
        event_key,
        payment: util::public_ref(text(bill, "order_id"))
            .or_else(|| Some(PaymentRef::ProviderTxid(id.to_string()))),
        provider_txid: Some(id.to_string()),
        status: state,
        amount: Some(amount),
        saved_method: None,
        reply: WebhookReply::ok(),
        signal: None,
    };
    Ok(if status == "UNDERPAID" {
        outcome.with_notice(
            NoticeKind::ManualCredit,
            format!(
                "{name} сообщила о недоплате по счёту {id} на {}: покупатель заплатил меньше суммы счёта. \
                 Оплата не засчитана. Проверьте платёж в кабинете {name} и решите, вернуть деньги или зачислить их вручную",
                util::amount_text(amount),
                name = B::TITLE
            ),
        )
    } else {
        outcome
    })
}

fn refund_state<B: Brand>(refund: &Json, key: &str) -> PaymentResult<WebhookOutcome> {
    let status = text(refund, "status")
        .ok_or_else(|| util::bad("нет статуса возврата"))?
        .to_ascii_uppercase();
    let currency = currency_of::<B>(refund, "currency");
    let amount = util::json_amount(refund.get("amount"), currency.as_ref())?;
    let state = match status.as_str() {
        "SUCCESS" => ProviderStatus::PartiallyRefunded { refunded: amount },
        "FAIL" => ProviderStatus::RefundDeclined,
        _ => ProviderStatus::Pending,
    };
    Ok(WebhookOutcome {
        event_key: key.to_string(),
        payment: None,
        provider_txid: None,
        status: state,
        amount: Some(amount),
        saved_method: None,
        reply: WebhookReply::ok(),
        signal: None,
    })
}

fn route<B: Brand>(request: &WebhookRequest) -> PaymentResult<Option<&'static str>> {
    match request
        .route_suffix
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => Ok(None),
        Some(kind) if kind.eq_ignore_ascii_case(REFUND_ROUTE) => Ok(Some(REFUND_ROUTE)),
        Some(kind) if kind.eq_ignore_ascii_case(CHARGEBACK_ROUTE) => Ok(Some(CHARGEBACK_ROUTE)),
        Some(_) => Err(util::bad(format!(
            "у {} три адреса уведомлений: основной, /refund и /chargeback",
            B::TITLE
        ))),
    }
}

fn payable<B: Brand>(amount: Amount) -> PaymentResult<()> {
    if amount
        .currency
        .as_currency()
        .is_some_and(|c| B::CURRENCIES.contains(&c))
    {
        Ok(())
    } else {
        Err(PaymentError::UnsupportedCurrency(
            amount.currency.code().into(),
        ))
    }
}

pub struct BillApi<B: Brand> {
    http: sn_egress::Http,
    api_base: String,
    brand: PhantomData<B>,
}

impl<B: Brand> Default for BillApi<B> {
    fn default() -> Self {
        Self::new()
    }
}

impl<B: Brand> BillApi<B> {
    pub fn new() -> Self {
        Self::with_api_base(B::API)
    }

    pub fn with_api_base(api_base: impl Into<String>) -> Self {
        BillApi {
            http: http_client(B::ID),
            api_base: api_base.into().trim_end_matches('/').to_string(),
            brand: PhantomData,
        }
    }

    async fn send(
        &self,
        config: &ProviderConfig,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, String)],
        form_body: Option<&[(&str, String)]>,
    ) -> PaymentResult<(util::Reply, Option<Json>)> {
        let mut url = format!("{}{path}", self.api_base);
        if !query.is_empty() {
            url.push('?');
            url.push_str(&form::encode(query));
        }
        let mut builder = self
            .http
            .request(method, url)
            .bearer_auth(config.require(API_TOKEN)?)
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(pairs) = form_body {
            builder = builder
                .header(
                    reqwest::header::CONTENT_TYPE,
                    "application/x-www-form-urlencoded",
                )
                .body(form::encode(pairs));
        }
        let reply = util::send(builder).await?;
        let parsed = Json::parse(&reply.body);
        Ok((reply, parsed))
    }

    async fn ok_json(
        &self,
        config: &ProviderConfig,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, String)],
        form_body: Option<&[(&str, String)]>,
    ) -> PaymentResult<Json> {
        let (reply, parsed) = self.send(config, method, path, query, form_body).await?;
        match parsed {
            Some(body) if reply.is_success() && success(&body) => Ok(body),
            Some(body) => Err(failure::<B>(&reply, Some(&body))),
            None if reply.is_success() => Err(util::bad(format!("ответ {} не JSON", B::TITLE))),
            None => Err(failure::<B>(&reply, None)),
        }
    }

    async fn bill_ref(
        &self,
        config: &ProviderConfig,
        bill: &str,
        claimed: Option<&str>,
    ) -> PaymentResult<PaymentRef> {
        let found = self
            .bill(config, bill)
            .await?
            .ok_or_else(|| util::bad(format!("счёт из уведомления не найден в {}", B::TITLE)))?;
        if text(&found, "id") != Some(bill) {
            return Err(util::bad(format!("{} вернула другой счёт", B::TITLE)));
        }
        let order = util::public_ref(text(&found, "order_id"));
        if let (Some(order), Some(claimed)) = (&order, util::public_ref(claimed))
            && *order != claimed
        {
            return Err(util::bad(format!(
                "номер заказа в уведомлении не совпал с заказом счёта {}",
                B::TITLE
            )));
        }
        Ok(order.unwrap_or_else(|| PaymentRef::ProviderTxid(bill.to_string())))
    }

    async fn bill(&self, config: &ProviderConfig, id: &str) -> PaymentResult<Option<Json>> {
        let id = util::safe_id(id.trim())?;
        let (reply, parsed) = self
            .send(
                config,
                reqwest::Method::GET,
                "/bill/status",
                &[("id", id.to_string())],
                None,
            )
            .await?;
        let missing = parsed
            .as_ref()
            .and_then(|b| b.get("message"))
            .and_then(Json::as_str)
            .is_some_and(|m| m.contains("bill_not_found"));
        if reply.status == 404 || missing {
            return Ok(None);
        }
        let body = match parsed {
            Some(body) if reply.is_success() && success(&body) => body,
            Some(body) => return Err(failure::<B>(&reply, Some(&body))),
            None => return Err(failure::<B>(&reply, None)),
        };
        if text(&body, "id") != Some(id) {
            return Err(util::bad(format!("{} вернула другой счёт", B::TITLE)));
        }
        Ok(Some(body))
    }

    async fn bill_of_order(
        &self,
        config: &ProviderConfig,
        order: &str,
        hint: Option<&str>,
    ) -> PaymentResult<Option<Json>> {
        if let Some(hint) = hint.filter(|h| util::safe_id(h).is_ok())
            && let Some(bill) = self.bill(config, hint).await?
            && text(&bill, "order_id") == Some(order)
        {
            return Ok(Some(bill));
        }
        let shop = config.require(SHOP_ID)?;
        let found = self
            .ok_json(
                config,
                reqwest::Method::GET,
                "/bill/search",
                &[
                    ("order_id", order.to_string()),
                    ("shop_id", shop.to_string()),
                    ("per_page", "10".to_string()),
                ],
                None,
            )
            .await?;
        Ok(found
            .get("data")
            .and_then(Json::as_array)
            .and_then(|bills| bills.iter().find(|b| text(b, "order_id") == Some(order)))
            .cloned())
    }

    async fn paid_payment(&self, config: &ProviderConfig, bill: &str) -> PaymentResult<Json> {
        let body = self
            .ok_json(
                config,
                reqwest::Method::GET,
                "/bill/payments",
                &[("id", bill.to_string())],
                None,
            )
            .await?;
        body.get("data")
            .and_then(Json::as_array)
            .and_then(|payments| {
                payments.iter().find(|p| {
                    matches!(
                        text(p, "status").map(str::to_ascii_uppercase).as_deref(),
                        Some("SUCCESS" | "OVERPAID")
                    )
                })
            })
            .cloned()
            .ok_or_else(|| {
                PaymentError::Rejected(format!("в счёте {} нет оплаченного платежа", B::TITLE))
            })
    }

    async fn known_refund(
        &self,
        config: &ProviderConfig,
        payment: &str,
        key: &str,
    ) -> PaymentResult<Option<Json>> {
        let body = self
            .ok_json(
                config,
                reqwest::Method::GET,
                "/refund/search",
                &[("payment_id", payment.to_string())],
                None,
            )
            .await?;
        Ok(body
            .get("data")
            .and_then(Json::as_array)
            .and_then(|refunds| refunds.iter().find(|r| text(r, "order_id") == Some(key)))
            .cloned())
    }

    fn payment_notice(
        &self,
        token: &str,
        fields: &[(String, String)],
    ) -> PaymentResult<Option<(String, Option<String>)>> {
        let get = |key: &str| util::field(fields, key);
        let sign = get("SignatureValue");
        if let (Some(sum), Some(order)) = (get("OutSum"), get("InvId")) {
            if !signed(&[sum, order], token, sign) {
                return Err(PaymentError::BadSignature);
            }
            return Ok(Some((
                order.to_string(),
                get("TrsId").map(|t| t.trim().to_string()),
            )));
        }
        if let (Some(amount), Some(trs)) = (get("Amount"), get("TrsId")) {
            if !signed(&[amount, trs], token, sign) {
                return Err(PaymentError::BadSignature);
            }
            return Ok(None);
        }
        Err(PaymentError::BadSignature)
    }
}

#[async_trait]
impl<B: Brand> PaymentProvider for BillApi<B> {
    fn api_url(&self, _config: &ProviderConfig) -> Option<String> {
        Some(self.api_base.clone())
    }

    fn id(&self) -> &'static str {
        B::ID
    }

    fn title(&self) -> &'static str {
        B::TITLE
    }

    fn currencies(&self) -> &'static [Currency] {
        B::CURRENCIES
    }

    fn client_label(&self, currency: Currency, _config: &ProviderConfig) -> ClientLabel {
        match currency {
            Currency::Rub => LABEL,
            Currency::Usd => LABEL_ABROAD,
        }
    }

    fn methods(&self, currency: Currency) -> Vec<PayMethod> {
        if currency == Currency::Rub {
            CHANNELS.iter().map(|(method, _)| *method).collect()
        } else {
            Vec::new()
        }
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        let mut fields = vec![
            SettingField::secret(API_TOKEN, "API-токен", B::TOKEN_HINT),
            SettingField::text(SHOP_ID, "ID магазина", B::SHOP_HINT),
        ];
        if let Some(hint) = B::ITEMS_HINT {
            fields.push(SettingField::text(ITEMS_CATEGORY, "Категория товара", hint).optional());
        }
        fields
    }

    fn is_configured(&self, config: &ProviderConfig) -> bool {
        self.validate_settings(config).is_ok()
    }

    fn validate_settings(&self, config: &ProviderConfig) -> PaymentResult<()> {
        util::require_fields(&self.settings_schema(), config)?;
        if !config.get(API_TOKEN).is_some_and(key_ok) {
            return Err(PaymentError::NotConfigured(format!(
                "API-токен {} вставлен с лишними символами: нужны латинские буквы, цифры и знаки без пробелов",
                B::TITLE
            )));
        }
        if !config.get(SHOP_ID).is_some_and(shop_ok) {
            return Err(PaymentError::NotConfigured(format!(
                "ID магазина {} — латинские буквы и цифры из кабинета",
                B::TITLE
            )));
        }
        if B::ITEMS_HINT.is_some() && !config.get(ITEMS_CATEGORY).is_none_or(category_ok) {
            return Err(PaymentError::NotConfigured(
                "Категория товара — латинские буквы, цифры, «/», «-», «_» и точка, до 64 знаков"
                    .into(),
            ));
        }
        Ok(())
    }

    fn accepts_http_webhooks(&self) -> bool {
        true
    }

    fn verifies_webhooks_by_api(&self) -> bool {
        true
    }

    fn supports_refunds(&self) -> bool {
        true
    }

    fn supports_refund_polling(&self) -> bool {
        true
    }

    async fn create_invoice(
        &self,
        config: &ProviderConfig,
        request: &InvoiceRequest,
    ) -> PaymentResult<Invoice> {
        payable::<B>(request.amount)?;
        let wire = channel(request.amount.currency, request.method.as_deref())?;
        let order = request.payment_public_id.to_string();
        let mut pairs: Vec<(&str, String)> = vec![
            ("amount", request.amount.units()),
            ("shop_id", config.require(SHOP_ID)?.to_string()),
            ("order_id", order.clone()),
            ("description", util::clip(&request.description, 255)),
            ("type", "normal".into()),
            ("currency_in", request.amount.currency.code().into()),
            ("locale", "ru".into()),
            ("ttl", request.expires_in.num_seconds().max(60).to_string()),
        ];
        if let Some(code) = wire {
            pairs.push(("payment_method", code.into()));
        }
        if let Some(email) = util::client_email(request) {
            pairs.push(("payer_data[email]", email.to_string()));
        }
        if B::ITEMS_HINT.is_some()
            && let Some(category) = config.get(ITEMS_CATEGORY)
        {
            pairs.push(("items[0][name]", util::clip(&request.description, 255)));
            pairs.push(("items[0][price]", request.amount.units()));
            pairs.push(("items[0][quantity]", "1".into()));
            pairs.push(("items[0][category]", category.to_string()));
        }
        let body = self
            .ok_json(
                config,
                reqwest::Method::POST,
                "/bill/create",
                &[],
                Some(&pairs),
            )
            .await?;
        let bill = util::safe_id(
            text(&body, "bill_id")
                .ok_or_else(|| util::bad(format!("{} не вернула номер счёта", B::TITLE)))?,
        )?;
        let pay_url = ["link_page_url", "link_url"]
            .iter()
            .filter_map(|key| body.get(key).and_then(Json::as_str))
            .find(|url| util::is_https(url))
            .ok_or_else(|| util::bad(format!("{} не вернула ссылку на оплату", B::TITLE)))?;
        Ok(Invoice {
            pay_url: pay_url.to_string(),
            external_id: Some(bill.to_string()),
            expires_at: None,
            payload: serde_json::json!({
                "bill_id": bill,
                "payment_method": wire,
            }),
        })
    }

    async fn parse_webhook(
        &self,
        config: &ProviderConfig,
        request: &WebhookRequest,
    ) -> PaymentResult<WebhookOutcome> {
        let token = config.require(API_TOKEN)?;
        let kind = route::<B>(request)?;
        let fields = form::fields(request)?;
        let get = |key: &str| util::field(&fields, key).map(str::trim);
        match kind {
            Some(REFUND_ROUTE) => {
                let (Some(amount), Some(currency), Some(bill), Some(payment), Some(id)) = (
                    get("Amount"),
                    get("Currency"),
                    get("BillId"),
                    get("PaymentId"),
                    get("Id"),
                ) else {
                    return Err(PaymentError::BadSignature);
                };
                if !signed(
                    &[amount, currency, bill, payment, id],
                    token,
                    get("SignatureValue"),
                ) {
                    return Err(PaymentError::BadSignature);
                }
                let id = util::safe_id(id)?;
                let bill = util::safe_id(bill)?;
                let currency = util::pay_currency(currency)?;
                let refunded = Amount::new(util::minor(amount, currency)?, currency);
                let mut outcome = self
                    .fetch_refund(config, &format!("{REFUND_PREFIX}{id}"))
                    .await?
                    .ok_or_else(|| util::bad(format!("номер возврата {} не прочитан", B::TITLE)))?;
                if outcome.amount != Some(refunded) {
                    return Err(util::bad(format!(
                        "сумма возврата в уведомлении не совпала с ответом {}",
                        B::TITLE
                    )));
                }
                outcome.payment = Some(self.bill_ref(config, bill, get("InvId")).await?);
                outcome.provider_txid = Some(bill.to_string());
                Ok(outcome)
            }
            Some(_) => {
                let (Some(bill), Some(payment), Some(id)) =
                    (get("BillId"), get("PaymentId"), get("Id"))
                else {
                    return Err(PaymentError::BadSignature);
                };
                if !signed(&[bill, payment, id], token, get("SignatureValue")) {
                    return Err(PaymentError::BadSignature);
                }
                let id = util::safe_id(id)?;
                let bill = util::safe_id(bill)?;
                let reference = Some(self.bill_ref(config, bill, get("InvId")).await?);
                if get("Status").is_none_or(|s| !s.eq_ignore_ascii_case("SUCCESS")) {
                    return Ok(util::skipped(
                        format!(
                            "chargeback:{id}:{}",
                            get("Status").map(|s| util::clip(s, 16)).unwrap_or_default()
                        ),
                        reference,
                        Some(bill.to_string()),
                        WebhookReply::ok(),
                    ));
                }
                Ok(WebhookOutcome {
                    event_key: format!("chargeback:{id}"),
                    payment: reference,
                    provider_txid: Some(bill.to_string()),
                    status: ProviderStatus::Refunded,
                    amount: None,
                    saved_method: None,
                    reply: WebhookReply::ok(),
                    signal: None,
                }
                .with_notice(
                    NoticeKind::Chargeback,
                    format!(
                        "{name} сообщила о чарджбэке по счёту {bill}: банк покупателя отозвал оплату. \
                         Платёж отмечен возвращённым, подписка не изменена — решите, отключать ли её",
                        name = B::TITLE
                    ),
                ))
            }
            None => {
                let Some((order, hint)) = self.payment_notice(token, &fields)? else {
                    return Ok(util::skipped(
                        format!(
                            "p2p:{}",
                            get("TrsId").map(|t| util::clip(t, 64)).unwrap_or_default()
                        ),
                        None,
                        None,
                        WebhookReply::ok(),
                    ));
                };
                let bill = self
                    .bill_of_order(config, &order, hint.as_deref())
                    .await?
                    .ok_or(PaymentError::BadSignature)?;
                bill_outcome::<B>(&bill)
            }
        }
    }

    async fn fetch_status(
        &self,
        config: &ProviderConfig,
        external_id: &str,
    ) -> PaymentResult<Option<WebhookOutcome>> {
        match self.bill(config, external_id).await? {
            Some(bill) => bill_outcome::<B>(&bill).map(Some),
            None => Err(PaymentError::Rejected(format!(
                "счёт не найден в {}",
                B::TITLE
            ))),
        }
    }

    async fn refund(
        &self,
        config: &ProviderConfig,
        request: &RefundRequest,
    ) -> PaymentResult<RefundOutcome> {
        payable::<B>(request.amount)?;
        let bill = self
            .bill(config, &request.provider_txid)
            .await?
            .ok_or_else(|| PaymentError::Rejected(format!("счёт не найден в {}", B::TITLE)))?;
        let state = bill_outcome::<B>(&bill)?;
        if state.status != ProviderStatus::Paid {
            return Err(PaymentError::Rejected(format!(
                "{} возвращает деньги только по оплаченному счёту",
                B::TITLE
            )));
        }
        let billed = state.amount.unwrap_or(request.amount);
        if request.amount.currency != billed.currency {
            return Err(PaymentError::Rejected(format!(
                "счёт {} выставлен в другой валюте",
                B::TITLE
            )));
        }
        if request.amount.minor <= 0 || request.amount.minor > billed.minor {
            return Err(PaymentError::Rejected(format!(
                "в {} по этому счёту можно вернуть не больше {}",
                B::TITLE,
                util::amount_text(billed)
            )));
        }
        let payment = self.paid_payment(config, &request.provider_txid).await?;
        let payment_id = util::safe_id(
            text(&payment, "id")
                .ok_or_else(|| util::bad(format!("у платежа {} нет номера", B::TITLE)))?,
        )?
        .to_string();
        let key = request.key.to_string();
        let refund = match self.known_refund(config, &payment_id, &key).await? {
            Some(found) => found,
            None => {
                let refunded = text(&payment, "refunded_amount")
                    .and_then(|r| util::minor(r, billed.currency).ok())
                    .unwrap_or(0);
                let full = request.amount == billed && refunded == 0;
                let mut pairs: Vec<(&str, String)> =
                    vec![("payment_id", payment_id.clone()), ("order_id", key)];
                let path = if full {
                    "/refund/full/create"
                } else {
                    pairs.push(("amount", request.amount.units()));
                    "/refund/partial/create"
                };
                unwrap_data(
                    self.ok_json(config, reqwest::Method::POST, path, &[], Some(&pairs))
                        .await?,
                )
            }
        };
        let id = util::safe_id(
            text(&refund, "id")
                .ok_or_else(|| util::bad(format!("{} не вернула номер возврата", B::TITLE)))?,
        )?
        .to_string();
        let outcome = refund_state::<B>(&refund, &format!("{REFUND_PREFIX}{id}"))?;
        if outcome.status == ProviderStatus::RefundDeclined {
            return Err(PaymentError::Rejected(format!(
                "{} отказала в возврате",
                B::TITLE
            )));
        }
        Ok(RefundOutcome {
            provider_refund_id: Some(format!("{REFUND_PREFIX}{id}")),
            completed: matches!(outcome.status, ProviderStatus::PartiallyRefunded { .. }),
        })
    }

    async fn fetch_refund(
        &self,
        config: &ProviderConfig,
        provider_refund_id: &str,
    ) -> PaymentResult<Option<WebhookOutcome>> {
        let Some(id) = provider_refund_id
            .strip_prefix(REFUND_PREFIX)
            .and_then(|id| util::safe_id(id).ok())
        else {
            return Ok(None);
        };
        let body = unwrap_data(
            self.ok_json(
                config,
                reqwest::Method::GET,
                "/refund/status",
                &[("id", id.to_string())],
                None,
            )
            .await?,
        );
        if text(&body, "id") != Some(id) {
            return Err(util::bad(format!("{} вернула другой возврат", B::TITLE)));
        }
        refund_state::<B>(&body, provider_refund_id).map(Some)
    }

    async fn check_connection(
        &self,
        config: &ProviderConfig,
        context: &CheckContext,
    ) -> ConnectionCheck {
        let name = B::TITLE;
        let balance = match self
            .ok_json(config, reqwest::Method::GET, "/merchant/balance", &[], None)
            .await
        {
            Ok(body) => body,
            Err(err) if util::keys_refused(&err) => {
                return ConnectionCheck::new(
                    CheckStatus::KeysRejected,
                    format!("{name} не приняла API-токен"),
                )
                .detail(format!("Токен есть в кабинете {name} на странице API-интеграции. Вставьте его целиком, вместе с числом и чертой в начале. После смены токена старый сразу перестаёт работать"));
            }
            Err(err) => return ConnectionCheck::failed(&err),
        };
        let shop = config.get(SHOP_ID).unwrap_or_default().to_string();
        if let Err(err) = self
            .ok_json(
                config,
                reqwest::Method::GET,
                "/bill/search",
                &[("shop_id", shop.clone()), ("per_page", "1".into())],
                None,
            )
            .await
        {
            return match err {
                PaymentError::Rejected(reason) => ConnectionCheck::new(
                    CheckStatus::SettingsRejected,
                    format!("Токен принят, но магазин {shop} не подходит: {reason}"),
                ),
                other => ConnectionCheck::failed(&other),
            };
        }
        let mut check =
            ConnectionCheck::ok(format!("API-токен принят, магазин {shop} найден в {name}"));
        if let Some(rub) = balance
            .get("balances")
            .and_then(Json::as_array)
            .and_then(|list| {
                list.iter()
                    .find(|b| text(b, "currency").is_some_and(|c| c.eq_ignore_ascii_case("RUB")))
            })
            .and_then(|b| {
                util::json_amount(b.get("balance_available"), Some(&Json::from("RUB"))).ok()
            })
        {
            check = check.detail(format!("Доступно на балансе: {}", util::amount_text(rub)));
        }
        match context.webhook_url.as_deref() {
            Some(url) => check
                .detail(format!(
                    "В настройках магазина {name} укажите Result URL {url}. Каждое уведомление об оплате панель перепроверяет запросом к API {name}"
                ))
                .detail(format!(
                    "Refund URL — {url}/{REFUND_ROUTE}, Chargeback URL — {url}/{CHARGEBACK_ROUTE}: по ним панель узнает о возвратах и чарджбэках"
                )),
            None => check.detail(
                format!("Адрес панели не задан в основных настройках: {name} некуда присылать уведомления"),
            ),
        }
    }
}
