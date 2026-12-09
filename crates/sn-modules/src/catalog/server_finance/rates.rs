use super::hosters::{Endpoints, read_body, short, transport};
use chrono::NaiveDate;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CbrRates {
    pub date: NaiveDate,
    pub rates: Vec<(String, i64)>,
}

impl CbrRates {
    pub fn of(&self, currency: &str) -> Option<i64> {
        self.rates
            .iter()
            .find(|(code, _)| code == currency)
            .map(|(_, micro)| *micro)
    }
}

pub fn decimal_micro(raw: &str) -> Option<i64> {
    let raw = raw.trim();
    let (whole, fraction) = match raw.find([',', '.']) {
        Some(at) => (&raw[..at], &raw[at + 1..]),
        None => (raw, ""),
    };
    if whole.is_empty()
        || !whole.chars().all(|c| c.is_ascii_digit())
        || !fraction.chars().all(|c| c.is_ascii_digit())
        || whole.len() > 9
    {
        return None;
    }
    let mut micro: i64 = whole.parse::<i64>().ok()? * 1_000_000;
    let digits: Vec<i64> = fraction
        .chars()
        .filter_map(|c| c.to_digit(10).map(i64::from))
        .collect();
    let mut scale = 100_000;
    for digit in digits.iter().take(6) {
        micro += digit * scale;
        scale /= 10;
    }
    if digits.get(6).is_some_and(|d| *d >= 5) {
        micro += 1;
    }
    Some(micro)
}

fn tag<'a>(block: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let start = block.find(&open)? + open.len();
    let end = block[start..].find(&close)? + start;
    Some(block[start..end].trim())
}

fn per_unit(value: i64, nominal: i64) -> Option<i64> {
    (nominal > 0 && value > 0).then(|| (value + nominal / 2) / nominal)
}

pub fn parse_cbr_xml(bytes: &[u8]) -> Result<CbrRates, String> {
    let text = String::from_utf8_lossy(bytes);
    let head_at = text.find("<ValCurs").ok_or("в ответе ЦБ нет курсов")?;
    let head_end = text[head_at..]
        .find('>')
        .map(|i| head_at + i)
        .ok_or("в ответе ЦБ нет курсов")?;
    let head = &text[head_at..head_end];
    let date_at = head.find("Date=\"").ok_or("в ответе ЦБ нет даты")? + 6;
    let date_raw: String = head[date_at..].chars().take_while(|c| *c != '"').collect();
    let date = NaiveDate::parse_from_str(date_raw.trim(), "%d.%m.%Y")
        .map_err(|_| "дата в ответе ЦБ не разобрана".to_string())?;
    let mut rates = Vec::new();
    let mut rest = &text[head_end..];
    while let Some(at) = rest.find("<Valute") {
        let Some(end) = rest[at..].find("</Valute>") else {
            break;
        };
        let block = &rest[at..at + end];
        rest = &rest[at + end + 9..];
        let Some(code) = tag(block, "CharCode")
            .filter(|c| c.len() == 3 && c.chars().all(|ch| ch.is_ascii_uppercase()))
        else {
            continue;
        };
        let unit = tag(block, "VunitRate").and_then(decimal_micro).or_else(|| {
            let nominal: i64 = tag(block, "Nominal")?.parse().ok()?;
            per_unit(decimal_micro(tag(block, "Value")?)?, nominal)
        });
        if let Some(unit) = unit.filter(|u| *u > 0) {
            rates.push((code.to_string(), unit));
        }
    }
    if rates.is_empty() {
        return Err("в ответе ЦБ нет курсов".into());
    }
    Ok(CbrRates { date, rates })
}

pub fn parse_cbr_json(text: &str) -> Result<CbrRates, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|_| "зеркало курса прислало не JSON".to_string())?;
    let date_raw = value
        .get("Date")
        .and_then(serde_json::Value::as_str)
        .ok_or("в ответе зеркала нет даты")?;
    let date = date_raw
        .get(..10)
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .ok_or("дата в ответе зеркала не разобрана")?;
    let valute = value
        .get("Valute")
        .and_then(serde_json::Value::as_object)
        .ok_or("в ответе зеркала нет курсов")?;
    let mut rates = Vec::new();
    for (code, item) in valute {
        if code.len() != 3 || !code.chars().all(|c| c.is_ascii_uppercase()) {
            continue;
        }
        let nominal = item
            .get("Nominal")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(1);
        let Some(value) = item
            .get("Value")
            .and_then(serde_json::Value::as_f64)
            .filter(|v| v.is_finite() && *v > 0.0 && *v < 1e9)
        else {
            continue;
        };
        if let Some(unit) = per_unit((value * 1_000_000.0).round() as i64, nominal) {
            rates.push((code.clone(), unit));
        }
    }
    if rates.is_empty() {
        return Err("в ответе зеркала нет курсов".into());
    }
    rates.sort();
    Ok(CbrRates { date, rates })
}

async fn get(http: &sn_egress::Http, url: &str) -> Result<Vec<u8>, String> {
    let response = http.get(url).send().await.map_err(transport)?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("ответ {}", status.as_u16()));
    }
    read_body(response).await
}

pub async fn fetch_cbr(http: &sn_egress::Http, endpoints: &Endpoints) -> Result<CbrRates, String> {
    let primary = match get(http, &endpoints.cbr_xml).await {
        Ok(body) => match parse_cbr_xml(&body) {
            Ok(rates) => return Ok(rates),
            Err(problem) => problem,
        },
        Err(problem) => problem,
    };
    let mirror = match get(http, &endpoints.cbr_json).await {
        Ok(body) => match parse_cbr_json(&String::from_utf8_lossy(&body)) {
            Ok(rates) => return Ok(rates),
            Err(problem) => problem,
        },
        Err(problem) => problem,
    };
    Err(short(&format!("ЦБ: {primary}; зеркало: {mirror}")))
}
