use super::gram::{manual_rate, page_url, price_from_float};
use crate::error::{PaymentError, PaymentResult};
use crate::provider::*;
use async_trait::async_trait;
use blake2::digest::consts::U5;
use blake2::{Blake2b, Digest};
use chrono::Utc;
use serde_json::{Value, json};
use sn_domain::money::{Amount, Currency, PayCurrency};
use sn_domain::payment::providers;
use sn_domain::settings::SettingField;
use std::collections::{HashMap, HashSet};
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
const PREFIX: &str = "XNO";
const HISTORY_COUNT: usize = 500;
const HISTORY_PAGES: usize = 10;
const RECEIVABLE_COUNT: usize = 500;
const CHAIN_TTL: Duration = Duration::from_secs(40);
const FAILURE_TTL: Duration = Duration::from_secs(20);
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

    pub fn amount_key(&self) -> String {
        format!("{}|{}", self.raw, self.address)
    }

    fn sent_since(&self) -> i64 {
        self.created - SEND_TOLERANCE_SECS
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

fn checksum_of(key: &[u8]) -> [u8; 5] {
    let mut sum: [u8; 5] = Blake2b::<U5>::digest(key).into();
    sum.reverse();
    sum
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
    (checksum == checksum_of(&key)).then_some(key)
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

fn own_network(url: &reqwest::Url) -> bool {
    let mut secure = url.clone();
    secure.set_scheme("https").is_ok() && !sn_egress::outward(&secure)
}

fn node_url(raw: &str) -> Option<String> {
    let url = reqwest::Url::parse(raw.trim()).ok()?;
    let ok = matches!(url.scheme(), "https" | "http")
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && (url.scheme() == "https" || own_network(&url));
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

fn receivable_rows(data: &Value) -> usize {
    data.get("blocks")
        .and_then(Value::as_object)
        .map_or(0, serde_json::Map::len)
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
    since: i64,
    floor: u128,
    exhausted: bool,
}

impl Seen {
    fn covers(&self, invoice: &NanoInvoice) -> bool {
        self.since <= invoice.sent_since() && self.floor <= invoice.raw
    }
}

pub struct Nano {
    http: sn_egress::Http,
    node: Option<String>,
    coingecko: String,
    rates: Mutex<Option<(Instant, Rates)>>,
    chain_ttl: Duration,
    chain: Mutex<HashMap<String, (Instant, Seen)>>,
    failures: Mutex<HashMap<String, (Instant, PaymentError)>>,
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
            failures: Mutex::new(HashMap::new()),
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

    fn slot(&self, config: &ProviderConfig, address: &str) -> String {
        format!("{}|{address}", self.node(config))
    }

    fn failed(&self, slot: &str, err: &PaymentError, detail: &str) {
        self.note(match err {
            PaymentError::Http { status: 429 } => {
                "узел Nano ограничил частоту запросов (ответ 429). Проверка повторится сама; для большого потока укажите свой узел".to_string()
            }
            PaymentError::Transport(_) => format!("узел Nano недоступен: {detail}"),
            _ => format!("узел Nano ответил ошибкой: {detail}"),
        });
        if !self.chain_ttl.is_zero() {
            guard(&self.failures).insert(slot.to_string(), (Instant::now(), err.clone()));
        }
    }

    fn resting(&self, slot: &str) -> Option<PaymentError> {
        let mut failures = guard(&self.failures);
        failures.retain(|_, (at, _)| at.elapsed() < FAILURE_TTL);
        failures.get(slot).map(|(_, err)| err.clone())
    }

    async fn seen(&self, config: &ProviderConfig, invoice: &NanoInvoice) -> PaymentResult<Seen> {
        let slot = self.slot(config, &invoice.address);
        if let Some(err) = self.resting(&slot) {
            return Err(err);
        }
        if !self.chain_ttl.is_zero()
            && let Some((at, seen)) = guard(&self.chain).get(&slot)
            && at.elapsed() < self.chain_ttl
            && (seen.exhausted || seen.since <= invoice.sent_since())
        {
            return Ok(seen.clone());
        }
        let seen = match self.read_chain(config, invoice).await {
            Ok(seen) => seen,
            Err((err, detail)) => {
                self.failed(&slot, &err, &detail);
                return Err(err);
            }
        };
        if seen.covers(invoice) {
            *guard(&self.issue) = None;
        } else {
            self.note(
                "на кошелёк Nano приходит слишком много переводов: панель видит не все, оплаты за последние сутки проверьте вручную"
                    .to_string(),
            );
        }
        if !self.chain_ttl.is_zero() {
            let mut chain = guard(&self.chain);
            chain.retain(|_, (at, _)| at.elapsed() < self.chain_ttl);
            chain.insert(slot, (Instant::now(), seen.clone()));
        }
        Ok(seen)
    }

    async fn history_page(
        &self,
        config: &ProviderConfig,
        address: &str,
        head: Option<&str>,
    ) -> Result<Value, (PaymentError, String)> {
        let mut body = json!({"action": "account_history", "account": address,
                              "count": HISTORY_COUNT.to_string(), "raw": "true"});
        if let Some(head) = head {
            body["head"] = json!(head);
        }
        match self.rpc(config, body).await {
            Err((PaymentError::Rejected(detail), _))
                if head.is_none() && detail.eq_ignore_ascii_case("account not found") =>
            {
                Ok(json!({"history": ""}))
            }
            other => other,
        }
    }

    async fn read_chain(
        &self,
        config: &ProviderConfig,
        invoice: &NanoInvoice,
    ) -> Result<Seen, (PaymentError, String)> {
        let address = invoice.address.as_str();
        let receivable = self
            .rpc(
                config,
                json!({"action": "receivable", "account": address,
                       "count": RECEIVABLE_COUNT.to_string(), "source": "true",
                       "sorting": "true",
                       "threshold": (STEP_MICRO * RAW_PER_MICRO).to_string()}),
            )
            .await?;
        let waiting = parse_receivable(&receivable);
        let floor = if receivable_rows(&receivable) >= RECEIVABLE_COUNT {
            waiting.iter().map(|item| item.raw).min().unwrap_or(0)
        } else {
            0
        };
        let mut incoming = Vec::new();
        let mut head: Option<String> = None;
        let mut since = i64::MAX;
        let mut exhausted = false;
        for page in 1..=HISTORY_PAGES {
            let history = self.history_page(config, address, head.as_deref()).await?;
            incoming.extend(parse_history(&history));
            head = history
                .get("previous")
                .and_then(text)
                .filter(|hash| is_hash(hash));
            if head.is_none() {
                since = 0;
                break;
            }
            since = history_rows(&history)
                .last()
                .and_then(|row| row.get("local_timestamp"))
                .and_then(text)
                .and_then(|time| time.parse().ok())
                .unwrap_or(0);
            if since <= invoice.sent_since() {
                break;
            }
            exhausted = page == HISTORY_PAGES;
        }
        let known: HashSet<String> = incoming.iter().map(|item| item.send.clone()).collect();
        incoming.extend(
            waiting
                .into_iter()
                .filter(|item| !known.contains(&item.send)),
        );
        Ok(Seen {
            incoming,
            since,
            floor,
            exhausted,
        })
    }

    async fn send(
        &self,
        config: &ProviderConfig,
        address: &str,
        hash: &str,
    ) -> PaymentResult<Option<SendBlock>> {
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
            .map_err(|(err, detail)| {
                self.failed(&self.slot(config, address), &err, &detail);
                err
            })?;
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

fn event_key(send: &str) -> String {
    format!("nano:{send}")
}

fn waits(err: &PaymentError) -> bool {
    err.is_retryable()
        || matches!(
            err,
            PaymentError::Http { status: 429 } | PaymentError::BadPayload(_)
        )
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

    fn supports_tills(&self) -> bool {
        false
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
                "Куда приходят платежи: адрес nano_… из вашего кошелька, например Natrium или Nault. Нужен отдельный адрес для каждой панели, другие платежи на него не принимайте. Ключи от кошелька панели не нужны",
            ),
            SettingField::url(
                "node_url",
                "Адрес узла Nano (RPC)",
                "Необязательно: пусто — публичный узел https://node.somenano.com/proxy без ключа. Узел решает, пришёл ли перевод, поэтому для заметных сумм укажите свой. Нужны команды receivable, account_history и blocks_info",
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
                "адрес узла Nano: нужен адрес вида https://узел/rpc, без логина и пароля. http подходит только для узла в своей сети".into(),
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
        let pay_url =
            page_url(&request.webhook_url, request.payment_public_id).ok_or_else(|| {
                PaymentError::NotConfigured(
                    "для оплаты Nano нужен внешний адрес панели: клиент платит на её странице"
                        .into(),
                )
            })?;
        Ok(Invoice {
            pay_url,
            external_id: Some(invoice.external_id()),
            expires_at: Some(Utc::now() + request.expires_in),
            payload: json!({
                "address": invoice.address,
                "raw": invoice.raw.to_string(),
                "xno": invoice.xno(),
                "amount_key": invoice.amount_key(),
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
        self.fetch_transfer(config, external_id, &HashSet::new())
            .await
    }

    fn amount_key(&self, external_id: &str) -> Option<String> {
        NanoInvoice::parse(external_id).map(|invoice| invoice.amount_key())
    }

    fn with_free_amount(&self, mut invoice: Invoice, taken: &HashSet<String>) -> Invoice {
        let Some(mut parsed) = invoice.external_id.as_deref().and_then(NanoInvoice::parse) else {
            return invoice;
        };
        while taken.contains(&parsed.amount_key()) {
            parsed.raw += RAW_PER_MICRO;
        }
        invoice.external_id = Some(parsed.external_id());
        invoice.payload["raw"] = json!(parsed.raw.to_string());
        invoice.payload["xno"] = json!(parsed.xno());
        invoice.payload["amount_key"] = json!(parsed.amount_key());
        invoice
    }

    async fn fetch_transfer(
        &self,
        config: &ProviderConfig,
        external_id: &str,
        claimed: &HashSet<String>,
    ) -> PaymentResult<Option<WebhookOutcome>> {
        let Some(invoice) = NanoInvoice::parse(external_id) else {
            return Ok(None);
        };
        let Some(wallet) = public_key(&invoice.address) else {
            return Ok(None);
        };
        let seen = match self.seen(config, &invoice).await {
            Ok(seen) => seen,
            Err(err) => {
                if self.log_due(&invoice.external_id()) {
                    let reason = self
                        .issue()
                        .map(|issue| issue.message)
                        .unwrap_or_else(|| err.to_string());
                    tracing::warn!(raw = %invoice.raw, "проверка оплаты Nano не прошла: {reason}");
                }
                if waits(&err) {
                    return Ok(Some(pending(&invoice)));
                }
                return Err(err);
            }
        };
        let candidates = seen
            .incoming
            .iter()
            .filter(|item| item.raw / RAW_PER_MICRO == invoice.micro())
            .filter(|item| !claimed.contains(&event_key(&item.send)));
        for item in candidates {
            let send = match self.send(config, &invoice.address, &item.send).await {
                Ok(Some(send)) => send,
                Ok(None) => continue,
                Err(err) if waits(&err) => return Ok(Some(pending(&invoice))),
                Err(err) => return Err(err),
            };
            let in_time = send.time.is_some_and(|time| time >= invoice.sent_since());
            if send.confirmed && send.to == Some(wallet) && send.raw == Some(item.raw) && in_time {
                return Ok(Some(WebhookOutcome {
                    event_key: event_key(&item.send),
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
        let wallet = wallet.trim();
        let commands = [
            json!({"action": "receivable", "account": wallet, "count": "1", "source": "true"}),
            json!({"action": "blocks_info", "hashes": ["0".repeat(64)],
                   "json_block": "true", "include_not_found": "true"}),
        ];
        let mut answer = self.history_page(config, wallet, None).await;
        for command in commands {
            if answer.is_ok()
                && let Err(err) = self.rpc(config, command).await
            {
                answer = Err(err);
            }
        }
        match answer {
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
mod tests;
