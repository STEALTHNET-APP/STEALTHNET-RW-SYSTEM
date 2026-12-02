use crate::error::{PaymentError, PaymentResult};
use crate::json::Json;
use crate::provider::*;
use crate::util;
use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use sn_domain::money::{Amount, Currency, Money, PayCurrency, minor_to_units, parse_units};
use sn_domain::payment::{NoticeKind, providers};
use sn_domain::settings::SettingField;
use uuid::Uuid;

const API: &str = "https://api.hot-labs.org";
const PAGE: &str = "https://pay.hot-labs.org/payment";
const TOKEN: &str = "api_token";
const ITEM: &str = "item_id";
const COIN: &str = "token";
const COIN_CODES: &[&str] = &["usdc", "usdt"];
const RATE: &str = "rub_rate";
const RATE_MAX: i64 = 10_000_000;
const TOKEN_MAX: usize = 4096;
const ITEM_MAX: usize = 128;
const LIST_LIMIT: &str = "100";
const STATUS_UPDATE: &str = "PAYMENT_STATUS_UPDATE";
const SUCCESS: &str = "SUCCESS";
const REFUNDED: &str = "REFUNDED";
const UNREADABLE_TOKEN: &str = "Incorrect data input";
const WHERE_TOKEN: &str = "Токен берётся в кабинете HOT Pay: pay.hot-labs.org/admin → Developers → поле «HOT Pay Partner API JWT», кнопка Copy. API Key из таблицы ниже не подходит: он для виджета HOT Connect";
const LABEL: ClientLabel = ClientLabel {
    title: "Криптовалюта",
    hint: "USDT и другие монеты",
};

struct Coin {
    code: &'static str,
    symbol: &'static str,
    token_id: &'static str,
    decimals: u32,
}

static COINS: [Coin; 2] = [
    Coin {
        code: "usdc",
        symbol: "USDC",
        token_id: "nep141:17208628f84f5d6ad33f0da3bbbeb27ffcb398eac501a31bd6ad2011e36133a1",
        decimals: 6,
    },
    Coin {
        code: "usdt",
        symbol: "USDT",
        token_id: "nep141:usdt.tether-token.near",
        decimals: 6,
    },
];

fn bare(token_id: &str) -> String {
    let lower = token_id.trim().to_ascii_lowercase();
    match lower.strip_prefix("nep141:") {
        Some(rest) => rest.to_string(),
        None => lower,
    }
}

impl Coin {
    fn matches(&self, token_id: &str) -> bool {
        bare(token_id) == bare(self.token_id) || token_id.trim().eq_ignore_ascii_case(self.symbol)
    }

    fn unit_scale(&self) -> u128 {
        10u128.pow(self.decimals)
    }

    fn cent_scale(&self) -> u128 {
        10u128.pow(self.decimals.saturating_sub(2))
    }
}

fn coin_named(token_id: &str) -> String {
    COINS
        .iter()
        .find(|c| c.matches(token_id))
        .map(|c| c.symbol.to_string())
        .unwrap_or_else(|| {
            let shown = util::clip(token_id.trim(), 80);
            if shown.is_empty() {
                "неизвестном токене".to_string()
            } else {
                format!("токене {shown}")
            }
        })
}

struct Keys<'a> {
    token: &'a str,
    item: &'a str,
    coin: &'static Coin,
    rate: Option<i64>,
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
    let token = without_bearer(config.require(TOKEN)?);
    if token.is_empty() || token.len() > TOKEN_MAX || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(PaymentError::NotConfigured(
            "токен HOT Pay вставлен с лишними символами: нужен текст без пробелов и переносов строк"
                .into(),
        ));
    }
    let item = config.require(ITEM)?;
    if item.len() > ITEM_MAX
        || !item
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(PaymentError::NotConfigured(
            "ID платёжной ссылки HOT Pay — латинские буквы и цифры, которые стоят после item_id= в адресе ссылки".into(),
        ));
    }
    let code = config.get(COIN).unwrap_or("usdc");
    let coin = COINS
        .iter()
        .find(|c| c.code.eq_ignore_ascii_case(code))
        .ok_or_else(|| {
            PaymentError::NotConfigured("токен оплаты HOT Pay — USDC или USDT".into())
        })?;
    let rate = rub_rate(config)?;
    Ok(Keys {
        token,
        item,
        coin,
        rate,
    })
}

fn rub_rate(config: &ProviderConfig) -> PaymentResult<Option<i64>> {
    let Some(raw) = config.get(RATE) else {
        return Ok(None);
    };
    let normalized: String = raw
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if c == ',' { '.' } else { c })
        .collect();
    match parse_units(&normalized, PayCurrency::Rub) {
        Some(minor) if (1..=RATE_MAX).contains(&minor) => Ok(Some(minor)),
        _ => Err(PaymentError::NotConfigured(
            "курс рубля для HOT Pay — сколько рублей стоит 1 USDT или USDC, например 95.50".into(),
        )),
    }
}

fn rate_text(rate: i64) -> String {
    match rate % 100 {
        0 => format!("{}\u{a0}₽", rate / 100),
        kopecks => format!("{},{kopecks:02}\u{a0}₽", rate / 100),
    }
}

fn text<'a>(object: &'a Json, key: &str) -> Option<&'a str> {
    object
        .get(key)
        .and_then(Json::scalar_text)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn status_of(record: &Json) -> String {
    text(record, "status")
        .unwrap_or_default()
        .to_ascii_uppercase()
}

fn same_item(record: &Json, keys: &Keys<'_>) -> bool {
    text(record, "item_id").is_some_and(|item| item.eq_ignore_ascii_case(keys.item))
}

fn memo_of(record: &Json) -> Option<Uuid> {
    text(record, "memo").and_then(|m| Uuid::parse_str(m).ok())
}

fn timestamp(record: &Json) -> i64 {
    text(record, "timestamp")
        .and_then(|t| t.parse::<i64>().ok())
        .unwrap_or(i64::MAX)
}

fn transaction(record: &Json) -> PaymentResult<String> {
    let trx =
        text(record, "near_trx").ok_or_else(|| util::bad("в платеже HOT Pay нет near_trx"))?;
    if trx.len() > 128
        || !trx
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(util::bad("near_trx платежа HOT Pay в недопустимом формате"));
    }
    Ok(trx.to_string())
}

fn decimal_units(raw: &str, decimals: u32) -> Option<u128> {
    let raw = raw.trim();
    let (whole, fraction) = raw.split_once('.').unwrap_or((raw, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let width = usize::try_from(decimals).ok()?;
    let mut digits: String = fraction.chars().take(width).collect();
    while digits.len() < width {
        digits.push('0');
    }
    let whole: u128 = whole.parse().ok()?;
    let part: u128 = if digits.is_empty() {
        0
    } else {
        digits.parse().ok()?
    };
    whole.checked_mul(10u128.pow(decimals))?.checked_add(part)
}

fn smallest_units(record: &Json) -> Option<u128> {
    let raw = text(record, "amount")?;
    if raw.len() > 38 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok()
}

fn float_agrees(record: &Json, units: u128, coin: &Coin) -> bool {
    match text(record, "amount_float") {
        None => true,
        Some(raw) => {
            decimal_units(raw, coin.decimals).is_some_and(|reported| reported.abs_diff(units) <= 1)
        }
    }
}

fn token_units(units: u128, coin: &Coin) -> String {
    let scale = coin.unit_scale();
    let width = usize::try_from(coin.decimals).unwrap_or(0);
    let fraction = format!("{:0width$}", units % scale, width = width);
    let fraction = fraction.trim_end_matches('0');
    if fraction.is_empty() {
        format!("{}", units / scale)
    } else {
        format!("{}.{fraction}", units / scale)
    }
}

fn received(units: u128, coin: &Coin) -> Option<Amount> {
    let cents = i64::try_from(units / coin.cent_scale()).ok()?;
    Some(Amount::new(cents, PayCurrency::Usd))
}

struct Quote {
    cents: i64,
    rate: Option<i64>,
}

fn quote(amount: Amount, rate: Option<i64>) -> PaymentResult<Quote> {
    let rate = match amount.currency {
        PayCurrency::Usd => None,
        PayCurrency::Rub => Some(rate.ok_or_else(|| {
            PaymentError::NotConfigured(
                "в настройках HOT Pay не задан курс рубля: без него счёт в рублях не выставить"
                    .into(),
            )
        })?),
        PayCurrency::Xtr => {
            return Err(PaymentError::UnsupportedCurrency(
                amount.currency.code().into(),
            ));
        }
    };
    if amount.minor <= 0 {
        return Err(PaymentError::Rejected(
            "сумма счёта HOT Pay должна быть больше нуля".into(),
        ));
    }
    let cents = match rate {
        None => amount.minor,
        Some(rate) => {
            let rate = i128::from(rate);
            i64::try_from((i128::from(amount.minor) * 100 + rate - 1) / rate)
                .map_err(|_| PaymentError::Rejected("сумма счёта HOT Pay слишком велика".into()))?
        }
    };
    Ok(Quote { cents, rate })
}

fn panel_host(webhook_url: &str) -> Option<String> {
    reqwest::Url::parse(webhook_url)
        .ok()?
        .host_str()
        .map(str::to_ascii_lowercase)
}

fn back_url(request: &InvoiceRequest) -> Option<String> {
    let host = panel_host(&request.webhook_url)?;
    let own = |raw: &str| {
        reqwest::Url::parse(raw.trim()).ok().filter(|url| {
            url.scheme() == "https"
                && url
                    .host_str()
                    .is_some_and(|h| h.eq_ignore_ascii_case(&host))
        })
    };
    request
        .return_url
        .as_deref()
        .and_then(own)
        .or_else(|| util::origin(&request.webhook_url).and_then(|o| own(&o)))
        .map(String::from)
}

fn domain_only(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    let without_scheme = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .unwrap_or(&lower);
    let host = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    let host = host.split(':').next().unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

fn expiry(token: &str) -> Option<DateTime<Utc>> {
    let mut parts = token.split('.');
    let (_, payload, _) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let raw = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let claims = Json::parse(&raw)?;
    let seconds: i64 = text(&claims, "exp")?.parse().ok()?;
    DateTime::from_timestamp(seconds, 0)
}

fn looks_like_jwt(token: &str) -> bool {
    token.starts_with("eyJ") && token.split('.').count() == 3
}

fn api_message(body: &[u8]) -> Option<String> {
    let parsed = Json::parse(body)?;
    let found = parsed.get("detail")?;
    found
        .as_str()
        .map(str::to_string)
        .or_else(|| {
            found
                .as_array()
                .and_then(|items| items.first())
                .and_then(|item| text(item, "msg"))
                .map(str::to_string)
        })
        .filter(|m| !m.trim().is_empty())
}

fn unreadable_token(reply: &util::Reply) -> bool {
    reply.status >= 500 && api_message(&reply.body).as_deref() == Some(UNREADABLE_TOKEN)
}

fn failure(reply: &util::Reply) -> PaymentError {
    if matches!(reply.status, 401 | 403) || unreadable_token(reply) {
        return PaymentError::Rejected(util::KEYS_REFUSED.into());
    }
    reply.failure(api_message(&reply.body).as_deref())
}

fn records(reply: &util::Reply) -> PaymentResult<Vec<Json>> {
    if reply.status == 404 {
        return Ok(Vec::new());
    }
    if !reply.is_success() {
        return Err(failure(reply));
    }
    let parsed = reply.json()?;
    let list = parsed
        .get("payments")
        .and_then(Json::as_array)
        .or_else(|| parsed.as_array())
        .ok_or_else(|| util::bad("HOT Pay ответил без списка платежей"))?;
    Ok(list.to_vec())
}

fn base_outcome(order: Uuid, trx: &str) -> WebhookOutcome {
    WebhookOutcome {
        event_key: format!("{trx}:success"),
        payment: Some(PaymentRef::PublicId(order)),
        provider_txid: Some(trx.to_string()),
        status: ProviderStatus::Paid,
        amount: None,
        saved_method: None,
        reply: WebhookReply::ok(),
        signal: None,
    }
}

fn held(base: WebhookOutcome, trx: &str, why: String) -> WebhookOutcome {
    WebhookOutcome {
        event_key: format!("{trx}:held"),
        status: ProviderStatus::Held,
        amount: None,
        ..base
    }
    .with_notice(NoticeKind::ManualCredit, why)
}

fn settled(record: &Json, keys: &Keys<'_>, order: Uuid) -> PaymentResult<WebhookOutcome> {
    let trx = transaction(record)?;
    let base = base_outcome(order, &trx);
    let token = text(record, "token_id").unwrap_or_default();
    if !keys.coin.matches(token) {
        return Ok(held(
            base,
            &trx,
            format!(
                "Оплата HOT Pay (near_trx {trx}) пришла в {} вместо {}: панель её не пересчитывает и сама не засчитывает. Сверьте платёж в кабинете HOT Pay, затем выдайте заказ или верните деньги. Чтобы так не повторялось, выберите в настройках HOT Pay тот же токен, что в платёжной ссылке",
                coin_named(token),
                keys.coin.symbol
            ),
        ));
    }
    let Some(units) = smallest_units(record) else {
        return Ok(held(
            base,
            &trx,
            format!(
                "HOT Pay подтвердил оплату (near_trx {trx}), но не сообщил сумму в минимальных единицах {}: сверьте сумму в кабинете HOT Pay, затем выдайте заказ или верните деньги",
                keys.coin.symbol
            ),
        ));
    };
    if !float_agrees(record, units, keys.coin) {
        return Ok(held(
            base,
            &trx,
            format!(
                "Сумма оплаты HOT Pay (near_trx {trx}) не сходится сама с собой: {units} минимальных единиц — это {} {}, а amount_float говорит {}. Сверьте сумму в кабинете HOT Pay, затем выдайте заказ или верните деньги",
                token_units(units, keys.coin),
                keys.coin.symbol,
                util::clip(text(record, "amount_float").unwrap_or_default(), 40)
            ),
        ));
    }
    let Some(amount) = received(units, keys.coin) else {
        return Ok(held(
            base,
            &trx,
            format!("Сумма оплаты HOT Pay (near_trx {trx}) слишком велика, сверьте её вручную"),
        ));
    };
    Ok(WebhookOutcome {
        amount: Some(amount),
        ..base
    })
}

fn refunded(record: &Json) -> PaymentResult<WebhookOutcome> {
    let trx = transaction(record)?;
    Ok(WebhookOutcome {
        event_key: format!("{trx}:refunded"),
        payment: Some(PaymentRef::ProviderTxid(trx.clone())),
        provider_txid: Some(trx),
        status: ProviderStatus::Refunded,
        amount: None,
        saved_method: None,
        reply: WebhookReply::ok(),
        signal: None,
    })
}

fn open(order: Uuid, status: &str) -> WebhookOutcome {
    util::skipped(
        format!("{order}:{}", util::clip(&status.to_ascii_lowercase(), 24)),
        Some(PaymentRef::PublicId(order)),
        None,
        WebhookReply::ok(),
    )
}

fn price_of(item: &Json) -> Option<String> {
    ["amount", "price"]
        .iter()
        .filter_map(|key| text(item, key))
        .find(|raw| !raw.trim_start_matches(['0', '.']).is_empty())
        .map(|raw| util::clip(raw, 32))
}

fn token_refused(keys: &Keys<'_>, said: Option<String>) -> ConnectionCheck {
    let mut check = ConnectionCheck::new(CheckStatus::KeysRejected, "HOT Pay не принял токен")
        .detail(WHERE_TOKEN);
    if let Some(said) = said {
        check = check.detail(format!("Ответ HOT Pay: «{}»", util::clip(&said, 120)));
    }
    if !looks_like_jwt(keys.token) {
        check = check.detail(
            "Вставленный токен не похож на JWT: он должен начинаться с eyJ и состоять из трёх частей через точку",
        );
    } else if let Some(until) = expiry(keys.token).filter(|until| *until <= Utc::now()) {
        check = check.detail(format!(
            "Срок токена истёк {}: скопируйте новый в разделе Developers",
            until.format("%d.%m.%Y %H:%M UTC")
        ));
    }
    check
}

fn compare_item(
    mut check: ConnectionCheck,
    item: &Json,
    keys: &Keys<'_>,
    context: &CheckContext,
) -> ConnectionCheck {
    let mut problems: Vec<String> = Vec::new();
    match text(item, "token").or_else(|| text(item, "token_id")) {
        Some(token) if keys.coin.matches(token) => {
            check = check.detail(format!("Ссылка принимает {}", keys.coin.symbol));
        }
        Some(token) => problems.push(format!(
            "Ссылка принимает оплату в {}, а в настройках выбран {}. Выберите тот же токен, что Payment Token ссылки: панель засчитывает только USDC и USDT",
            coin_named(token),
            keys.coin.symbol
        )),
        None => {
            check = check.detail(
                "HOT Pay не показал токен ссылки: сверьте Payment Token с полем «Токен оплаты» вручную",
            );
        }
    }
    if let Some(price) = price_of(item) {
        problems.push(format!(
            "У ссылки задана цена {price}: очистите Product Price, иначе HOT Pay возьмёт её вместо суммы счёта"
        ));
    }
    let host = context.webhook_url.as_deref().and_then(panel_host);
    match (text(item, "redirect_url").map(domain_only), host.as_deref()) {
        (Some(domain), Some(host)) if domain == domain_only(host) => {}
        (Some(domain), Some(host)) => problems.push(format!(
            "В поле Redirect Domain ссылки стоит {domain}, а панель работает на {host}: с таким доменом HOT Pay не даст оплатить. Впишите {host}"
        )),
        (None, Some(host)) => {
            check = check.detail(format!(
                "Redirect Domain у ссылки не задан: после оплаты клиент останется на странице HOT Pay. Чтобы HOT Pay возвращал клиента в панель, впишите {host} — только домен, без https:// и пути"
            ));
        }
        (_, None) => {}
    }
    if let Some(expected) = context.webhook_url.as_deref() {
        let label = "Webhook URL платёжной ссылки".to_string();
        match item.get("webhook_url") {
            None => {
                check = check.detail(format!(
                    "HOT Pay не показывает адрес уведомлений ссылки: проверьте, что в Webhook URL стоит {expected}"
                ));
            }
            Some(value) => {
                let current = value.as_str().map(str::trim).filter(|s| !s.is_empty());
                let hook = match current {
                    None => HookCheck {
                        label,
                        state: HookState::Off,
                        address: None,
                        note: Some(
                            "Без адреса уведомлений оплата засчитывается только опросом, пока счёт не закрылся".into(),
                        ),
                    },
                    Some(address) if same_hook(expected, address) => HookCheck {
                        label,
                        state: HookState::Same,
                        address: None,
                        note: None,
                    },
                    Some(address) => HookCheck {
                        label,
                        state: HookState::Other,
                        address: Some(hook_address(address)),
                        note: None,
                    },
                };
                check.hooks.push(hook);
            }
        }
    }
    if problems.is_empty() {
        return check;
    }
    let mut failed = ConnectionCheck::new(
        CheckStatus::SettingsRejected,
        "Токен принят, но платёжную ссылку HOT Pay нужно поправить",
    );
    failed.details = problems;
    failed.details.extend(check.details);
    failed.hooks = check.hooks;
    failed
}

pub struct HotPay {
    http: sn_egress::Http,
    api: String,
    page: String,
}

impl Default for HotPay {
    fn default() -> Self {
        Self::new()
    }
}

impl HotPay {
    pub fn new() -> Self {
        HotPay {
            http: http_client(providers::HOTPAY),
            api: API.to_string(),
            page: PAGE.to_string(),
        }
    }

    pub fn with_api_base(api_base: impl Into<String>) -> Self {
        HotPay {
            http: http_client(providers::HOTPAY),
            api: api_base.into().trim_end_matches('/').to_string(),
            page: PAGE.to_string(),
        }
    }

    fn listing(&self, keys: &Keys<'_>) -> reqwest::RequestBuilder {
        self.http
            .get(format!("{}/partners/processed_payments", self.api))
            .header(reqwest::header::AUTHORIZATION, keys.token)
            .header(reqwest::header::ACCEPT, "application/json")
    }

    async fn payments_of(&self, keys: &Keys<'_>, order: Uuid) -> PaymentResult<Vec<Json>> {
        let memo = order.to_string();
        let reply = util::send(
            self.listing(keys)
                .query(&[("memo", memo.as_str()), ("limit", LIST_LIMIT)]),
        )
        .await?;
        Ok(records(&reply)?
            .into_iter()
            .filter(|record| memo_of(record) == Some(order))
            .collect())
    }

    async fn item(&self, keys: &Keys<'_>) -> PaymentResult<Option<Json>> {
        let reply = util::send(
            self.http
                .get(format!("{}/partners/merchant_item", self.api))
                .query(&[("item_id", keys.item)])
                .header(reqwest::header::ACCEPT, "application/json"),
        )
        .await?;
        if reply.status == 404 {
            return Ok(None);
        }
        if !reply.is_success() {
            return Err(failure(&reply));
        }
        Ok(Some(reply.json()?))
    }
}

#[async_trait]
impl PaymentProvider for HotPay {
    fn api_url(&self, _config: &ProviderConfig) -> Option<String> {
        Some(self.api.clone())
    }

    fn id(&self) -> &'static str {
        providers::HOTPAY
    }

    fn title(&self) -> &'static str {
        "HOT Pay"
    }

    fn currencies(&self) -> &'static [Currency] {
        &[Currency::Usd, Currency::Rub]
    }

    fn fixed_amounts(&self, config: &ProviderConfig, currency: Currency) -> Option<Vec<Money>> {
        (currency == Currency::Rub && !matches!(rub_rate(config), Ok(Some(_)))).then(Vec::new)
    }

    fn invoice_amount(
        &self,
        invoice: &serde_json::Value,
        expected: Amount,
        reported: Amount,
    ) -> Option<Amount> {
        if expected.currency != PayCurrency::Rub || reported.currency != PayCurrency::Usd {
            return None;
        }
        let rate = invoice
            .get("rate_minor")?
            .as_i64()
            .filter(|rate| *rate > 0)?;
        let asked = invoice.get("cents")?.as_i64()?;
        let converted = i64::try_from(i128::from(reported.minor) * i128::from(rate) / 100).ok()?;
        let minor = match reported.minor.cmp(&asked) {
            std::cmp::Ordering::Equal => expected.minor,
            std::cmp::Ordering::Greater => converted.max(expected.minor),
            std::cmp::Ordering::Less => converted.min(expected.minor.saturating_sub(1)).max(0),
        };
        Some(Amount::new(minor, PayCurrency::Rub))
    }

    fn client_label(&self, _currency: Currency, _config: &ProviderConfig) -> ClientLabel {
        LABEL
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::secret(
                TOKEN,
                "Токен партнёра (JWT)",
                "Кабинет HOT Pay pay.hot-labs.org/admin → Developers → «HOT Pay Partner API JWT», кнопка Copy. API Key из таблицы ниже не подходит: он для виджета HOT Connect",
            ),
            SettingField::text(
                ITEM,
                "ID платёжной ссылки",
                "Payment links → ссылка: длинная строка из букв и цифр после item_id= в адресе ссылки. Ссылку создайте без цены, Webhook URL и Redirect Domain возьмите из этого окна",
            ),
            SettingField::select(
                COIN,
                "Токен оплаты",
                "Тот же токен, что Payment Token в платёжной ссылке. Сумма счёта в долларах переводится в токен один к одному, в рублях — по курсу ниже",
                COIN_CODES,
            )
            .labels(&["USDC", "USDT"])
            .with_default("usdc"),
            SettingField::text(
                RATE,
                "Курс рубля",
                "Только для установки в рублях: сколько рублей стоит 1 USDT или USDC, например 95.50. Сумма счёта делится на курс и округляется вверх до цента. Сам курс не обновляется: меняйте его при заметном движении. Открытые счета остаются по курсу, с которым выставлены. Пока поле пустое, в рублях кнопки HOT Pay нет",
            )
            .optional(),
        ]
    }

    fn is_configured(&self, config: &ProviderConfig) -> bool {
        self.validate_settings(config).is_ok()
    }

    fn validate_settings(&self, config: &ProviderConfig) -> PaymentResult<()> {
        util::require_fields(&self.settings_schema(), config)?;
        keys(config).map(|_| ())
    }

    fn accepts_http_webhooks(&self) -> bool {
        true
    }

    fn verifies_webhooks_by_api(&self) -> bool {
        true
    }

    fn polls_by_payment_id(&self) -> bool {
        true
    }

    fn status_by_order(&self) -> bool {
        true
    }

    async fn create_invoice(
        &self,
        config: &ProviderConfig,
        request: &InvoiceRequest,
    ) -> PaymentResult<Invoice> {
        let keys = keys(config)?;
        if request.method.is_some() {
            return Err(PaymentError::Rejected(
                "этот способ оплаты недоступен".into(),
            ));
        }
        let quote = quote(request.amount, keys.rate)?;
        let amount = minor_to_units(quote.cents, PayCurrency::Usd);
        let memo = request.payment_public_id.to_string();
        let mut url = reqwest::Url::parse(&self.page)
            .map_err(|_| util::bad("адрес страницы оплаты HOT Pay не разобран"))?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("item_id", keys.item);
            query.append_pair("amount", &amount);
            query.append_pair("memo", &memo);
            if let Some(back) = back_url(request) {
                query.append_pair("redirect_url", &back);
            }
        }
        Ok(Invoice {
            pay_url: url.into(),
            external_id: None,
            expires_at: None,
            payload: serde_json::json!({
                "item_id": keys.item,
                "memo": memo,
                "token": keys.coin.symbol,
                "amount": amount,
                "cents": quote.cents,
                "rate_minor": quote.rate,
            }),
        })
    }

    async fn parse_webhook(
        &self,
        config: &ProviderConfig,
        request: &WebhookRequest,
    ) -> PaymentResult<WebhookOutcome> {
        let keys = keys(config)?;
        if request
            .route_suffix
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            return Err(util::bad(
                "у HOT Pay один адрес уведомлений, без дополнительной части",
            ));
        }
        let body = Json::parse(&request.body).ok_or_else(|| util::bad("тело не JSON"))?;
        let kind = text(&body, "type").unwrap_or_default();
        if !kind.eq_ignore_ascii_case(STATUS_UPDATE) {
            return Ok(util::skipped(
                format!("type:{}", util::clip(kind, 64)),
                None,
                None,
                WebhookReply::ok(),
            ));
        }
        if text(&body, "item_id").is_some_and(|item| !item.eq_ignore_ascii_case(keys.item)) {
            return Err(util::bad(
                "уведомление по другой платёжной ссылке HOT Pay: item_id не совпал с настройками",
            ));
        }
        let Some(order) = memo_of(&body) else {
            return Ok(util::skipped(
                format!(
                    "memo:{}",
                    util::clip(text(&body, "memo").unwrap_or_default(), 64)
                ),
                None,
                None,
                WebhookReply::ok(),
            ));
        };
        let claimed = status_of(&body);
        if claimed != SUCCESS && claimed != REFUNDED {
            return Ok(open(order, &claimed));
        }
        let trx = text(&body, "near_trx");
        let found = self.payments_of(&keys, order).await?;
        let record = match trx {
            Some(trx) => found.iter().find(|r| text(r, "near_trx") == Some(trx)),
            None => found.iter().find(|r| status_of(r) == claimed),
        }
        .ok_or_else(|| {
            PaymentError::Rejected(format!(
                "HOT Pay не подтвердил уведомление: в API нет этого платежа по заказу {order}"
            ))
        })?;
        if !same_item(record, &keys) {
            return Err(util::bad(
                "платёж из уведомления относится к другой платёжной ссылке HOT Pay",
            ));
        }
        match status_of(record).as_str() {
            SUCCESS => settled(record, &keys, order),
            REFUNDED => refunded(record),
            other => Err(PaymentError::Rejected(format!(
                "HOT Pay не подтвердил уведомление: в API у платежа статус «{}»",
                util::clip(other, 32)
            ))),
        }
    }

    async fn fetch_status(
        &self,
        config: &ProviderConfig,
        external_id: &str,
    ) -> PaymentResult<Option<WebhookOutcome>> {
        let Ok(order) = Uuid::parse_str(external_id.trim()) else {
            return Ok(None);
        };
        let keys = keys(config)?;
        let found = self.payments_of(&keys, order).await?;
        let paid = found
            .iter()
            .filter(|r| same_item(r, &keys) && status_of(r) == SUCCESS)
            .min_by_key(|r| timestamp(r));
        match paid {
            Some(record) => settled(record, &keys, order).map(Some),
            None => Ok(Some(open(order, "open"))),
        }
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
        let reply = match util::send(self.listing(&keys).query(&[("limit", "1")])).await {
            Ok(reply) => reply,
            Err(err) => return ConnectionCheck::failed(&err),
        };
        if matches!(reply.status, 401 | 403) || unreadable_token(&reply) {
            let mut refused = token_refused(&keys, api_message(&reply.body));
            refused.scrub(&[keys.token]);
            return refused;
        }
        if reply.status == 429 {
            return ConnectionCheck::new(
                CheckStatus::Unreachable,
                "HOT Pay ограничивает частоту запросов: повторите проверку через минуту",
            );
        }
        if let Err(err) = records(&reply) {
            let mut failed = ConnectionCheck::failed(&err);
            failed.scrub(&[keys.token]);
            return failed;
        }
        let mut check = ConnectionCheck::ok("Токен принят HOT Pay");
        check = check.detail(match keys.rate {
            Some(rate) => format!(
                "Курс для счетов в рублях: 1 {} = {}. Панель его сама не обновляет: меняйте при заметном движении курса",
                keys.coin.symbol,
                rate_text(rate)
            ),
            None => "Курс рубля не задан: в установке в рублях кнопки HOT Pay не будет. Для установки в долларах курс не нужен".into(),
        });
        if let Some(until) = expiry(keys.token) {
            check = check.detail(format!(
                "Токен действует до {}: после этого скопируйте новый в разделе Developers",
                until.format("%d.%m.%Y %H:%M UTC")
            ));
        }
        check = match self.item(&keys).await {
            Ok(Some(item)) => compare_item(check, &item, &keys, context),
            Ok(None) => ConnectionCheck::new(
                CheckStatus::SettingsRejected,
                "В HOT Pay нет платёжной ссылки с таким ID",
            )
            .detail("ID ссылки — длинная строка после item_id= в адресе ссылки из раздела Payment links"),
            Err(err) => check.detail(format!(
                "Настройки платёжной ссылки не прочитаны ({err}): сверьте токен, цену, Webhook URL и Redirect Domain ссылки вручную"
            )),
        };
        if context.webhook_url.is_none() {
            check = check.detail(
                "Адрес панели не задан в основных настройках: HOT Pay некуда присылать уведомления",
            );
        }
        check.scrub(&[keys.token]);
        check
    }
}

#[cfg(test)]
mod tests;
