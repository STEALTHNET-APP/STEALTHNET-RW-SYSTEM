use super::*;
use crate::context::{BalanceChange, CoreApi, Notification};
use async_trait::async_trait;
use chrono::TimeZone;
use serde_json::json;
use sn_domain::ids::{AdminId, ClientId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_domain::money::Money;
use sn_domain::settings::CoreSettings;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn msk() -> FixedOffset {
    FixedOffset::east_opt(3 * 3600).unwrap()
}

fn at(y: i32, m: u32, d: u32, h: u32) -> DateTime<Utc> {
    msk()
        .with_ymd_and_hms(y, m, d, h, 0, 0)
        .unwrap()
        .with_timezone(&Utc)
}

fn config(value: serde_json::Value) -> ModuleConfig {
    ModuleConfig::from_value(&value)
}

fn rate(code: &str, micro: i64) -> store::Rate {
    store::Rate {
        currency: code.into(),
        rub_micro: micro,
        manual: false,
        rate_date: None,
        updated_at: Utc::now(),
    }
}

#[test]
fn сдвиг_на_период_держит_число_месяца() {
    let off = msk();
    let feb = shift(at(2027, 1, 31, 12), 1, 31, off);
    assert_eq!(feb, at(2027, 2, 28, 12));
    assert_eq!(anchor_for(Some(31), feb, off), 31);
    assert_eq!(anchor_for(None, feb, off), 28);
    assert_eq!(anchor_for(Some(30), feb, off), 30);
    assert_eq!(anchor_for(Some(15), feb, off), 28);
    assert_eq!(shift(feb, 1, 31, off), at(2027, 3, 31, 12));
    assert_eq!(shift(at(2026, 11, 30, 12), 3, 30, off), at(2027, 2, 28, 12));
    assert_eq!(shift(at(2027, 12, 9, 0), 12, 9, off), at(2028, 12, 9, 0));
    assert_eq!(shift(at(2027, 1, 31, 23), 1, 31, off), at(2027, 2, 28, 23));
    assert_eq!(shift(at(2028, 1, 29, 12), 1, 29, off), at(2028, 2, 29, 12));
    assert_eq!(shift(at(2027, 3, 10, 12), 36, 10, off), at(2030, 3, 10, 12));
}

#[test]
fn дни_напоминаний_и_настройки_разбираются() {
    assert_eq!(days_list("7, 3, 1").unwrap(), vec![7, 3, 1]);
    assert_eq!(days_list("1 3;3,0").unwrap(), vec![3, 1, 0]);
    assert!(days_list("неделя").unwrap_err().contains("неделя"));
    assert!(days_list("61").is_err());
    let plain = Settings::from_config(&ModuleConfig::default());
    assert_eq!(
        plain,
        Settings {
            remind_days: vec![7, 3, 1],
            remind_hour: 10,
            overdue_daily: true,
            balance_hours: 6,
            rates_auto: true,
        }
    );
    let custom = Settings::from_config(&config(json!({
        "remind_days": "14, 2",
        "remind_hour": "8",
        "overdue_daily": false,
        "balance_hours": 12,
        "rates": "manual",
    })));
    assert_eq!(custom.remind_days, vec![14, 2]);
    assert_eq!(custom.remind_hour, 8);
    assert!(!custom.overdue_daily);
    assert_eq!(custom.balance_hours, 12);
    assert!(!custom.rates_auto);
    let module = ServerFinanceModule;
    assert!(
        module
            .validate_config(&config(json!({
                "remind_days": "7, 3, 1",
                "remind_hour": 10,
                "balance_hours": 6,
                "rates": "cbr",
            })))
            .is_ok()
    );
    let problem = module
        .validate_config(&config(json!({
            "remind_days": "7, сто",
            "remind_hour": 25,
            "balance_hours": 0,
            "rates": "ecb",
        })))
        .unwrap_err()
        .to_string();
    assert!(problem.contains("сто"), "{problem}");
    assert!(problem.contains("от 0 до 23"), "{problem}");
    assert!(problem.contains("от 1 до 24"), "{problem}");
    assert!(problem.contains("откуда брать курс"), "{problem}");
}

#[test]
fn напоминание_по_дням_и_просрочке() {
    let settings = Settings::from_config(&ModuleConfig::default());
    let due: Vec<i64> = (-3..=8).filter(|d| should_remind(*d, &settings)).collect();
    assert_eq!(due, vec![-3, -2, -1, 0, 1, 3, 7]);
    let once = Settings {
        overdue_daily: false,
        ..settings
    };
    let due: Vec<i64> = (-3..=8).filter(|d| should_remind(*d, &once)).collect();
    assert_eq!(due, vec![-1, 0, 1, 3, 7]);
}

#[test]
fn пересчёт_валют_через_рубль() {
    let rates = vec![rate("USD", 82_800_000), rate("EUR", 89_800_000)];
    assert_eq!(
        convert(129_000, "RUB", "USD", &rates),
        Some((1_558, 12_077))
    );
    assert_eq!(
        convert(3_900, "USD", "RUB", &rates),
        Some((322_920, 82_800_000))
    );
    assert_eq!(convert(3_900, "USD", "EUR", &rates), Some((3_596, 922_049)));
    assert_eq!(convert(500, "EUR", "EUR", &rates), Some((500, 1_000_000)));
    assert_eq!(convert(500, "GBP", "RUB", &rates), None);
    assert_eq!(
        convert(-1_000, "USD", "RUB", &rates),
        Some((-82_800, 82_800_000))
    );
}

#[test]
fn суммы_пишутся_как_во_всей_панели() {
    assert_eq!(amount_text(129_000, "RUB"), "1\u{a0}290\u{a0}₽");
    assert_eq!(amount_text(129_050, "RUB"), "1\u{a0}290,50\u{a0}₽");
    assert_eq!(amount_text(3_950, "USD"), "$39.50");
    assert_eq!(amount_text(3_900, "USD"), "$39");
    assert_eq!(amount_text(-100, "EUR"), "-€1");
    assert_eq!(amount_text(5, "RUB"), "0,05\u{a0}₽");
    assert_eq!(
        amount_text(123_456_789, "KZT"),
        "1\u{a0}234\u{a0}567.89\u{a0}KZT"
    );
}

#[test]
fn ответы_хостеров_разбираются() {
    let timeweb = parse_balance(
        Hoster::Timeweb,
        &json!({"finances": {"balance": 7378.3, "currency": "RUB", "hours_left": 10, "monthly_cost": 1200}}),
    )
    .unwrap();
    assert_eq!(
        timeweb,
        Balance {
            minor: 737_830,
            pending_minor: None,
            currency: "RUB".into(),
            hours_left: Some(10),
        }
    );
    let vultr = parse_balance(
        Hoster::Vultr,
        &json!({"account": {"balance": -100.55, "pending_charges": 60.25, "name": "demo"}}),
    )
    .unwrap();
    assert_eq!(vultr.minor, 10_055);
    assert_eq!(vultr.pending_minor, Some(6_025));
    assert_eq!(vultr.available(), 4_030);
    assert_eq!(vultr.currency, "USD");
    let aeza = parse_balance(
        Hoster::Aeza,
        &json!({"id": 7, "balance": 4120, "currency": "eur", "region": "global"}),
    )
    .unwrap();
    assert_eq!((aeza.minor, aeza.currency.as_str()), (4_120, "EUR"));
    let wrapped = parse_balance(Hoster::AezaRu, &json!({"data": {"balance": 81_200}})).unwrap();
    assert_eq!((wrapped.minor, wrapped.currency.as_str()), (81_200, "RUB"));
    let listed = parse_balance(
        Hoster::Aeza,
        &json!({"data": {"items": [{"balance": "990", "currency": "usd"}]}}),
    )
    .unwrap();
    assert_eq!((listed.minor, listed.currency.as_str()), (990, "USD"));
    assert!(
        parse_balance(
            Hoster::Aeza,
            &json!({"error": {"slug": "invalid_api_key", "message": "Invalid API key"}})
        )
        .unwrap_err()
        .contains("Invalid API key")
    );
    let fourvps = parse_balance(
        Hoster::Fourvps,
        &json!({"error": false, "data": {"userBalance": 77825}}),
    )
    .unwrap();
    assert_eq!(
        (fourvps.minor, fourvps.currency.as_str()),
        (7_782_500, "RUB")
    );
    assert_eq!(
        parse_balance(
            Hoster::Fourvps,
            &json!({"error": true, "errorMessage": "Authentication error", "data": false})
        )
        .unwrap_err(),
        "Authentication error"
    );
    assert!(parse_balance(Hoster::Vultr, &json!({"error": "Invalid API token."})).is_err());
    for hoster in Hoster::ALL {
        assert_eq!(Hoster::parse(hoster.as_str()), Some(hoster));
    }
    assert_eq!(Hoster::parse("hetzner"), None);
}

#[test]
fn курс_цб_разбирается_из_xml_и_зеркала() {
    assert_eq!(rates::decimal_micro("82,8"), Some(82_800_000));
    assert_eq!(rates::decimal_micro("0.0000005"), Some(1));
    assert_eq!(rates::decimal_micro("1,2,3"), None);
    assert_eq!(rates::decimal_micro(""), None);
    let mut xml = b"<?xml version=\"1.0\" encoding=\"windows-1251\"?><ValCurs Date=\"10.12.2026\" name=\"Foreign Currency Market\"><Valute ID=\"R01235\"><NumCode>840</NumCode><CharCode>USD</CharCode><Nominal>1</Nominal><Name>".to_vec();
    xml.extend_from_slice(&[0xc4, 0xee, 0xeb, 0xeb, 0xe0, 0xf0]);
    xml.extend_from_slice(b"</Name><Value>82,8000</Value><VunitRate>82,8</VunitRate></Valute><Valute ID=\"R01239\"><NumCode>978</NumCode><CharCode>EUR</CharCode><Nominal>1</Nominal><Name>Euro</Name><Value>89,8012</Value></Valute><Valute ID=\"R01820\"><NumCode>392</NumCode><CharCode>JPY</CharCode><Nominal>100</Nominal><Name>Yen</Name><Value>53,1234</Value></Valute></ValCurs>");
    let cbr = parse_cbr_xml(&xml).unwrap();
    assert_eq!(cbr.date, NaiveDate::from_ymd_opt(2026, 12, 10).unwrap());
    assert_eq!(cbr.of("USD"), Some(82_800_000));
    assert_eq!(cbr.of("EUR"), Some(89_801_200));
    assert_eq!(cbr.of("JPY"), Some(531_234));
    assert!(parse_cbr_xml(b"<html>maintenance</html>").is_err());
    let mirror = parse_cbr_json(
        r#"{"Date":"2026-12-10T11:30:00+03:00","Valute":{"USD":{"Nominal":1,"Value":82.8},"KZT":{"Nominal":100,"Value":16.1234}}}"#,
    )
    .unwrap();
    assert_eq!(mirror.date, NaiveDate::from_ymd_opt(2026, 12, 10).unwrap());
    assert_eq!(mirror.of("USD"), Some(82_800_000));
    assert_eq!(mirror.of("KZT"), Some(161_234));
    assert!(parse_cbr_json("not json").is_err());
}

#[test]
fn расход_за_день_считается_по_снижениям() {
    let day = |d: u32| NaiveDate::from_ymd_opt(2027, 3, d).unwrap();
    assert_eq!(
        store::burn_per_day(&[(day(1), 10_000), (day(2), 9_000)]),
        None
    );
    assert_eq!(
        store::burn_per_day(&[
            (day(1), 10_000),
            (day(2), 9_000),
            (day(3), 50_000),
            (day(5), 46_000),
        ]),
        Some(1_250)
    );
    assert_eq!(
        store::burn_per_day(&[(day(1), 10_000), (day(5), 10_000)]),
        None
    );
}

#[tokio::test]
async fn баланс_берётся_у_хостеров_по_api() {
    let server = MockServer::start().await;
    let ok = |body: serde_json::Value| ResponseTemplate::new(200).set_body_json(body);
    Mock::given(method("GET"))
        .and(path("/aeza/api/v2/accounts/me"))
        .and(header("x-api-key", "aeza-key"))
        .respond_with(ok(json!({"balance": 4120, "currency": "eur"})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/aeza-ru/api/v2/accounts/me"))
        .and(header("x-api-key", "aeza-ru-key"))
        .respond_with(ok(json!({"balance": 81200, "currency": "rub"})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/timeweb/api/v1/account/finances"))
        .and(header("authorization", "Bearer tw-key"))
        .respond_with(ok(
            json!({"finances": {"balance": 812.0, "currency": "RUB", "hours_left": 10}}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/fourvps/api/userBalance"))
        .and(header("authorization", "Bearer fv-key"))
        .respond_with(ok(json!({"error": false, "data": {"userBalance": 1500}})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/vultr/v2/account"))
        .and(header("authorization", "Bearer vu-key"))
        .respond_with(ok(
            json!({"account": {"balance": -25.5, "pending_charges": 3.1}}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/vultr/v2/account"))
        .respond_with(
            ResponseTemplate::new(401).set_body_json(json!({"error": "Invalid API token."})),
        )
        .with_priority(10)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/timeweb/api/v1/account/finances"))
        .respond_with(ResponseTemplate::new(429))
        .with_priority(10)
        .mount(&server)
        .await;
    let endpoints = Endpoints::local(&server.uri());
    let http = client();
    let aeza = fetch_balance(&http, &endpoints, Hoster::Aeza, "aeza-key")
        .await
        .unwrap();
    assert_eq!((aeza.minor, aeza.currency.as_str()), (4_120, "EUR"));
    let aeza_ru = fetch_balance(&http, &endpoints, Hoster::AezaRu, " aeza-ru-key ")
        .await
        .unwrap();
    assert_eq!((aeza_ru.minor, aeza_ru.currency.as_str()), (81_200, "RUB"));
    let timeweb = fetch_balance(&http, &endpoints, Hoster::Timeweb, "tw-key")
        .await
        .unwrap();
    assert_eq!((timeweb.minor, timeweb.hours_left), (81_200, Some(10)));
    let fourvps = fetch_balance(&http, &endpoints, Hoster::Fourvps, "fv-key")
        .await
        .unwrap();
    assert_eq!(fourvps.minor, 150_000);
    let vultr = fetch_balance(&http, &endpoints, Hoster::Vultr, "vu-key")
        .await
        .unwrap();
    assert_eq!((vultr.minor, vultr.available()), (2_550, 2_240));
    let refused = fetch_balance(&http, &endpoints, Hoster::Vultr, "wrong-secret")
        .await
        .unwrap_err();
    assert_eq!(refused, "хостер не принял ключ API");
    let busy = fetch_balance(&http, &endpoints, Hoster::Timeweb, "other-secret")
        .await
        .unwrap_err();
    assert_eq!(busy, "хостер просит реже проверять баланс");
    assert!(!refused.contains("wrong-secret") && !busy.contains("other-secret"));
    assert!(
        fetch_balance(&http, &endpoints, Hoster::Aeza, "  ")
            .await
            .unwrap_err()
            .contains("пустой")
    );
}

#[tokio::test]
async fn баланс_one_dash_и_понятные_отказы() {
    let server = MockServer::start().await;
    let reply = |key: &str, response: ResponseTemplate| {
        Mock::given(method("GET"))
            .and(path("/onedash/api/balance"))
            .and(header("authorization", format!("Bearer {key}").as_str()))
            .respond_with(response)
            .mount(&server)
    };
    let json =
        |status: u16, body: serde_json::Value| ResponseTemplate::new(status).set_body_json(body);
    let refused = |err: &str, message: &str| json!({"type": false, "err": err, "message": message});
    reply(
        "good",
        json(
            200,
            json!({"type": true, "data": {"balance": 100.5, "currency": "RUB", "locale": "ru"}}),
        ),
    )
    .await;
    reply(
        "text",
        json(200, json!({"type": true, "data": {"balance": "7"}})),
    )
    .await;
    reply("bad", json(401, refused("unauthorized", "Invalid key"))).await;
    reply("closed", json(403, refused("ip_denied", "IP denied"))).await;
    reply(
        "busy",
        json(429, refused("rate_limit", "Too many")).insert_header("retry-after", "125"),
    )
    .await;
    reply("busy-plain", ResponseTemplate::new(429)).await;
    reply(
        "false",
        json(200, refused("wrong_parameters", "Bad request")),
    )
    .await;
    reply("odd", json(200, json!({"balance": 100}))).await;
    reply("empty", json(200, json!({"type": true, "data": {}}))).await;
    reply(
        "html",
        ResponseTemplate::new(200).set_body_string("<html>maintenance</html>"),
    )
    .await;
    reply("down", json(503, refused("unavailable", "Try later"))).await;

    let endpoints = Endpoints::local(&server.uri());
    let http = client();
    let ask = |key: &'static str| fetch_balance(&http, &endpoints, Hoster::Onedash, key);
    assert_eq!(
        ask("good").await.unwrap(),
        Balance {
            minor: 10_050,
            pending_minor: None,
            currency: "RUB".into(),
            hours_left: None,
        }
    );
    let text = ask("text").await.unwrap();
    assert_eq!((text.minor, text.currency.as_str()), (700, "RUB"));
    for (key, wanted) in [
        ("bad", "хостер не принял ключ API"),
        (
            "closed",
            "хостер не пускает с адреса панели: добавьте IP сервера в список разрешённых у ключа One Dash",
        ),
        (
            "busy",
            "хостер просит реже проверять баланс: подождите 3 мин",
        ),
        ("busy-plain", "хостер просит реже проверять баланс"),
        ("false", "Bad request"),
        ("odd", "непонятный ответ One Dash"),
        ("empty", "в ответе One Dash нет баланса"),
        ("html", "хостер прислал не JSON"),
        ("down", "хостер ответил 503: Try later"),
    ] {
        assert_eq!(ask(key).await.unwrap_err(), wanted, "{key}");
    }
    assert_eq!(
        Endpoints::default().balance_url(Hoster::Onedash),
        "https://api.rdp-onedash.ru/api/balance"
    );
}

#[tokio::test]
async fn курс_берётся_у_цб_а_при_сбое_у_зеркала() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/cbr/XML_daily.asp"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/cbr/daily_json.js"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{"Date":"2026-12-10T11:30:00+03:00","Valute":{"USD":{"Nominal":1,"Value":82.8},"EUR":{"Nominal":1,"Value":89.8}}}"#,
        ))
        .mount(&server)
        .await;
    let endpoints = Endpoints::local(&server.uri());
    let rates = fetch_cbr(&client(), &endpoints).await.unwrap();
    assert_eq!(rates.of("USD"), Some(82_800_000));
    assert_eq!(rates.of("EUR"), Some(89_800_000));
    let dead = MockServer::start().await;
    let problem = fetch_cbr(&client(), &Endpoints::local(&dead.uri()))
        .await
        .unwrap_err();
    assert!(
        problem.starts_with("ЦБ: ответ 404; зеркало: ответ 404"),
        "{problem}"
    );
}

struct FinanceCore {
    now: Mutex<DateTime<Utc>>,
    config: Mutex<ModuleConfig>,
    nodes: Mutex<Vec<BillingNode>>,
    secrets: Mutex<HashMap<String, String>>,
    endpoints: Endpoints,
    paid: Mutex<Vec<(Uuid, i64, DateTime<Utc>)>>,
    settings: Arc<CoreSettings>,
}

impl FinanceCore {
    fn new(now: DateTime<Utc>, endpoints: Endpoints) -> Arc<Self> {
        Arc::new(FinanceCore {
            now: Mutex::new(now),
            config: Mutex::new(ModuleConfig::default()),
            nodes: Mutex::new(Vec::new()),
            secrets: Mutex::new(HashMap::new()),
            endpoints,
            paid: Mutex::new(Vec::new()),
            settings: Arc::new(CoreSettings {
                remna_utc_offset_minutes: 180,
                ..CoreSettings::default()
            }),
        })
    }

    fn tick(&self, now: DateTime<Utc>) {
        *self.now.lock().unwrap() = now;
    }
}

#[async_trait]
impl CoreApi for FinanceCore {
    async fn change_balance(&self, _change: BalanceChange) -> Result<Money, ModuleError> {
        Err(ModuleError::NotImplemented("change_balance"))
    }

    async fn add_days(
        &self,
        _id: SubscriptionId,
        _days: u32,
        _reason: &str,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented("add_days"))
    }

    async fn notify(
        &self,
        _client_id: ClientId,
        _notification: Notification,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented("notify"))
    }

    async fn enqueue(&self, _job: JobPayload) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented("enqueue"))
    }

    fn now(&self) -> DateTime<Utc> {
        *self.now.lock().unwrap()
    }

    fn module_enabled(&self, module: ModuleId) -> bool {
        module == ModuleId::ServerFinance
    }

    fn module_config(&self, module: ModuleId) -> ModuleConfig {
        if module == ModuleId::ServerFinance {
            self.config.lock().unwrap().clone()
        } else {
            ModuleConfig::default()
        }
    }

    fn core_settings(&self) -> Arc<CoreSettings> {
        self.settings.clone()
    }

    async fn billing_nodes(&self) -> Result<Vec<BillingNode>, ModuleError> {
        Ok(self.nodes.lock().unwrap().clone())
    }

    async fn pay_billing_node(
        &self,
        billing: Uuid,
        amount_minor: i64,
        next_billing_at: DateTime<Utc>,
        _admin: Option<AdminId>,
    ) -> Result<(), ModuleError> {
        self.paid
            .lock()
            .unwrap()
            .push((billing, amount_minor, next_billing_at));
        for node in self.nodes.lock().unwrap().iter_mut() {
            if node.uuid == billing {
                node.next_billing_at = next_billing_at;
            }
        }
        Ok(())
    }

    async fn module_secret(
        &self,
        module: ModuleId,
        field: &str,
    ) -> Result<Option<String>, ModuleError> {
        assert_eq!(module, ModuleId::ServerFinance);
        Ok(self.secrets.lock().unwrap().get(field).cloned())
    }

    async fn set_module_secret(
        &self,
        _module: ModuleId,
        field: &str,
        value: Option<&str>,
        _admin: Option<AdminId>,
    ) -> Result<(), ModuleError> {
        let mut secrets = self.secrets.lock().unwrap();
        match value {
            Some(value) => secrets.insert(field.to_string(), value.to_string()),
            None => secrets.remove(field),
        };
        Ok(())
    }

    fn finance_endpoints(&self) -> Endpoints {
        self.endpoints.clone()
    }
}

fn billing(n: u128, name: &str, due: DateTime<Utc>, monthly: Option<i64>) -> BillingNode {
    BillingNode {
        uuid: Uuid::from_u128(n),
        node_uuid: Some(Uuid::from_u128(1000 + n)),
        name: name.into(),
        provider_uuid: Uuid::from_u128(500),
        provider: "Hetzner".into(),
        next_billing_at: due,
        monthly_minor: monthly,
    }
}

async fn taken(store: &sn_store::Store, send: bool, now: DateTime<Utc>) -> Vec<FinanceNotice> {
    let mut tx = store.begin().await.unwrap();
    let found = take_notices(&mut tx, send, now).await.unwrap();
    tx.commit().await.unwrap();
    found
}

fn due_names(notices: &[FinanceNotice]) -> Vec<(String, i64)> {
    let mut out: Vec<(String, i64)> = notices
        .iter()
        .filter_map(|n| match n {
            FinanceNotice::Due {
                title, days_left, ..
            } => Some((title.clone(), *days_left)),
            FinanceNotice::LowBalance { .. } => None,
        })
        .collect();
    out.sort();
    out
}

#[tokio::test]
async fn напоминания_по_срокам_без_повторов() {
    let Some(db) = sn_store::testing::test_store().await else {
        return;
    };
    let core = FinanceCore::new(at(2027, 3, 10, 11), Endpoints::local("http://127.0.0.1:9"));
    *core.nodes.lock().unwrap() = vec![
        billing(1, "DE-1", at(2027, 3, 13, 9), Some(3_900)),
        billing(2, "NL-2", at(2027, 3, 10, 20), None),
        billing(3, "FI-3", at(2027, 3, 8, 12), Some(1_000)),
        billing(4, "US-4", at(2027, 3, 12, 12), Some(500)),
    ];
    let ctx = ModuleContext {
        store: db.store.clone(),
        core: core.clone(),
        currency: Currency::Rub,
    };
    {
        let mut tx = db.store.begin().await.unwrap();
        store::save_term(&mut tx, Uuid::from_u128(1), None, 3, Some(11_000))
            .await
            .unwrap();
        store::add_expense(
            &mut tx,
            &store::ExpenseInput {
                title: "Домен stealthnet.app".into(),
                payee: Some("Namecheap".into()),
                amount_minor: 1_290,
                currency: "USD".into(),
                months: Some(12),
                due_at: Some(at(2027, 3, 17, 12)),
                anchor_day: Some(17),
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    ServerFinanceModule
        .run_task(&ctx, REMIND_TASK)
        .await
        .unwrap();
    ServerFinanceModule
        .run_task(&ctx, REMIND_TASK)
        .await
        .unwrap();
    let first = taken(&db.store, true, at(2027, 3, 10, 11)).await;
    assert_eq!(
        due_names(&first),
        vec![
            ("DE-1".to_string(), 3),
            ("FI-3".to_string(), -2),
            ("NL-2".to_string(), 0),
            ("Домен stealthnet.app".to_string(), 7),
        ]
    );
    let de = first
        .iter()
        .find(|n| matches!(n, FinanceNotice::Due { title, .. } if title == "DE-1"))
        .unwrap();
    assert_eq!(
        de,
        &FinanceNotice::Due {
            title: "DE-1".into(),
            payee: Some("Hetzner".into()),
            node: true,
            amount_minor: Some(11_000),
            currency: "RUB".into(),
            due_at: at(2027, 3, 13, 9),
            days_left: 3,
        }
    );
    assert!(taken(&db.store, true, at(2027, 3, 10, 12)).await.is_empty());
    core.tick(at(2027, 3, 11, 9));
    ServerFinanceModule
        .run_task(&ctx, REMIND_TASK)
        .await
        .unwrap();
    assert!(taken(&db.store, true, at(2027, 3, 11, 9)).await.is_empty());
    core.tick(at(2027, 3, 11, 10));
    ServerFinanceModule
        .run_task(&ctx, REMIND_TASK)
        .await
        .unwrap();
    assert!(
        taken(&db.store, false, at(2027, 3, 11, 10))
            .await
            .is_empty()
    );
    assert!(taken(&db.store, true, at(2027, 3, 11, 10)).await.is_empty());
    *core.config.lock().unwrap() = config(json!({"overdue_daily": false, "remind_hour": 0}));
    core.tick(at(2027, 3, 12, 0));
    ServerFinanceModule
        .run_task(&ctx, REMIND_TASK)
        .await
        .unwrap();
    assert_eq!(
        due_names(&taken(&db.store, true, at(2027, 3, 12, 0)).await),
        vec![("DE-1".to_string(), 1), ("US-4".to_string(), 0)]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn низкий_баланс_даёт_одно_уведомление_в_сутки() {
    let Some(db) = sn_store::testing::test_store().await else {
        return;
    };
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/timeweb/api/v1/account/finances"))
        .and(header("authorization", "Bearer tw-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"finances": {"balance": 812, "currency": "RUB", "hours_left": 10}}),
        ))
        .mount(&server)
        .await;
    let core = FinanceCore::new(at(2027, 3, 10, 11), Endpoints::local(&server.uri()));
    let ctx = ModuleContext {
        store: db.store.clone(),
        core: core.clone(),
        currency: Currency::Rub,
    };
    let provider = Uuid::from_u128(77);
    let other = Uuid::from_u128(78);
    {
        let mut tx = db.store.begin().await.unwrap();
        store::save_account(&mut tx, provider, "Timeweb", "timeweb", Some(100_000))
            .await
            .unwrap();
        store::save_account(&mut tx, other, "Vultr", "vultr", None)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    core.secrets
        .lock()
        .unwrap()
        .insert(token_field(provider), "tw-key".into());
    assert_eq!(balances(&ctx).await.unwrap(), 2);
    let mut conn = db.store.conn().await.unwrap();
    let saved = store::account(&mut conn, provider).await.unwrap().unwrap();
    assert_eq!(saved.balance_minor, Some(81_200));
    assert_eq!(saved.hours_left, Some(10));
    assert_eq!(saved.problem, None);
    let missing = store::account(&mut conn, other).await.unwrap().unwrap();
    assert_eq!(missing.problem.as_deref(), Some("ключ API не задан"));
    assert_eq!(missing.balance_minor, None);
    drop(conn);
    let low = taken(&db.store, true, at(2027, 3, 10, 11)).await;
    assert_eq!(
        low,
        vec![FinanceNotice::LowBalance {
            provider: "Timeweb".into(),
            balance_minor: 81_200,
            currency: "RUB".into(),
            threshold_minor: 100_000,
            hours_left: Some(10),
        }]
    );
    core.tick(at(2027, 3, 10, 12));
    assert_eq!(balances(&ctx).await.unwrap(), 0);
    core.tick(at(2027, 3, 10, 18));
    assert_eq!(balances(&ctx).await.unwrap(), 2);
    assert!(taken(&db.store, true, at(2027, 3, 10, 18)).await.is_empty());
    core.tick(at(2027, 3, 11, 1));
    assert_eq!(balances(&ctx).await.unwrap(), 2);
    assert_eq!(taken(&db.store, true, at(2027, 3, 11, 1)).await.len(), 1);
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 3);
    db.cleanup().await;
}

#[tokio::test]
async fn курс_раз_в_сутки_и_свой_курс_не_перезаписывается() {
    let Some(db) = sn_store::testing::test_store().await else {
        return;
    };
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/cbr/XML_daily.asp"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(
            b"<ValCurs Date=\"10.03.2027\" name=\"x\"><Valute ID=\"R01235\"><CharCode>USD</CharCode><Nominal>1</Nominal><Value>82,8</Value></Valute><Valute ID=\"R01239\"><CharCode>EUR</CharCode><Nominal>1</Nominal><Value>89,8</Value></Valute></ValCurs>".to_vec(),
        ))
        .expect(2)
        .mount(&server)
        .await;
    let core = FinanceCore::new(at(2027, 3, 10, 11), Endpoints::local(&server.uri()));
    let ctx = ModuleContext {
        store: db.store.clone(),
        core: core.clone(),
        currency: Currency::Rub,
    };
    {
        let mut tx = db.store.begin().await.unwrap();
        store::set_manual_rate(&mut tx, "EUR", 91_000_000, at(2027, 3, 9, 12))
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    assert!(rates_round(&ctx).await.unwrap());
    core.tick(at(2027, 3, 10, 20));
    assert!(!rates_round(&ctx).await.unwrap());
    let mut conn = db.store.conn().await.unwrap();
    let saved = store::rates(&mut conn).await.unwrap();
    let find = |rates: &[store::Rate], code: &str| {
        rates
            .iter()
            .find(|r| r.currency == code)
            .map(|r| (r.rub_micro, r.manual))
    };
    assert_eq!(find(&saved, "USD"), Some((82_800_000, false)));
    assert_eq!(find(&saved, "EUR"), Some((91_000_000, true)));
    assert!(store::clear_manual(&mut conn, "EUR").await.unwrap());
    drop(conn);
    core.tick(at(2027, 3, 11, 9));
    assert!(rates_round(&ctx).await.unwrap());
    let mut conn = db.store.conn().await.unwrap();
    let saved = store::rates(&mut conn).await.unwrap();
    assert_eq!(find(&saved, "EUR"), Some((89_800_000, false)));
    drop(conn);
    *core.config.lock().unwrap() = config(json!({"rates": "manual"}));
    core.tick(at(2027, 3, 12, 9));
    assert!(!rates_round(&ctx).await.unwrap());
    db.cleanup().await;
}

#[tokio::test]
async fn задачи_модуля_и_схема_настроек() {
    let module = ServerFinanceModule;
    assert_eq!(module.id(), ModuleId::ServerFinance);
    let names: Vec<&str> = module.tasks().iter().map(|t| t.name).collect();
    assert_eq!(names, vec![REMIND_TASK, BALANCES_TASK, RATES_TASK]);
    let keys: Vec<&str> = module.settings_schema().iter().map(|f| f.key).collect();
    assert_eq!(
        keys,
        vec![
            "remind_days",
            "remind_hour",
            "overdue_daily",
            "balance_hours",
            "rates"
        ]
    );
    assert!(!ModuleId::ServerFinance.info().enabled_by_default);
}
