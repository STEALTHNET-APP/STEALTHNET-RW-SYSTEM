use super::gram::{manual_rate, page_url, price_from_float};
use crate::error::{PaymentError, PaymentResult};
use crate::provider::*;
use async_trait::async_trait;
use blake2::Blake2bVar;
use blake2::digest::{Update, VariableOutput};
use chrono::Utc;
use serde_json::{Value, json};
use sn_domain::money::{Amount, Currency, PayCurrency};
use sn_domain::payment::providers;
use sn_domain::settings::SettingField;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const RAW_PER_XNO: u128 = 1_000_000_000_000_000_000_000_000_000_000;
pub const RAW_PER_MICRO: u128 = 1_000_000_000_000_000_000_000_000;
const STEP_MICRO: u128 = 1_000;
const TAGS: i64 = 1_000;
const MICRO_PER_UNIT: u128 = 1_000_000;
const MICRO_PER_MINOR: u128 = 10_000;
const RATES_TTL: Duration = Duration::from_secs(300);
pub const NODE: &str = "https://node.somenano.com/proxy";
const COINGECKO: &str = "https://api.coingecko.com";
pub const EXPLORER_BLOCKS: &str = "https://nanexplorer.com/nano/blocks/";
const PREFIX: &str = "XNO";
const HISTORY_COUNT: usize = 500;
const RECEIVABLE_COUNT: usize = 500;
const CHAIN_TTL: Duration = Duration::from_secs(40);
const SEND_TOLERANCE_SECS: i64 = 300;
const SENDS_REMEMBERED: usize = 2_000;
const LOG_EVERY: Duration = Duration::from_secs(60);
const ALPHABET: &[u8; 32] = b"13456789abcdefghijkmnopqrstuwxyz";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NanoInvoice {
    pub raw: u128,
    pub address: String,
    pub created: i64,
    pub amount: Amount,
}

impl NanoInvoice {
    pub fn external_id(&self) -> String {
        format!(
            "{PREFIX}|{}|{}|{}|{}|{}",
            self.raw,
            self.address,
            self.created,
            self.amount.minor,
            self.amount.currency.code()
        )
    }

    pub fn parse(raw: &str) -> Option<NanoInvoice> {
        let mut parts = raw.split('|');
        if parts.next()? != PREFIX {
            return None;
        }
        let amount_raw = parts.next()?.parse::<u128>().ok()?;
        let address = parts.next()?.to_string();
        let created = parts.next()?.parse::<i64>().ok()?;
        let minor = parts.next()?.parse::<i64>().ok()?;
        let currency = PayCurrency::parse(parts.next()?).ok()?;
        if parts.next().is_some() || amount_raw == 0 || public_key(&address).is_none() {
            return None;
        }
        Some(NanoInvoice {
            raw: amount_raw,
            address,
            created,
            amount: Amount::new(minor, currency),
        })
    }

    pub fn xno(&self) -> String {
        format_xno(self.raw)
    }

    pub fn link(&self) -> String {
        format!("nano:{}?amount={}", self.address, self.raw)
    }

    fn micro(&self) -> u128 {
        self.raw / RAW_PER_MICRO
    }
}

pub fn format_xno(raw: u128) -> String {
    let whole = raw / RAW_PER_XNO;
    let fraction = raw % RAW_PER_XNO;
    if fraction == 0 {
        return whole.to_string();
    }
    let digits = format!("{fraction:030}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

pub fn explorer_block(hash: &str) -> String {
    format!("{EXPLORER_BLOCKS}{}", hash.to_ascii_uppercase())
}

fn blake2b_5(data: &[u8]) -> [u8; 5] {
    let mut out = [0u8; 5];
    let mut hasher = Blake2bVar::new(5).expect("5 bytes is a valid blake2b length");
    hasher.update(data);
    hasher
        .finalize_variable(&mut out)
        .expect("the buffer has the requested length");
    out
}

pub fn public_key(address: &str) -> Option<[u8; 32]> {
    let address = address.trim();
    let body = address
        .strip_prefix("nano_")
        .or_else(|| address.strip_prefix("xrb_"))?;
    if body.len() != 60 || !matches!(body.as_bytes()[0], b'1' | b'3') {
        return None;
    }
    let mut bits = Vec::with_capacity(300);
    for byte in body.bytes() {
        let value = ALPHABET.iter().position(|c| *c == byte)?;
        for shift in (0..5).rev() {
            bits.push(((value >> shift) & 1) as u8);
        }
    }
    if bits[..4].iter().any(|bit| *bit != 0) {
        return None;
    }
    let bytes_of = |slice: &[u8]| -> Vec<u8> {
        slice
            .chunks(8)
            .map(|chunk| chunk.iter().fold(0u8, |acc, bit| (acc << 1) | bit))
            .collect()
    };
    let key: [u8; 32] = bytes_of(&bits[4..260]).try_into().ok()?;
    let checksum = bytes_of(&bits[260..300]);
    let mut expected = blake2b_5(&key);
    expected.reverse();
    (checksum == expected).then_some(key)
}

pub fn valid_address(address: &str) -> bool {
    public_key(address).is_some()
}

fn canonical(address: &str) -> Option<String> {
    public_key(address)?;
    let address = address.trim();
    Some(match address.strip_prefix("xrb_") {
        Some(body) => format!("nano_{body}"),
        None => address.to_string(),
    })
}

fn tag(payment: sn_domain::ids::PaymentId) -> u128 {
    payment.0.rem_euclid(TAGS) as u128
}

pub fn to_raw(minor: i64, price_micro: u128, tag: u128) -> Option<u128> {
    if minor <= 0 || price_micro == 0 || tag >= STEP_MICRO {
        return None;
    }
    let amount_micro = (minor as u128) * MICRO_PER_MINOR;
    let xno_micro = (amount_micro * MICRO_PER_UNIT).div_ceil(price_micro);
    let rounded = xno_micro.div_ceil(STEP_MICRO) * STEP_MICRO;
    (rounded + tag).checked_mul(RAW_PER_MICRO)
}

fn node_url(raw: &str) -> Option<String> {
    let url = reqwest::Url::parse(raw.trim()).ok()?;
    let ok = matches!(url.scheme(), "https" | "http")
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none();
    ok.then(|| raw.trim().to_string())
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Incoming {
    send: String,
    raw: u128,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SendBlock {
    to: Option<[u8; 32]>,
    raw: Option<u128>,
    time: Option<i64>,
    confirmed: bool,
}

fn parse_receivable(data: &Value) -> Vec<Incoming> {
    let Some(blocks) = data.get("blocks").and_then(Value::as_object) else {
        return Vec::new();
    };
    blocks
        .iter()
        .filter(|(hash, _)| is_hash(hash))
        .filter_map(|(hash, entry)| {
            let amount = match entry {
                Value::Object(_) => text(entry.get("amount")?)?,
                other => text(other)?,
            };
            Some(Incoming {
                send: hash.to_ascii_uppercase(),
                raw: amount.parse().ok()?,
            })
        })
        .collect()
}

fn history_rows(data: &Value) -> &[Value] {
    data.get("history")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn parse_history(data: &Value) -> Vec<Incoming> {
    history_rows(data)
        .iter()
        .filter_map(|row| {
            let field = |name: &str| row.get(name).and_then(Value::as_str).unwrap_or("");
            let send = match (field("type"), field("subtype")) {
                ("state", "receive" | "open") => field("link"),
                ("receive" | "open", _) => field("source"),
                _ => return None,
            };
            if field("confirmed") == "false" || !is_hash(send) {
                return None;
            }
            Some(Incoming {
                send: send.to_ascii_uppercase(),
                raw: field("amount").parse().ok()?,
            })
        })
        .collect()
}

fn parse_send(data: &Value, hash: &str) -> Option<SendBlock> {
    let blocks = data.get("blocks")?.as_object()?;
    let info = blocks
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(hash))
        .map(|(_, info)| info)?;
    let field = |value: Option<&Value>| value.and_then(text);
    let contents = info.get("contents");
    let contents_field = |name: &str| field(contents.and_then(|c| c.get(name)));
    let is_send = field(info.get("subtype")).as_deref() == Some("send")
        || contents_field("type").as_deref() == Some("send");
    if !is_send {
        return Some(SendBlock {
            to: None,
            raw: None,
            time: None,
            confirmed: false,
        });
    }
    let to = contents_field("link_as_account")
        .or_else(|| contents_field("destination"))
        .and_then(|account| public_key(&account));
    Some(SendBlock {
        to,
        raw: field(info.get("amount")).and_then(|a| a.parse().ok()),
        time: field(info.get("local_timestamp"))
            .and_then(|t| t.parse::<i64>().ok())
            .filter(|t| *t > 0),
        confirmed: field(info.get("confirmed")).as_deref() == Some("true"),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rates {
    usd: u128,
    rub: u128,
}

impl Rates {
    fn get(self, currency: Currency) -> u128 {
        match currency {
            Currency::Usd => self.usd,
            Currency::Rub => self.rub,
        }
    }
}

#[derive(Debug, Clone)]
struct Seen {
    incoming: Vec<Incoming>,
    full: bool,
}

pub struct Nano {
    http: sn_egress::Http,
    node: Option<String>,
    coingecko: String,
    rates: Mutex<Option<(Instant, Rates)>>,
    chain_ttl: Duration,
    chain: Mutex<HashMap<String, (Instant, Seen)>>,
    sends: Mutex<HashMap<String, SendBlock>>,
    issue: Mutex<Option<ProviderIssue>>,
    logged: Mutex<HashMap<String, Instant>>,
}

fn guard<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

impl Default for Nano {
    fn default() -> Self {
        Self::new()
    }
}

impl Nano {
    pub fn new() -> Self {
        Nano {
            http: http_client(providers::NANO),
            node: None,
            coingecko: COINGECKO.into(),
            rates: Mutex::new(None),
            chain_ttl: CHAIN_TTL,
            chain: Mutex::new(HashMap::new()),
            sends: Mutex::new(HashMap::new()),
            issue: Mutex::new(None),
            logged: Mutex::new(HashMap::new()),
        }
    }

    pub fn with_endpoints(node: impl Into<String>, coingecko: impl Into<String>) -> Self {
        Nano {
            node: Some(node.into()),
            coingecko: coingecko.into(),
            chain_ttl: Duration::ZERO,
            ..Self::new()
        }
    }

    pub fn with_chain_cache(mut self, ttl: Duration) -> Self {
        self.chain_ttl = ttl;
        self
    }

    fn note(&self, message: String) {
        *guard(&self.issue) = Some(ProviderIssue {
            at: Utc::now(),
            message,
        });
    }

    fn node(&self, config: &ProviderConfig) -> String {
        if let Some(node) = &self.node {
            return node.clone();
        }
        config
            .get("node_url")
            .and_then(node_url)
            .unwrap_or_else(|| NODE.to_string())
    }

    async fn rpc(
        &self,
        config: &ProviderConfig,
        body: Value,
    ) -> Result<Value, (PaymentError, String)> {
        let mut request = self.http.post(self.node(config)).json(&body);
        if let Some(key) = config
            .get("node_key")
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            request = request.header("Authorization", key);
        }
        let response = request.send().await.map_err(|e| {
            let err = PaymentError::transport(e);
            let text = err.to_string();
            (err, text)
        })?;
        let status = response.status();
        let body = crate::util::response_body(response).await;
        if !status.is_success() {
            return Err((
                PaymentError::Http {
                    status: status.as_u16(),
                },
                format!("HTTP {}", status.as_u16()),
            ));
        }
        let body = body.map_err(|err| {
            let text = err.to_string();
            (err, text)
        })?;
        let parsed: Value = serde_json::from_slice(&body).map_err(|e| {
            let text = format!("ответ узла не разобран: {e}");
            (PaymentError::BadPayload(text.clone()), text)
        })?;
        if let Some(error) = parsed.get("error").and_then(text) {
            let detail = crate::util::clip(&error, 200);
            return Err((PaymentError::Rejected(detail.clone()), detail));
        }
        Ok(parsed)
    }

    async fn seen(&self, config: &ProviderConfig, address: &str) -> PaymentResult<Seen> {
        let slot = format!("{}|{address}", self.node(config));
        if !self.chain_ttl.is_zero()
            && let Some((at, seen)) = guard(&self.chain).get(&slot)
            && at.elapsed() < self.chain_ttl
        {
            return Ok(seen.clone());
        }
        let result = self.read_chain(config, address).await;
        match &result {
            Ok(seen) => {
                if seen.full {
                    self.note(format!(
                        "на кошелёк Nano пришло больше {HISTORY_COUNT} переводов: панель видит только последние, старые оплаты проверьте вручную"
                    ));
                } else {
                    *guard(&self.issue) = None;
                }
                if !self.chain_ttl.is_zero() {
                    let mut chain = guard(&self.chain);
                    chain.retain(|_, (at, _)| at.elapsed() < self.chain_ttl);
                    chain.insert(slot, (Instant::now(), seen.clone()));
                }
            }
            Err((err, detail)) => self.note(match err {
                PaymentError::Http { status: 429 } => {
                    "узел Nano ограничил частоту запросов (ответ 429). Проверка повторится сама; для большого потока укажите свой узел".to_string()
                }
                PaymentError::Transport(_) => format!("узел Nano недоступен: {detail}"),
                _ => format!("узел Nano ответил ошибкой: {detail}"),
            }),
        }
        result.map_err(|(err, _)| err)
    }

    async fn read_chain(
        &self,
        config: &ProviderConfig,
        address: &str,
    ) -> Result<Seen, (PaymentError, String)> {
        let receivable = self
            .rpc(
                config,
                json!({"action": "receivable", "account": address,
                       "count": RECEIVABLE_COUNT.to_string(), "source": "true"}),
            )
            .await?;
        let history = self
            .rpc(
                config,
                json!({"action": "account_history", "account": address,
                       "count": HISTORY_COUNT.to_string(), "raw": "true"}),
            )
            .await?;
        let waiting = parse_receivable(&receivable);
        let full =
            waiting.len() >= RECEIVABLE_COUNT || history_rows(&history).len() >= HISTORY_COUNT;
        let mut incoming = parse_history(&history);
        for item in waiting {
            if !incoming.iter().any(|known| known.send == item.send) {
                incoming.push(item);
            }
        }
        Ok(Seen { incoming, full })
    }

    async fn send(&self, config: &ProviderConfig, hash: &str) -> PaymentResult<Option<SendBlock>> {
        if let Some(known) = guard(&self.sends).get(hash) {
            return Ok(Some(known.clone()));
        }
        let data = self
            .rpc(
                config,
                json!({"action": "blocks_info", "hashes": [hash],
                       "json_block": "true", "include_not_found": "true"}),
            )
            .await
            .map_err(|(err, _)| err)?;
        let found = parse_send(&data, hash);
        if let Some(send) = &found
            && send.confirmed
        {
            let mut sends = guard(&self.sends);
            if sends.len() >= SENDS_REMEMBERED {
                sends.clear();
            }
            sends.insert(hash.to_string(), send.clone());
        }
        Ok(found)
    }

    fn cached_rates(&self) -> Option<Rates> {
        guard(&self.rates)
            .filter(|(at, _)| at.elapsed() < RATES_TTL)
            .map(|(_, rates)| rates)
    }

    async fn market_price(&self, currency: Currency) -> PaymentResult<u128> {
        if let Some(rates) = self.cached_rates() {
            return Ok(rates.get(currency));
        }
        let unavailable =
            || PaymentError::Transport("курс Nano сейчас недоступен, попробуйте позже".into());
        let response = self
            .http
            .get(format!(
                "{}/api/v3/simple/price?ids=nano&vs_currencies=usd,rub",
                self.coingecko.trim_end_matches('/')
            ))
            .send()
            .await
            .map_err(|err| {
                tracing::warn!(error = %PaymentError::transport(err), "курс Nano от CoinGecko не получен");
                unavailable()
            })?;
        if !response.status().is_success() {
            tracing::warn!(
                status = response.status().as_u16(),
                "курс Nano от CoinGecko не получен"
            );
            return Err(unavailable());
        }
        let parsed: HashMap<String, HashMap<String, f64>> =
            serde_json::from_slice(&crate::util::response_body(response).await?)
                .map_err(|e| PaymentError::BadPayload(e.to_string()))?;
        let prices = parsed
            .get("nano")
            .ok_or_else(|| PaymentError::BadPayload("в ответе нет курса Nano".into()))?;
        let rates = match (
            prices.get("usd").copied().and_then(price_from_float),
            prices.get("rub").copied().and_then(price_from_float),
        ) {
            (Some(usd), Some(rub)) => Rates { usd, rub },
            _ => return Err(PaymentError::BadPayload("курс Nano без USD или RUB".into())),
        };
        *guard(&self.rates) = Some((Instant::now(), rates));
        Ok(rates.get(currency))
    }

    async fn price(&self, config: &ProviderConfig, currency: Currency) -> PaymentResult<u128> {
        match manual_rate(config) {
            Some(Ok(price)) => Ok(price),
            Some(Err(())) => Err(PaymentError::NotConfigured(
                "курс вручную записан неверно: нужно число больше нуля".into(),
            )),
            None => self.market_price(currency).await,
        }
    }

    fn log_due(&self, invoice: &str) -> bool {
        let mut logged = guard(&self.logged);
        logged.retain(|_, at| at.elapsed() < LOG_EVERY);
        if logged.contains_key(invoice) {
            return false;
        }
        logged.insert(invoice.to_string(), Instant::now());
        true
    }
}

fn pending(invoice: &NanoInvoice) -> WebhookOutcome {
    WebhookOutcome {
        event_key: format!("nano:wait:{}", invoice.raw),
        payment: None,
        provider_txid: None,
        status: ProviderStatus::Pending,
        amount: None,
        saved_method: None,
        reply: WebhookReply::ok(),
        signal: None,
    }
}

#[async_trait]
impl PaymentProvider for Nano {
    fn api_url(&self, config: &ProviderConfig) -> Option<String> {
        Some(self.node(config))
    }

    fn own_api_url(&self, config: &ProviderConfig) -> Option<String> {
        config
            .get("node_url")
            .and_then(node_url)
            .filter(|url| url != NODE)
    }

    fn id(&self) -> &'static str {
        providers::NANO
    }

    fn title(&self) -> &'static str {
        "Nano (XNO)"
    }

    fn currencies(&self) -> &'static [Currency] {
        &[Currency::Usd, Currency::Rub]
    }

    fn client_label(&self, _currency: Currency, _config: &ProviderConfig) -> ClientLabel {
        ClientLabel {
            title: "Nano (XNO)",
            hint: "криптовалюта Nano",
        }
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::text(
                "wallet",
                "Адрес кошелька Nano",
                "Куда приходят платежи: адрес nano_… из вашего кошелька, например Natrium или Nault. Ключи от кошелька панели не нужны",
            ),
            SettingField::url(
                "node_url",
                "Адрес узла Nano (RPC)",
                "Необязательно: пусто — публичный узел https://node.somenano.com/proxy без ключа. Нужны команды receivable, account_history и blocks_info",
            )
            .optional(),
            SettingField::secret(
                "node_key",
                "Ключ узла",
                "Необязательно: если ваш узел просит ключ, панель передаёт его в заголовке Authorization",
            )
            .optional(),
            SettingField::number(
                "rate",
                "Курс вручную",
                "Цена 1 XNO в валюте сервиса. Пусто — курс берётся с CoinGecko и обновляется раз в 5 минут",
            ),
        ]
    }

    fn validate_settings(&self, config: &ProviderConfig) -> PaymentResult<()> {
        let wallet = config.require("wallet")?;
        if !valid_address(wallet) {
            return Err(PaymentError::NotConfigured(
                "адрес кошелька Nano записан неверно или с опечаткой: нужен адрес nano_… из 65 символов, скопируйте его из кошелька целиком"
                    .into(),
            ));
        }
        if let Some(raw) = config.get("node_url").filter(|u| !u.trim().is_empty())
            && node_url(raw).is_none()
        {
            return Err(PaymentError::NotConfigured(
                "адрес узла Nano: нужен адрес вида https://узел/rpc, без логина и пароля".into(),
            ));
        }
        if let Some(Err(())) = manual_rate(config) {
            return Err(PaymentError::NotConfigured(
                "курс вручную записан неверно: нужно число больше нуля".into(),
            ));
        }
        Ok(())
    }

    fn polls_status(&self) -> bool {
        true
    }

    fn issue(&self) -> Option<ProviderIssue> {
        guard(&self.issue).clone()
    }

    async fn create_invoice(
        &self,
        config: &ProviderConfig,
        request: &InvoiceRequest,
    ) -> PaymentResult<Invoice> {
        let address = canonical(config.require("wallet")?).ok_or_else(|| {
            PaymentError::NotConfigured("адрес кошелька Nano записан неверно".into())
        })?;
        let currency = request.amount.currency.as_currency().ok_or_else(|| {
            PaymentError::UnsupportedCurrency(request.amount.currency.code().into())
        })?;
        let price = self.price(config, currency).await?;
        let raw =
            to_raw(request.amount.minor, price, tag(request.payment_id)).ok_or_else(|| {
                PaymentError::Rejected("сумма к оплате должна быть больше нуля".into())
            })?;
        let invoice = NanoInvoice {
            raw,
            address,
            created: Utc::now().timestamp(),
            amount: request.amount,
        };
        let pay_url = page_url(&request.webhook_url, request.payment_public_id)
            .unwrap_or_else(|| invoice.link());
        Ok(Invoice {
            pay_url,
            external_id: Some(invoice.external_id()),
            expires_at: Some(Utc::now() + request.expires_in),
            payload: json!({
                "address": invoice.address,
                "raw": invoice.raw.to_string(),
                "xno": invoice.xno(),
                "rate_micro": price.to_string(),
                "currency": currency.code(),
            }),
        })
    }

    async fn parse_webhook(
        &self,
        _config: &ProviderConfig,
        _request: &WebhookRequest,
    ) -> PaymentResult<WebhookOutcome> {
        Err(PaymentError::Unsupported(
            "уведомления: оплата Nano проверяется в сети Nano",
        ))
    }

    async fn fetch_status(
        &self,
        config: &ProviderConfig,
        external_id: &str,
    ) -> PaymentResult<Option<WebhookOutcome>> {
        let Some(invoice) = NanoInvoice::parse(external_id) else {
            return Ok(None);
        };
        let Some(wallet) = public_key(&invoice.address) else {
            return Ok(None);
        };
        let seen = match self.seen(config, &invoice.address).await {
            Ok(seen) => seen,
            Err(err) => {
                if self.log_due(&invoice.external_id()) {
                    let reason = self
                        .issue()
                        .map(|issue| issue.message)
                        .unwrap_or_else(|| err.to_string());
                    tracing::warn!(raw = %invoice.raw, "проверка оплаты Nano не прошла: {reason}");
                }
                if err.is_retryable()
                    || matches!(
                        err,
                        PaymentError::Http { status: 429 } | PaymentError::BadPayload(_)
                    )
                {
                    return Ok(Some(pending(&invoice)));
                }
                return Err(err);
            }
        };
        let candidates = seen
            .incoming
            .iter()
            .filter(|item| item.raw / RAW_PER_MICRO == invoice.micro());
        for item in candidates {
            let send = match self.send(config, &item.send).await {
                Ok(Some(send)) => send,
                Ok(None) => continue,
                Err(err) if err.is_retryable() => return Ok(Some(pending(&invoice))),
                Err(err) => return Err(err),
            };
            let in_time = send
                .time
                .is_some_and(|time| time >= invoice.created - SEND_TOLERANCE_SECS);
            if send.confirmed && send.to == Some(wallet) && send.raw == Some(item.raw) && in_time {
                return Ok(Some(WebhookOutcome {
                    event_key: format!("nano:{}", item.send),
                    payment: None,
                    provider_txid: None,
                    status: ProviderStatus::Paid,
                    amount: Some(invoice.amount),
                    saved_method: None,
                    reply: WebhookReply::ok(),
                    signal: None,
                }));
            }
        }
        Ok(Some(pending(&invoice)))
    }

    async fn check_connection(
        &self,
        config: &ProviderConfig,
        _context: &CheckContext,
    ) -> ConnectionCheck {
        let wallet = match config.require("wallet") {
            Ok(wallet) => wallet,
            Err(err) => return ConnectionCheck::failed(&err),
        };
        if !valid_address(wallet) {
            return ConnectionCheck::new(
                CheckStatus::SettingsRejected,
                "адрес кошелька Nano записан неверно или с опечаткой",
            );
        }
        match self
            .rpc(
                config,
                json!({"action": "account_history", "account": wallet.trim(), "count": "1"}),
            )
            .await
        {
            Ok(data)
                if data
                    .get("history")
                    .and_then(Value::as_array)
                    .is_some_and(|h| !h.is_empty()) =>
            {
                ConnectionCheck::ok("узел Nano отвечает и видит кошелёк")
            }
            Ok(_) => ConnectionCheck::ok(
                "узел Nano отвечает. На кошельке ещё нет переводов: первая оплата появится в «Ожидает получения», кошелёк примет её сам",
            ),
            Err((
                PaymentError::Http {
                    status: status @ (401 | 403),
                },
                detail,
            )) => ConnectionCheck::new(
                CheckStatus::KeysRejected,
                format!(
                    "узел Nano не принял ключ (ответ {status}: {})",
                    crate::util::clip(&detail, 120)
                ),
            ),
            Err((PaymentError::Rejected(detail), _)) => ConnectionCheck::new(
                CheckStatus::SettingsRejected,
                format!(
                    "узел Nano не понял запрос: {}",
                    crate::util::clip(&detail, 120)
                ),
            ),
            Err((err, _)) => ConnectionCheck::failed(&err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{PAYMENT, config, invoice, rub, usd};
    use wiremock::matchers::{body_partial_json, header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const WALLET: &str = "nano_3t6k35gi95xu6tergt6p69ck76ogmitsa8mnijtpxm9fkcm736xtoncuohr3";
    const SENDER: &str = "nano_1natrium1o3z5519ifou7xii8crpxpk8y65qmkih8e8bpsjri651oza8imdd";
    const SEND_A: &str = "A34E99771A5D7AC914385FF8CD1CEE4B1AA1A3F9538450B86FAD5C6D4CBB6177";
    const SEND_B: &str = "CD1D49684A376AF6C679E46FCC88AD2A481384F303395A3AFCB3A51CEF91D135";

    fn settings(extra: &[(&str, Value)]) -> ProviderConfig {
        let mut pairs = vec![("wallet", json!(WALLET))];
        pairs.extend(extra.iter().cloned());
        config(&pairs)
    }

    fn sample(raw: u128, created: i64) -> NanoInvoice {
        NanoInvoice {
            raw,
            address: WALLET.into(),
            created,
            amount: usd(699),
        }
    }

    async fn node(server: &MockServer, action: &str, body: Value) {
        Mock::given(method("POST"))
            .and(path("/"))
            .and(body_partial_json(json!({"action": action})))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(server)
            .await;
    }

    fn send_info(hash: &str, to: &str, raw: u128, time: i64, confirmed: bool) -> Value {
        json!({"blocks": {hash: {
            "block_account": SENDER,
            "amount": raw.to_string(),
            "local_timestamp": time.to_string(),
            "confirmed": confirmed.to_string(),
            "subtype": "send",
            "contents": {"type": "state", "account": SENDER, "link_as_account": to}
        }}})
    }

    #[test]
    fn адрес_nano_проверяется_по_контрольной_сумме() {
        let key = public_key(WALLET).unwrap();
        assert_eq!(
            hex::encode_upper(key),
            "E89208DD038FBB269987689621D52292AE9C35941A7484756ECCED92A65093BA"
        );
        assert!(valid_address(SENDER));
        assert!(valid_address(
            "nano_1111111111111111111111111111111111111111111111111111hifc8npp"
        ));
        let legacy = WALLET.replacen("nano_", "xrb_", 1);
        assert_eq!(public_key(&legacy), Some(key));
        assert_eq!(canonical(&legacy).as_deref(), Some(WALLET));
        let typo = WALLET.replacen("ohr3", "ohr4", 1);
        for bad in [
            typo.as_str(),
            "nano_3t6k35gi95xu6tergt6p69ck76ogmitsa8mnijtpxm9fkcm736xtoncuohr",
            "NANO_3t6k35gi95xu6tergt6p69ck76ogmitsa8mnijtpxm9fkcm736xtoncuohr3",
            "ban_3t6k35gi95xu6tergt6p69ck76ogmitsa8mnijtpxm9fkcm736xtoncuohr3",
            "UQCD39VS5jcptHL8vMjEXrzGaRcCVYto7HUn4bpAOg8xqEBI",
            "",
        ] {
            assert!(!valid_address(bad), "{bad}");
        }
    }

    #[test]
    fn сумма_округляется_вверх_и_несёт_метку_счёта() {
        // 6.99 $ at 0.25 $ per XNO = 27.96 XNO, already on a 0.001 XNO step
        assert_eq!(to_raw(699, 250_000, 41), Some(27_960_041 * RAW_PER_MICRO));
        // 1.00 $ at 0.3 $ = 3.333334 XNO -> 3.334 XNO
        assert_eq!(to_raw(100, 300_000, 0), Some(3_334_000 * RAW_PER_MICRO));
        assert_eq!(to_raw(0, 300_000, 0), None);
        assert_eq!(to_raw(100, 0, 0), None);
        assert_eq!(to_raw(100, 300_000, 1_000), None);
        assert_eq!(tag(sn_domain::ids::PaymentId(123_456)), 456);
        assert_eq!(tag(sn_domain::ids::PaymentId(-1)), 999);
        assert_eq!(format_xno(27_960_041 * RAW_PER_MICRO), "27.960041");
        assert_eq!(format_xno(RAW_PER_XNO), "1");
        assert_eq!(format_xno(1), "0.000000000000000000000000000001");
        let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
        assert_eq!(
            invoice.link(),
            format!("nano:{WALLET}?amount=27960041000000000000000000000000")
        );
        assert_eq!(
            NanoInvoice::parse(&invoice.external_id()),
            Some(invoice.clone())
        );
        assert_eq!(NanoInvoice::parse("SN-ABCDEFGH|1|x|1|1|USD"), None);
        assert_eq!(
            explorer_block(&SEND_A.to_lowercase()),
            format!("https://nanexplorer.com/nano/blocks/{SEND_A}")
        );
    }

    #[tokio::test]
    async fn счёт_по_курсу_coingecko_и_ручной_курс() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v3/simple/price"))
            .and(query_param("ids", "nano"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"nano": {"usd": 0.25, "rub": 20.0}})),
            )
            .mount(&server)
            .await;
        let provider = Nano::with_endpoints(server.uri(), server.uri());
        let created = provider
            .create_invoice(&settings(&[]), &invoice(usd(699), None))
            .await
            .unwrap();
        assert_eq!(
            created.pay_url,
            format!("https://panel.example.com/pay/{PAYMENT}")
        );
        let parsed = NanoInvoice::parse(created.external_id.as_deref().unwrap()).unwrap();
        assert_eq!(parsed.raw, 27_960_041 * RAW_PER_MICRO);
        assert_eq!(parsed.address, WALLET);
        assert_eq!(created.payload["xno"], "27.960041");
        let rubles = provider
            .create_invoice(&settings(&[]), &invoice(rub(49_900), None))
            .await
            .unwrap();
        let parsed = NanoInvoice::parse(rubles.external_id.as_deref().unwrap()).unwrap();
        assert_eq!(parsed.raw, 24_950_041 * RAW_PER_MICRO);
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
        let manual = provider
            .create_invoice(
                &settings(&[("rate", json!("0,5"))]),
                &invoice(usd(500), None),
            )
            .await
            .unwrap();
        assert_eq!(
            NanoInvoice::parse(manual.external_id.as_deref().unwrap())
                .unwrap()
                .raw,
            10_000_041 * RAW_PER_MICRO
        );
        let mut offline = invoice(usd(500), None);
        offline.webhook_url = String::new();
        let created = provider
            .create_invoice(&settings(&[("rate", json!("1"))]), &offline)
            .await
            .unwrap();
        assert_eq!(
            created.pay_url,
            format!("nano:{WALLET}?amount=5000041000000000000000000000000")
        );
        assert!(
            provider
                .create_invoice(
                    &settings(&[("rate", json!(5))]),
                    &invoice(Amount::new(10, PayCurrency::Xtr), None)
                )
                .await
                .is_err()
        );
    }

    #[test]
    fn настройки_проверяют_адрес_узел_и_курс() {
        let nano = Nano::new();
        assert!(nano.validate_settings(&settings(&[])).is_ok());
        assert!(
            nano.validate_settings(&settings(&[("node_url", json!("http://127.0.0.1:7076"))]))
                .is_ok()
        );
        assert_eq!(
            nano.own_api_url(&settings(&[("node_url", json!("http://127.0.0.1:7076"))])),
            Some("http://127.0.0.1:7076".to_string())
        );
        assert_eq!(
            nano.own_api_url(&settings(&[("node_url", json!(NODE))])),
            None
        );
        for bad in [
            settings(&[("node_url", json!("ftp://node"))]),
            settings(&[("node_url", json!("https://user:pass@node.example"))]),
            settings(&[("rate", json!("-1"))]),
            config(&[("wallet", json!("кошелёк"))]),
            config(&[]),
        ] {
            assert!(nano.validate_settings(&bad).is_err());
        }
    }

    #[tokio::test]
    async fn оплата_находится_по_сумме_и_блоку_отправки() {
        let server = MockServer::start().await;
        let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
        let other = 27_960_042 * RAW_PER_MICRO;
        node(
            &server,
            "receivable",
            json!({"blocks": {
                SEND_B: {"amount": other.to_string(), "source": SENDER}
            }}),
        )
        .await;
        node(
            &server,
            "account_history",
            json!({"account": WALLET, "history": [
                {"type": "state", "subtype": "receive", "account": SENDER,
                 "amount": invoice.raw.to_string(), "link": SEND_A,
                 "local_timestamp": "1797000100", "confirmed": "true",
                 "hash": "099025E4BC661A6E1E5E5339EBF841395C500FE6934BCDA50FA99669FA0B8AF7"},
                {"type": "state", "subtype": "send", "account": SENDER,
                 "amount": invoice.raw.to_string(), "link": SEND_B, "confirmed": "true"}
            ]}),
        )
        .await;
        Mock::given(method("POST"))
            .and(body_partial_json(
                json!({"action": "blocks_info", "hashes": [SEND_A]}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(send_info(
                SEND_A,
                WALLET,
                invoice.raw,
                1_797_000_050,
                true,
            )))
            .expect(1)
            .mount(&server)
            .await;
        let provider = Nano::with_endpoints(server.uri(), server.uri());
        let paid = provider
            .fetch_status(&settings(&[]), &invoice.external_id())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(paid.status, ProviderStatus::Paid);
        assert_eq!(paid.amount, Some(usd(699)));
        assert_eq!(paid.event_key, format!("nano:{SEND_A}"));
        let again = provider
            .fetch_status(&settings(&[]), &invoice.external_id())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(again.event_key, format!("nano:{SEND_A}"));
        let waiting = provider
            .fetch_status(
                &settings(&[]),
                &sample(27_960_043 * RAW_PER_MICRO, 1_797_000_000).external_id(),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(waiting.status, ProviderStatus::Pending);
        assert_eq!(
            provider
                .fetch_status(&settings(&[]), "чужой")
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn старый_неподтверждённый_или_чужой_перевод_не_засчитывается() {
        let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
        for info in [
            send_info(SEND_A, WALLET, invoice.raw, 1_796_000_000, true),
            send_info(SEND_A, WALLET, invoice.raw, 1_797_000_050, false),
            send_info(SEND_A, SENDER, invoice.raw, 1_797_000_050, true),
            send_info(SEND_A, WALLET, invoice.raw + 1, 1_797_000_050, true),
            send_info(SEND_A, WALLET, invoice.raw, 0, true),
            json!({"blocks": {}, "blocks_not_found": [SEND_A]}),
        ] {
            let server = MockServer::start().await;
            node(
                &server,
                "receivable",
                json!({"blocks": {SEND_A: {"amount": invoice.raw.to_string(), "source": SENDER}}}),
            )
            .await;
            node(
                &server,
                "account_history",
                json!({"account": WALLET, "history": ""}),
            )
            .await;
            node(&server, "blocks_info", info.clone()).await;
            let outcome = Nano::with_endpoints(server.uri(), server.uri())
                .fetch_status(&settings(&[]), &invoice.external_id())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(outcome.status, ProviderStatus::Pending, "{info}");
        }
    }

    #[tokio::test]
    async fn узел_недоступен_счёт_ждёт_а_ключ_уходит_в_заголовке() {
        let down = crate::test_support::failing_api(502).await;
        let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
        let provider = Nano::with_endpoints(down.uri(), down.uri());
        let waiting = provider
            .fetch_status(&settings(&[]), &invoice.external_id())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(waiting.status, ProviderStatus::Pending);
        assert!(provider.issue().unwrap().message.contains("узел Nano"));

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(header("Authorization", "node-secret"))
            .and(body_partial_json(json!({"action": "account_history"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"history": ""})))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(401))
            .with_priority(10)
            .mount(&server)
            .await;
        let context = CheckContext::default();
        let provider = Nano::with_endpoints(server.uri(), server.uri());
        let keyed = provider
            .check_connection(&settings(&[("node_key", json!("node-secret"))]), &context)
            .await;
        assert_eq!(keyed.status, CheckStatus::Ok, "{}", keyed.summary);
        let rejected = provider.check_connection(&settings(&[]), &context).await;
        assert_eq!(rejected.status, CheckStatus::KeysRejected);
        let closed = crate::test_support::closed_api();
        let refused = Nano::with_endpoints(closed.clone(), closed)
            .check_connection(&settings(&[]), &context)
            .await;
        assert_eq!(refused.status, CheckStatus::Unreachable);
    }

    #[tokio::test]
    async fn ответ_узла_живёт_в_кеше() {
        let server = MockServer::start().await;
        node(&server, "receivable", json!({"blocks": ""})).await;
        node(&server, "account_history", json!({"history": ""})).await;
        let provider = Nano::with_endpoints(server.uri(), server.uri())
            .with_chain_cache(Duration::from_secs(60));
        let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
        for _ in 0..3 {
            let outcome = provider
                .fetch_status(&settings(&[]), &invoice.external_id())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(outcome.status, ProviderStatus::Pending);
        }
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
        assert!(provider.issue().is_none());
    }
}
