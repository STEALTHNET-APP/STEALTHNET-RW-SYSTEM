use crate::error::{PaymentError, PaymentResult};
use crate::json::Json;
use crate::md5;
use crate::provider::*;
use crate::util;
use async_trait::async_trait;
use sn_domain::money::{Amount, Currency, PayCurrency};
use sn_domain::payment::{NoticeKind, providers};
use sn_domain::settings::SettingField;
use uuid::Uuid;

const API: &str = "https://api.1payment.com";
const PARTNER_ID: &str = "partner_id";
const PROJECT_ID: &str = "project_id";
const API_KEY: &str = "api_key";
const SHOP_URL: &str = "shop_url";
const INIT_FORM: &str = "init_form";
const STATUS_PAYMENT: &str = "status_payment";
const ID_MAX: usize = 18;
const KEY_MAX: usize = 256;
const SHOP_URL_MAX: usize = 255;
const DESCRIPTION_MAX: usize = 200;
const RETURN_MAX: usize = 512;
const UUID_LEN: usize = 36;
const PAID: &str = "3";
const DECLINED: &str = "4";
const REFUNDED: &str = "5";
const REFUNDING: &str = "9";
const NOT_FOUND: i64 = 10;
const SBP: PayMethod = PayMethod::new("sbp", "СБП", "Через приложение банка");
const CARD: PayMethod = PayMethod::new("card", "Карта", "Карты российских банков");
const SBERPAY: PayMethod = PayMethod::new("sberpay", "SberPay", "Через СберБанк Онлайн");
const METHODS: [PayMethod; 3] = [SBP, CARD, SBERPAY];
const GUARDED: [&str; 12] = [
    "currency",
    "init_price",
    "merchant_price",
    "order_id",
    "original_order_id",
    "payment_type",
    "project_id",
    "sign",
    "status",
    "test",
    "user_data",
    "user_price",
];

pub fn signature(method: &str, params: &[(&str, &str)], api_key: &str) -> String {
    let mut sorted: Vec<&(&str, &str)> = params.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let joined = sorted
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("&");
    md5::hex(format!("{method}{joined}{api_key}").as_bytes())
}

fn plain_number(raw: &str) -> String {
    match raw.split_once('.') {
        Some((whole, fraction)) if fraction.bytes().all(|b| b.is_ascii_digit()) => {
            let fraction = fraction.trim_end_matches('0');
            if fraction.is_empty() {
                whole.to_string()
            } else {
                format!("{whole}.{fraction}")
            }
        }
        _ => raw.to_string(),
    }
}

fn key_name(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn glued(value: &str) -> bool {
    GUARDED
        .iter()
        .any(|key| value.contains(&format!("&{key}=")))
}

fn signed_text(value: &Json, plain: bool, keep_empty: bool) -> Option<Option<String>> {
    match value {
        Json::String(text) => Some(Some(text.clone())),
        Json::Number(raw) if plain => Some(Some(plain_number(raw))),
        Json::Number(raw) => Some(Some(raw.clone())),
        Json::Bool(flag) => Some(Some(flag.to_string())),
        Json::Null => Some(keep_empty.then(String::new)),
        Json::Array(_) | Json::Object(_) => None,
    }
}

fn notice_signature(
    members: &[(String, Json)],
    api_key: &str,
    plain: bool,
    keep_empty: bool,
) -> Option<String> {
    let mut pairs: Vec<(&str, String)> = Vec::with_capacity(members.len());
    for (key, value) in members.iter().filter(|(key, _)| key != "sign") {
        if let Some(text) = signed_text(value, plain, keep_empty)? {
            pairs.push((key, text));
        }
    }
    let borrowed: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    Some(signature("", &borrowed, api_key))
}

fn verify(body: &Json, api_key: &str) -> bool {
    let Json::Object(members) = body else {
        return false;
    };
    let tidy = members
        .iter()
        .all(|(key, value)| key_name(key) && !value.as_str().is_some_and(glued));
    let Some(received) = body.get("sign").and_then(Json::as_str).filter(|_| tidy) else {
        return false;
    };
    let received = received.trim().to_ascii_lowercase();
    [(false, false), (true, false), (false, true), (true, true)]
        .into_iter()
        .filter_map(|(plain, keep_empty)| notice_signature(members, api_key, plain, keep_empty))
        .any(|expected| util::secret_eq(&expected, &received))
}

fn text<'a>(object: &'a Json, key: &str) -> Option<&'a str> {
    object
        .get(key)
        .and_then(Json::scalar_text)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn test_mode(value: Option<&Json>) -> bool {
    match value {
        None | Some(Json::Null) => false,
        Some(Json::Bool(flag)) => *flag,
        Some(other) => other.scalar_text().is_none_or(|raw| {
            let raw = raw.trim();
            !(raw.is_empty() || raw == "0" || raw.eq_ignore_ascii_case("false"))
        }),
    }
}

fn paid_amount(object: &Json) -> Option<Amount> {
    let raw = text(object, "merchant_price").or_else(|| text(object, "init_price"))?;
    let currency = match text(object, "currency") {
        None | Some("643") => PayCurrency::Rub,
        Some(code) => PayCurrency::parse(code).ok()?,
    };
    let minor = util::minor(&raw.replace(',', "."), currency).ok()?;
    Some(Amount::new(minor, currency))
}

fn number(raw: &str) -> Option<u64> {
    let digits = !raw.is_empty() && raw.len() <= ID_MAX && raw.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| raw.parse().ok()).flatten()
}

fn id<'a>(config: &'a ProviderConfig, key: &'static str, title: &str) -> PaymentResult<&'a str> {
    let raw = config.require(key)?;
    match number(raw) {
        Some(value) if value > 0 => Ok(raw),
        _ => Err(PaymentError::NotConfigured(format!(
            "{title} 1Payment — это число из личного кабинета"
        ))),
    }
}

fn partner(config: &ProviderConfig) -> PaymentResult<&str> {
    id(config, PARTNER_ID, "ID партнёра")
}

fn project(config: &ProviderConfig) -> PaymentResult<&str> {
    id(config, PROJECT_ID, "ID проекта")
}

fn own_project(object: &Json, own: &str) -> bool {
    text(object, "project_id").is_none_or(|raw| raw == own || number(raw) == number(own))
}

fn key_ok(value: &str) -> bool {
    value.len() <= KEY_MAX && value.bytes().all(|b| b.is_ascii_graphic())
}

fn site_ok(value: &str) -> bool {
    value.len() <= SHOP_URL_MAX
        && value.contains('.')
        && !value.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn payment_type(chosen: Option<&str>) -> PaymentResult<&'static str> {
    let code = chosen.unwrap_or(SBP.code);
    METHODS
        .iter()
        .find(|method| method.code == code)
        .map(|method| method.code)
        .ok_or_else(|| PaymentError::Rejected("этот способ оплаты недоступен".into()))
}

fn description(request: &InvoiceRequest) -> String {
    let words = request
        .description
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    util::clip(&words, DESCRIPTION_MAX)
}

fn back_url(request: &InvoiceRequest) -> Option<String> {
    util::return_url(request).filter(|url| util::is_https(url) && url.len() <= RETURN_MAX)
}

fn error_code(reply: &util::Reply) -> Option<i64> {
    Json::parse(&reply.body)?
        .get("error_code")?
        .scalar_text()?
        .trim()
        .parse()
        .ok()
        .filter(|code| *code != 0 || !reply.is_success())
}

fn explained(code: i64) -> String {
    match code {
        1 => "общая ошибка 1Payment, причину подскажет её поддержка".into(),
        2 => "1Payment не приняла подпись запроса: проверьте API-ключ проекта".into(),
        3 => {
            "этот метод API не подключён к проекту 1Payment, его включает менеджер 1Payment".into()
        }
        4 => "1Payment не нашла партнёра: проверьте ID партнёра".into(),
        5 => "1Payment не нашла проект: проверьте ID проекта".into(),
        6 => "этот способ оплаты не подключён к проекту 1Payment".into(),
        8 => "1Payment не приняла номер платежа: такой номер у неё уже есть".into(),
        NOT_FOUND => "платёж не найден в 1Payment".into(),
        11 => {
            "1Payment не принимает оплату с этого сайта: проверьте адрес сайта в настройках".into()
        }
        other => format!("1Payment отклонила запрос, код ошибки {other}"),
    }
}

fn failure(reply: &util::Reply) -> PaymentError {
    match error_code(reply) {
        Some(code) if !matches!(reply.status, 429 | 500..=599) => {
            PaymentError::Rejected(explained(code))
        }
        _ => reply.failure(None),
    }
}

fn refund_notice(object: &Json, status: &str, order: Option<&str>, refund: bool) -> WebhookOutcome {
    let paid = if refund {
        text(object, "original_order_id").and_then(|id| util::safe_id(id).ok())
    } else {
        order
    };
    let reference = text(object, "user_data")
        .filter(|_| !refund)
        .and_then(|raw| util::public_ref(Some(raw)))
        .or_else(|| paid.map(|id| PaymentRef::ProviderTxid(id.to_string())));
    let skipped = util::skipped(
        format!("refund:{}:{status}", order.unwrap_or_default()),
        reference,
        None,
        WebhookReply::ok(),
    );
    if status != REFUNDED {
        return skipped;
    }
    let target = paid
        .map(|id| format!(" по платежу {id}"))
        .unwrap_or_default();
    skipped.with_notice(
        NoticeKind::RefundReported,
        format!(
            "1Payment сообщила о возврате{target}. Панель сама его не проводит: сверьте сумму в кабинете 1Payment \
             и отметьте возврат у платежа — «Вернуть» → «Уже вернули вне панели»"
        ),
    )
}

fn transaction(object: &Json, own: &str) -> PaymentResult<WebhookOutcome> {
    let status = text(object, "status").ok_or_else(|| util::bad("нет статуса платежа"))?;
    let status = util::clip(status, 8);
    let order = text(object, "order_id").map(util::safe_id).transpose()?;
    let shown = order.unwrap_or_default();
    let reference = util::public_ref(text(object, "user_data"))
        .or_else(|| order.map(|id| PaymentRef::ProviderTxid(id.to_string())));
    if test_mode(object.get("test")) {
        tracing::warn!(
            provider = providers::ONEPAYMENT,
            order = shown,
            "тестовая оплата 1Payment не засчитана"
        );
        return Ok(util::skipped(
            format!("{shown}:{status}:test"),
            reference,
            None,
            WebhookReply::ok(),
        ));
    }
    if !own_project(object, own) {
        tracing::warn!(
            provider = providers::ONEPAYMENT,
            order = shown,
            "оплата другого проекта 1Payment не засчитана"
        );
        return Ok(util::skipped(
            format!("{shown}:{status}:project"),
            None,
            None,
            WebhookReply::ok(),
        ));
    }
    let refund = text(object, "payment_type").is_some_and(|t| t.eq_ignore_ascii_case("refund"));
    if refund || matches!(status.as_str(), REFUNDED | REFUNDING) {
        return Ok(refund_notice(object, &status, order, refund));
    }
    let outcome = |event: &str, state: ProviderStatus, txid: Option<&str>| WebhookOutcome {
        event_key: format!("{shown}:{event}"),
        payment: reference.clone(),
        provider_txid: txid.map(str::to_string),
        status: state,
        amount: paid_amount(object),
        saved_method: None,
        reply: WebhookReply::ok(),
        signal: None,
    };
    Ok(match status.as_str() {
        PAID => {
            let txid = order.ok_or_else(|| util::bad("нет order_id"))?;
            outcome("paid", ProviderStatus::Paid, Some(txid))
        }
        DECLINED => outcome("failed", ProviderStatus::Failed, None),
        other => util::skipped(
            format!("{shown}:{other}"),
            reference,
            None,
            WebhookReply::ok(),
        ),
    })
}

pub struct OnePayment {
    http: sn_egress::Http,
    api_base: String,
}

impl Default for OnePayment {
    fn default() -> Self {
        Self::new()
    }
}

impl OnePayment {
    pub fn new() -> Self {
        Self::with_api_base(API)
    }

    pub fn with_api_base(api_base: impl Into<String>) -> Self {
        OnePayment {
            http: http_client(providers::ONEPAYMENT),
            api_base: api_base.into().trim_end_matches('/').to_string(),
        }
    }

    async fn call(
        &self,
        config: &ProviderConfig,
        method: &str,
        params: &[(&str, String)],
    ) -> PaymentResult<util::Reply> {
        let key = config.require(API_KEY)?;
        let mut sent: Vec<(&str, String)> = vec![
            (PARTNER_ID, partner(config)?.to_string()),
            (PROJECT_ID, project(config)?.to_string()),
        ];
        sent.extend(params.iter().cloned());
        let pairs: Vec<(&str, &str)> = sent.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let sign = signature(method, &pairs, key);
        sent.push(("sign", sign));
        util::send(
            self.http
                .post(format!("{}/{method}", self.api_base))
                .header(
                    reqwest::header::CONTENT_TYPE,
                    "application/x-www-form-urlencoded",
                )
                .header(reqwest::header::ACCEPT, "application/json")
                .body(crate::form::encode(&sent)),
        )
        .await
    }

    async fn status(
        &self,
        config: &ProviderConfig,
        key: &'static str,
        value: &str,
    ) -> PaymentResult<Option<Json>> {
        let reply = self
            .call(config, STATUS_PAYMENT, &[(key, value.to_string())])
            .await?;
        match error_code(&reply) {
            Some(NOT_FOUND) => return Ok(None),
            Some(_) => return Err(failure(&reply)),
            None if !reply.is_success() => return Err(failure(&reply)),
            None => {}
        }
        let parsed = reply.json()?;
        let same = text(&parsed, key).is_some_and(|found| match key {
            "user_data" => found.eq_ignore_ascii_case(value),
            _ => found == value,
        });
        if !same {
            return Err(util::bad("1Payment вернула другой платёж"));
        }
        Ok(Some(parsed))
    }
}

#[async_trait]
impl PaymentProvider for OnePayment {
    fn api_url(&self, _config: &ProviderConfig) -> Option<String> {
        Some(self.api_base.clone())
    }

    fn id(&self) -> &'static str {
        providers::ONEPAYMENT
    }

    fn title(&self) -> &'static str {
        "1Payment"
    }

    fn currencies(&self) -> &'static [Currency] {
        &[Currency::Rub]
    }

    fn client_label(&self, _currency: Currency, _config: &ProviderConfig) -> ClientLabel {
        ClientLabel {
            title: SBP.title,
            hint: SBP.hint,
        }
    }

    fn methods(&self, currency: Currency) -> Vec<PayMethod> {
        match currency {
            Currency::Rub => METHODS.to_vec(),
            Currency::Usd => Vec::new(),
        }
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::text(
                PARTNER_ID,
                "ID партнёра",
                "Число, номер вашего аккаунта в 1Payment. Если его не видно в личном кабинете, спросите менеджера 1Payment",
            ),
            SettingField::text(
                PROJECT_ID,
                "ID проекта",
                "Личный кабинет 1Payment → «Проекты», число",
            ),
            SettingField::secret(
                API_KEY,
                "API-ключ проекта",
                "«Проекты» → карандаш у проекта. Если у проекта своего ключа нет, действует общий: «Настройки» → «Настройки API»",
            ),
            SettingField::text(
                SHOP_URL,
                "Адрес сайта",
                "Адрес сайта, который согласован для проекта в 1Payment, например https://example.com",
            ),
        ]
    }

    fn is_configured(&self, config: &ProviderConfig) -> bool {
        self.validate_settings(config).is_ok()
    }

    fn validate_settings(&self, config: &ProviderConfig) -> PaymentResult<()> {
        util::require_fields(&self.settings_schema(), config)?;
        partner(config)?;
        project(config)?;
        if !config.get(API_KEY).is_some_and(key_ok) {
            return Err(PaymentError::NotConfigured(
                "API-ключ 1Payment вставлен с лишними символами: нужны латинские буквы, цифры и знаки без пробелов".into(),
            ));
        }
        if !config.get(SHOP_URL).is_some_and(site_ok) {
            return Err(PaymentError::NotConfigured(
                "адрес сайта для 1Payment указан неверно: нужен адрес вида https://example.com"
                    .into(),
            ));
        }
        Ok(())
    }

    fn accepts_http_webhooks(&self) -> bool {
        true
    }

    fn polls_by_payment_id(&self) -> bool {
        true
    }

    async fn create_invoice(
        &self,
        config: &ProviderConfig,
        request: &InvoiceRequest,
    ) -> PaymentResult<Invoice> {
        util::require_currency(request.amount, PayCurrency::Rub)?;
        let kind = payment_type(request.method.as_deref())?;
        let order = request.payment_public_id.to_string();
        let mut params = vec![
            ("amount", request.amount.units()),
            ("payment_type", kind.to_string()),
            ("shop_url", config.require(SHOP_URL)?.to_string()),
            ("user_data", order.clone()),
            ("user_id", request.client.public_id.to_string()),
        ];
        let about = description(request);
        if !about.is_empty() {
            params.push(("description", about));
        }
        if let Some(url) = back_url(request) {
            params.push(("success_url", url.clone()));
            params.push(("failure_url", url));
        }
        let reply = self.call(config, INIT_FORM, &params).await?;
        if !reply.is_success() || error_code(&reply).is_some() {
            return Err(failure(&reply));
        }
        let parsed = reply.json()?;
        let pay_url = text(&parsed, "url")
            .filter(|url| util::is_https(url))
            .ok_or_else(|| util::bad("1Payment не вернула ссылку на оплату"))?;
        Ok(Invoice {
            pay_url: pay_url.to_string(),
            external_id: None,
            expires_at: None,
            payload: serde_json::json!({ "user_data": order, "payment_type": kind }),
        })
    }

    async fn parse_webhook(
        &self,
        config: &ProviderConfig,
        request: &WebhookRequest,
    ) -> PaymentResult<WebhookOutcome> {
        let key = config.require(API_KEY)?;
        let own = project(config)?;
        if request
            .route_suffix
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            return Err(util::bad(
                "у 1Payment один адрес уведомлений, без дополнительной части",
            ));
        }
        let body = Json::parse(&request.body).ok_or(PaymentError::BadSignature)?;
        if !verify(&body, key) {
            return Err(PaymentError::BadSignature);
        }
        transaction(&body, own)
    }

    async fn confirm_repeat(
        &self,
        config: &ProviderConfig,
        outcome: &WebhookOutcome,
    ) -> PaymentResult<bool> {
        let Some(order) = outcome
            .provider_txid
            .as_deref()
            .and_then(|txid| util::safe_id(txid).ok())
        else {
            return Ok(false);
        };
        let Some(found) = self.status(config, "order_id", order).await? else {
            return Ok(false);
        };
        let found = transaction(&found, project(config)?)?;
        Ok(found.status == ProviderStatus::Paid
            && found.payment == outcome.payment
            && found.provider_txid == outcome.provider_txid
            && found.amount.is_some()
            && found.amount == outcome.amount)
    }

    async fn fetch_status(
        &self,
        config: &ProviderConfig,
        external_id: &str,
    ) -> PaymentResult<Option<WebhookOutcome>> {
        let raw = external_id.trim();
        let own = project(config)?;
        if raw.len() == UUID_LEN
            && let Ok(public) = Uuid::parse_str(raw)
        {
            return match self
                .status(config, "user_data", &public.to_string())
                .await?
            {
                Some(found) => transaction(&found, own).map(Some),
                None => Ok(Some(util::skipped(
                    format!("{public}:none"),
                    Some(PaymentRef::PublicId(public)),
                    None,
                    WebhookReply::ok(),
                ))),
            };
        }
        match self.status(config, "order_id", util::safe_id(raw)?).await? {
            Some(found) => transaction(&found, own).map(Some),
            None => Err(PaymentError::Rejected(explained(NOT_FOUND))),
        }
    }

    async fn check_connection(
        &self,
        config: &ProviderConfig,
        context: &CheckContext,
    ) -> ConnectionCheck {
        let probe = Uuid::nil().to_string();
        let reply = match self
            .call(config, STATUS_PAYMENT, &[("user_data", probe)])
            .await
        {
            Ok(reply) => reply,
            Err(err) => return ConnectionCheck::failed(&err),
        };
        match error_code(&reply) {
            Some(NOT_FOUND) => {}
            Some(2) => {
                return ConnectionCheck::new(
                    CheckStatus::KeysRejected,
                    "1Payment не приняла подпись запроса: проверьте API-ключ",
                )
                .detail(
                    "Ключ есть в личном кабинете 1Payment: «Проекты» → карандаш у проекта. Если у проекта своего ключа нет, возьмите общий: «Настройки» → «Настройки API»",
                );
            }
            Some(3) => {
                return ConnectionCheck::new(
                    CheckStatus::SettingsRejected,
                    "1Payment не даёт этому проекту проверять статус платежей",
                )
                .detail(
                    "Метод status_payment подключает менеджер 1Payment. Без него панель не узнает об оплате, если уведомление не дошло",
                );
            }
            Some(4) => {
                return ConnectionCheck::new(
                    CheckStatus::SettingsRejected,
                    "1Payment не нашла партнёра с таким ID",
                );
            }
            Some(5) => {
                return ConnectionCheck::new(
                    CheckStatus::SettingsRejected,
                    "1Payment не нашла проект с таким ID",
                )
                .detail("ID проекта есть в личном кабинете 1Payment в разделе «Проекты»");
            }
            None if matches!(reply.status, 401 | 403) => {
                return ConnectionCheck::new(
                    CheckStatus::KeysRejected,
                    format!("1Payment отказала в запросе (HTTP {})", reply.status),
                )
                .detail(
                    "Если в кабинете 1Payment заполнен «Белый список IP», добавьте в него IP-адрес сервера панели",
                );
            }
            None if reply.is_success() => {
                return ConnectionCheck::failed(&util::bad(
                    "1Payment ответила не так, как описано в её документации",
                ));
            }
            _ => return ConnectionCheck::failed(&failure(&reply)),
        }
        let check = ConnectionCheck::ok("1Payment приняла ключ, ID партнёра и ID проекта");
        let check = match context.webhook_url.as_deref() {
            Some(url) => check.detail(format!(
                "В кабинете 1Payment укажите в настройках проекта адрес уведомлений (notify_url): {url}"
            )),
            None => check.detail(
                "Адрес панели не задан в основных настройках: 1Payment некуда присылать уведомления",
            ),
        };
        check.detail(
            "Способы оплаты и адрес сайта этим запросом не проверить: 1Payment проверяет их, когда создаётся счёт",
        )
    }
}

#[cfg(test)]
mod tests;
