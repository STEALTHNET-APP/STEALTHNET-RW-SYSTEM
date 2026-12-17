use serde::Serialize;
use serde_json::Value;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const BODY_LIMIT: usize = 512 * 1024;
const PROBLEM_MAX: usize = 160;
const MINOR_LIMIT: f64 = 1e13;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Hoster {
    Aeza,
    AezaRu,
    Timeweb,
    Fourvps,
    Vultr,
    Onedash,
}

impl Hoster {
    pub const ALL: [Hoster; 6] = [
        Hoster::Aeza,
        Hoster::AezaRu,
        Hoster::Timeweb,
        Hoster::Fourvps,
        Hoster::Vultr,
        Hoster::Onedash,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Hoster::Aeza => "aeza",
            Hoster::AezaRu => "aeza_ru",
            Hoster::Timeweb => "timeweb",
            Hoster::Fourvps => "fourvps",
            Hoster::Vultr => "vultr",
            Hoster::Onedash => "onedash",
        }
    }

    pub fn parse(raw: &str) -> Option<Hoster> {
        Hoster::ALL.into_iter().find(|h| h.as_str() == raw.trim())
    }

    pub const fn title(self) -> &'static str {
        match self {
            Hoster::Aeza => "Aeza — my.aeza.net",
            Hoster::AezaRu => "Aeza — my.aeza.ru",
            Hoster::Timeweb => "Timeweb Cloud",
            Hoster::Fourvps => "4VPS",
            Hoster::Vultr => "Vultr",
            Hoster::Onedash => "One Dash",
        }
    }

    pub const fn key_hint(self) -> &'static str {
        match self {
            Hoster::Aeza | Hoster::AezaRu => "Ключ API из личного кабинета Aeza, раздел API",
            Hoster::Timeweb => "Токен API из панели Timeweb Cloud, раздел API и Terraform",
            Hoster::Fourvps => "Ключ API из личного кабинета 4VPS",
            Hoster::Vultr => "Personal Access Token из раздела Account → API в Vultr",
            Hoster::Onedash => {
                "Ключ API из личного кабинета One Dash, раздел API. Если у ключа есть список разрешённых IP, добавьте туда адрес сервера панели"
            }
        }
    }

    pub const fn default_currency(self) -> &'static str {
        match self {
            Hoster::Aeza => "EUR",
            Hoster::AezaRu | Hoster::Timeweb | Hoster::Fourvps | Hoster::Onedash => "RUB",
            Hoster::Vultr => "USD",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub aeza: String,
    pub aeza_ru: String,
    pub timeweb: String,
    pub fourvps: String,
    pub vultr: String,
    pub onedash: String,
    pub cbr_xml: String,
    pub cbr_json: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Endpoints {
            aeza: "https://my.aeza.net".into(),
            aeza_ru: "https://my.aeza.ru".into(),
            timeweb: "https://api.timeweb.cloud".into(),
            fourvps: "https://4vps.su".into(),
            vultr: "https://api.vultr.com".into(),
            onedash: "https://api.rdp-onedash.ru".into(),
            cbr_xml: "https://www.cbr.ru/scripts/XML_daily.asp".into(),
            cbr_json: "https://www.cbr-xml-daily.ru/daily_json.js".into(),
        }
    }
}

impl Endpoints {
    pub fn local(base: &str) -> Self {
        let base = base.trim_end_matches('/');
        Endpoints {
            aeza: format!("{base}/aeza"),
            aeza_ru: format!("{base}/aeza-ru"),
            timeweb: format!("{base}/timeweb"),
            fourvps: format!("{base}/fourvps"),
            vultr: format!("{base}/vultr"),
            onedash: format!("{base}/onedash"),
            cbr_xml: format!("{base}/cbr/XML_daily.asp"),
            cbr_json: format!("{base}/cbr/daily_json.js"),
        }
    }

    pub fn balance_url(&self, hoster: Hoster) -> String {
        match hoster {
            Hoster::Aeza => format!("{}/api/v2/accounts/me", self.aeza.trim_end_matches('/')),
            Hoster::AezaRu => format!("{}/api/v2/accounts/me", self.aeza_ru.trim_end_matches('/')),
            Hoster::Timeweb => format!(
                "{}/api/v1/account/finances",
                self.timeweb.trim_end_matches('/')
            ),
            Hoster::Fourvps => format!("{}/api/userBalance", self.fourvps.trim_end_matches('/')),
            Hoster::Vultr => format!("{}/v2/account", self.vultr.trim_end_matches('/')),
            Hoster::Onedash => format!("{}/api/balance", self.onedash.trim_end_matches('/')),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Balance {
    pub minor: i64,
    pub pending_minor: Option<i64>,
    pub currency: String,
    pub hours_left: Option<i32>,
}

impl Balance {
    pub fn available(&self) -> i64 {
        self.minor.saturating_sub(self.pending_minor.unwrap_or(0))
    }
}

fn http_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .timeout(TIMEOUT)
        .connect_timeout(CONNECT_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("stealthnet/", env!("CARGO_PKG_VERSION")))
}

static HTTP: sn_egress::Profile = sn_egress::Profile {
    name: "server_finance",
    build: http_builder,
};

pub fn client() -> sn_egress::Http {
    sn_egress::Http::new(&HTTP, sn_egress::Route::Updates, None)
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().replace(',', ".").parse().ok(),
        _ => None,
    }
    .filter(|v: &f64| v.is_finite())
}

fn to_minor(major: f64) -> Option<i64> {
    let minor = (major * 100.0).round();
    (minor.abs() < MINOR_LIMIT).then_some(minor as i64)
}

fn cents(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64().or_else(|| {
            n.as_f64()
                .filter(|v| v.abs() < MINOR_LIMIT)
                .map(|v| v.round() as i64)
        }),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn code(value: Option<&Value>, fallback: &str) -> String {
    value
        .and_then(Value::as_str)
        .map(|c| c.trim().to_ascii_uppercase())
        .filter(|c| c.len() == 3 && c.chars().all(|ch| ch.is_ascii_uppercase()))
        .unwrap_or_else(|| fallback.to_string())
}

pub fn short(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let clean = clean.trim();
    if clean.chars().count() <= PROBLEM_MAX {
        clean.to_string()
    } else {
        let cut: String = clean.chars().take(PROBLEM_MAX).collect();
        format!("{cut}…")
    }
}

fn error_text(body: &Value) -> Option<String> {
    let error = body.get("error")?;
    match error {
        Value::String(s) => Some(short(s)),
        Value::Object(map) => map
            .get("message")
            .or_else(|| map.get("slug"))
            .and_then(Value::as_str)
            .map(short),
        Value::Bool(true) => Some(
            body.get("errorMessage")
                .or_else(|| body.get("message"))
                .and_then(Value::as_str)
                .map_or_else(|| "хостер вернул ошибку".to_string(), short),
        ),
        _ => None,
    }
}

fn aeza_account(body: &Value) -> Option<&Value> {
    [
        Some(body),
        body.get("data"),
        body.get("data")
            .and_then(|d| d.get("items"))
            .and_then(|i| i.get(0)),
    ]
    .into_iter()
    .flatten()
    .find(|v| v.get("balance").is_some())
}

pub fn parse_balance(hoster: Hoster, body: &Value) -> Result<Balance, String> {
    let fallback = hoster.default_currency();
    match hoster {
        Hoster::Aeza | Hoster::AezaRu => {
            let Some(account) = aeza_account(body) else {
                return Err(error_text(body).unwrap_or_else(|| "в ответе Aeza нет баланса".into()));
            };
            let minor = account
                .get("balance")
                .and_then(cents)
                .ok_or("баланс Aeza не число")?;
            Ok(Balance {
                minor,
                pending_minor: None,
                currency: code(account.get("currency"), fallback),
                hours_left: None,
            })
        }
        Hoster::Timeweb => {
            let Some(finances) = body.get("finances") else {
                return Err(error_text(body)
                    .or_else(|| body.get("message").and_then(Value::as_str).map(short))
                    .unwrap_or_else(|| "в ответе Timeweb Cloud нет баланса".into()));
            };
            let minor = finances
                .get("balance")
                .and_then(number)
                .and_then(to_minor)
                .ok_or("баланс Timeweb Cloud не число")?;
            Ok(Balance {
                minor,
                pending_minor: None,
                currency: code(finances.get("currency"), fallback),
                hours_left: finances
                    .get("hours_left")
                    .and_then(number)
                    .filter(|h| *h >= 0.0 && *h < 1e7)
                    .map(|h| h.floor() as i32),
            })
        }
        Hoster::Fourvps => {
            if let Some(problem) = error_text(body) {
                return Err(problem);
            }
            let minor = body
                .get("data")
                .and_then(|d| d.get("userBalance"))
                .and_then(number)
                .and_then(to_minor)
                .ok_or("в ответе 4VPS нет баланса")?;
            Ok(Balance {
                minor,
                pending_minor: None,
                currency: fallback.to_string(),
                hours_left: None,
            })
        }
        Hoster::Vultr => {
            let Some(account) = body.get("account") else {
                return Err(error_text(body).unwrap_or_else(|| "в ответе Vultr нет баланса".into()));
            };
            let balance = account
                .get("balance")
                .and_then(number)
                .ok_or("баланс Vultr не число")?;
            let credit = to_minor(-balance).ok_or("баланс Vultr не число")?;
            let pending = account
                .get("pending_charges")
                .and_then(number)
                .and_then(to_minor)
                .filter(|p| *p >= 0);
            Ok(Balance {
                minor: credit,
                pending_minor: pending,
                currency: fallback.to_string(),
                hours_left: None,
            })
        }
        Hoster::Onedash => {
            if body.get("type").and_then(Value::as_bool) != Some(true) {
                return Err(
                    onedash_error(body).unwrap_or_else(|| "непонятный ответ One Dash".into())
                );
            }
            let data = body.get("data").ok_or("в ответе One Dash нет баланса")?;
            let minor = data
                .get("balance")
                .and_then(number)
                .and_then(to_minor)
                .ok_or("в ответе One Dash нет баланса")?;
            Ok(Balance {
                minor,
                pending_minor: None,
                currency: code(data.get("currency"), fallback),
                hours_left: None,
            })
        }
    }
}

fn onedash_error(body: &Value) -> Option<String> {
    if body.get("type").and_then(Value::as_bool) != Some(false) {
        return None;
    }
    ["message", "err"]
        .into_iter()
        .filter_map(|key| body.get(key).and_then(Value::as_str))
        .map(short)
        .find(|text| !text.is_empty())
}

fn wait_text(seconds: u64) -> String {
    match seconds {
        0..=90 => format!("{seconds} с"),
        _ => format!("{} мин", seconds.div_ceil(60)),
    }
}

pub async fn read_body(mut response: reqwest::Response) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("ответ оборвался: {}", short(&e.without_url().to_string())))?
    {
        if out.len() + chunk.len() > BODY_LIMIT {
            return Err("ответ слишком большой".into());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub fn transport(err: reqwest::Error) -> String {
    if err.is_timeout() {
        "не ответил вовремя".into()
    } else if err.is_connect() {
        "не удалось подключиться".into()
    } else {
        short(&err.without_url().to_string())
    }
}

pub async fn fetch_balance(
    http: &sn_egress::Http,
    endpoints: &Endpoints,
    hoster: Hoster,
    token: &str,
) -> Result<Balance, String> {
    let token = token.trim();
    if token.is_empty() || token.chars().any(char::is_control) {
        return Err("ключ API пустой или с недопустимыми символами".into());
    }
    let request = http
        .get(endpoints.balance_url(hoster))
        .header(reqwest::header::ACCEPT, "application/json");
    let request = match hoster {
        Hoster::Aeza | Hoster::AezaRu => request.header("x-api-key", token),
        _ => request.bearer_auth(token),
    };
    let response = request
        .send()
        .await
        .map_err(|e| format!("{}: {}", hoster.title(), transport(e)))?;
    let status = response.status();
    let wait = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|raw| raw.to_str().ok())
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|seconds| (1..=86_400).contains(seconds));
    let body = read_body(response).await?;
    let value: Option<Value> = serde_json::from_slice(&body).ok();
    if hoster == Hoster::Onedash && status == reqwest::StatusCode::FORBIDDEN {
        return Err(
            "хостер не пускает с адреса панели: добавьте IP сервера в список разрешённых у ключа One Dash"
                .into(),
        );
    }
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err("хостер не принял ключ API".into());
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(match wait {
            Some(seconds) => format!(
                "хостер просит реже проверять баланс: подождите {}",
                wait_text(seconds)
            ),
            None => "хостер просит реже проверять баланс".into(),
        });
    }
    if !status.is_success() {
        let detail = value
            .as_ref()
            .and_then(|body| error_text(body).or_else(|| onedash_error(body)));
        return Err(match detail {
            Some(detail) => format!("хостер ответил {}: {detail}", status.as_u16()),
            None => format!("хостер ответил {}", status.as_u16()),
        });
    }
    let value = value.ok_or("хостер прислал не JSON")?;
    parse_balance(hoster, &value)
}
