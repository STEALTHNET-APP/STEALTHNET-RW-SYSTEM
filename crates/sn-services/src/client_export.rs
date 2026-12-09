use crate::Actor;
use crate::clients::ClientOps;
use crate::error::{ServiceError, ServiceResult};
use crate::remna_transfer::csv_cell;
use chrono::{DateTime, Utc};
use sn_domain::client::RegistrationSource;
use sn_domain::ids::{AdminId, TariffId};
use sn_domain::money::{Currency, Money};
use sn_domain::paging::PageRequest;
use sn_domain::subscription::admin_status;
use sn_store::{ClientFilter, ClientListItem, ClientSort, Db};
use std::collections::HashMap;

pub const EXPORT_MAX: usize = 100_000;
const EXPORT_PAGE: u32 = 1000;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Csv,
    Json,
}

impl ExportFormat {
    pub fn parse(raw: Option<&str>) -> Option<Self> {
        match raw.map(str::trim).unwrap_or("csv") {
            "csv" => Some(ExportFormat::Csv),
            "json" => Some(ExportFormat::Json),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            ExportFormat::Csv => "csv",
            ExportFormat::Json => "json",
        }
    }

    pub const fn content_type(self) -> &'static str {
        match self {
            ExportFormat::Csv => "text/csv; charset=utf-8",
            ExportFormat::Json => "application/json",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportSees {
    pub balance: bool,
    pub money: bool,
}

pub struct ExportRequest<'q> {
    pub actor: AdminId,
    pub filter: &'q ClientFilter,
    pub sort: ClientSort,
    pub format: ExportFormat,
    pub sees: ExportSees,
    pub query: &'q str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportFile {
    pub name: String,
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
    pub count: usize,
}

struct Context<'a> {
    tariffs: &'a HashMap<TariffId, String>,
    currency: Currency,
    now: DateTime<Utc>,
    sees: ExportSees,
}

fn source_title(source: RegistrationSource) -> &'static str {
    match source {
        RegistrationSource::Bot => "бот",
        RegistrationSource::Miniapp => "мини-приложение",
        RegistrationSource::Web => "сайт",
        RegistrationSource::Admin => "админка",
        RegistrationSource::Import => "импорт",
        RegistrationSource::Migration => "перенос",
    }
}

fn text(value: Option<&str>) -> String {
    value.map_or_else(String::new, |v| csv_cell(&v.replace('\t', " ")))
}

fn when(value: Option<DateTime<Utc>>) -> String {
    value.map_or_else(String::new, |at| at.format("%Y-%m-%d %H:%M").to_string())
}

fn sum(minor: i64, currency: Currency) -> String {
    let sign = if minor < 0 { "-" } else { "" };
    let whole = minor.unsigned_abs() / 100;
    let cents = minor.unsigned_abs() % 100;
    if currency == Currency::Rub && cents == 0 {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole},{cents:02}")
    }
}

fn gib(bytes: Option<u64>) -> String {
    bytes.map_or_else(String::new, |b| {
        format!("{:.2}", b as f64 / GIB).replace('.', ",")
    })
}

fn yes(value: bool) -> &'static str {
    if value { "да" } else { "нет" }
}

fn header(sees: ExportSees) -> Vec<&'static str> {
    let mut out = vec![
        "Номер",
        "Имя",
        "Telegram ID",
        "Telegram",
        "Почта",
        "Статус",
        "Тариф",
        "Подписка до (UTC)",
        "Трафик, ГБ",
        "Лимит трафика, ГБ",
        "Устройств",
        "Лимит устройств",
        "Автопродление",
    ];
    if sees.balance {
        out.push("Баланс");
    }
    if sees.money {
        out.push("Оплачено всего");
    }
    out.extend([
        "Откуда пришёл",
        "Язык",
        "Зарегистрирован (UTC)",
        "Был в сети (UTC)",
    ]);
    out
}

fn csv_row(item: &ClientListItem, cx: &Context<'_>) -> String {
    let sub = item.subscription.as_ref();
    let mirror = sub.map(|s| &s.mirror);
    let status = admin_status(sub, item.client.is_blocked(), cx.now);
    let tariff = sub
        .and_then(|s| s.tariff_id)
        .and_then(|id| cx.tariffs.get(&id))
        .map(String::as_str);
    let mut cells = vec![
        item.client.id.0.to_string(),
        text(item.name.as_deref()),
        text(item.telegram_id.as_deref()),
        text(item.telegram_username.as_deref()),
        text(item.email.as_deref()),
        status.title_ru().to_string(),
        text(tariff),
        when(mirror.and_then(|m| m.expire_at)),
        gib(mirror.and_then(|m| m.traffic_used_bytes)),
        gib(mirror
            .and_then(|m| m.traffic_limit_bytes)
            .filter(|b| *b > 0)),
        mirror
            .and_then(|m| m.devices_count)
            .map_or_else(String::new, |n| n.to_string()),
        mirror
            .and_then(|m| m.hwid_limit)
            .map_or_else(String::new, |n| n.to_string()),
        sub.map_or_else(String::new, |s| yes(s.autorenew.enabled).to_string()),
    ];
    if cx.sees.balance {
        cells.push(sum(item.balance_minor, cx.currency));
    }
    if cx.sees.money {
        cells.push(sum(item.paid_total_minor, cx.currency));
    }
    cells.extend([
        source_title(item.client.registration_source).to_string(),
        item.client.locale.as_str().to_string(),
        when(Some(item.client.created_at)),
        when(item.seen_at),
    ]);
    cells.join(";")
}

fn json_row(item: &ClientListItem, cx: &Context<'_>) -> serde_json::Value {
    let sub = item.subscription.as_ref();
    let mirror = sub.map(|s| &s.mirror);
    let tariff = sub
        .and_then(|s| s.tariff_id)
        .and_then(|id| cx.tariffs.get(&id));
    let mut row = serde_json::json!({
        "id": item.client.id,
        "name": item.name,
        "telegram_id": item.telegram_id,
        "telegram_username": item.telegram_username,
        "email": item.email,
        "status": admin_status(sub, item.client.is_blocked(), cx.now),
        "tariff": tariff,
        "expires_at": mirror.and_then(|m| m.expire_at),
        "traffic_used_bytes": mirror.and_then(|m| m.traffic_used_bytes),
        "traffic_limit_bytes": mirror.and_then(|m| m.traffic_limit_bytes),
        "devices": mirror.and_then(|m| m.devices_count),
        "device_limit": mirror.and_then(|m| m.hwid_limit),
        "autorenew": sub.map(|s| s.autorenew.enabled),
    });
    if cx.sees.balance {
        row["balance"] = serde_json::json!(Money::new(item.balance_minor, cx.currency));
    }
    if cx.sees.money {
        row["paid_total"] = serde_json::json!(Money::new(item.paid_total_minor, cx.currency));
    }
    row["source"] = serde_json::json!(item.client.registration_source.as_str());
    row["lang"] = serde_json::json!(item.client.locale.as_str());
    row["created_at"] = serde_json::json!(item.client.created_at);
    row["seen_at"] = serde_json::json!(item.seen_at);
    row
}

fn too_big() -> ServiceError {
    ServiceError::rejected(
        "clients.export_too_big",
        "В одну выгрузку входит не больше 100 000 клиентов: сузьте отбор",
    )
}

impl ClientOps<'_> {
    pub async fn export(&self, request: ExportRequest<'_>) -> ServiceResult<ExportFile> {
        let tariffs = self.tariff_names().await?;
        let now = self.services.now();
        let cx = Context {
            tariffs: &tariffs,
            currency: self.services.settings().currency,
            now,
            sees: request.sees,
        };
        let mut csv = String::new();
        let mut json: Vec<serde_json::Value> = Vec::new();
        if request.format == ExportFormat::Csv {
            csv.push('\u{feff}');
            csv.push_str(&header(request.sees).join(";"));
            csv.push_str("\r\n");
        }
        let mut count = 0usize;
        let mut after: Option<i64> = None;
        let mut after_key: Option<i64> = None;
        loop {
            let found = self
                .search_sorted(
                    request.filter,
                    request.sort,
                    PageRequest {
                        limit: EXPORT_PAGE,
                        after,
                    },
                    after_key,
                )
                .await?;
            count += found.page.items.len();
            if count > EXPORT_MAX {
                return Err(too_big());
            }
            for item in &found.page.items {
                match request.format {
                    ExportFormat::Csv => {
                        csv.push_str(&csv_row(item, &cx));
                        csv.push_str("\r\n");
                    }
                    ExportFormat::Json => json.push(json_row(item, &cx)),
                }
            }
            match found.page.next {
                Some(next) => {
                    after = Some(next);
                    after_key = found.next_key;
                }
                None => break,
            }
        }
        let bytes = match request.format {
            ExportFormat::Csv => csv.into_bytes(),
            ExportFormat::Json => {
                serde_json::to_vec(&json).map_err(|err| ServiceError::Internal(err.to_string()))?
            }
        };
        let mut conn = self.services.store().conn().await?;
        conn.audit()
            .record(&Actor::Admin(request.actor).audit(
                "client.export",
                "client",
                None,
                serde_json::json!({
                    "format": request.format.as_str(),
                    "count": count,
                    "query": request.query,
                }),
            ))
            .await?;
        Ok(ExportFile {
            name: format!(
                "clients-{}.{}",
                now.format("%Y-%m-%d"),
                request.format.as_str()
            ),
            content_type: request.format.content_type(),
            bytes,
            count,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn суммы_и_трафик_в_привычном_для_таблиц_виде() {
        assert_eq!(sum(15_000, Currency::Rub), "150");
        assert_eq!(sum(15_050, Currency::Rub), "150,50");
        assert_eq!(sum(1_205, Currency::Usd), "12,05");
        assert_eq!(sum(-700, Currency::Usd), "-7,00");
        assert_eq!(gib(Some(1024 * 1024 * 1024 * 3 / 2)), "1,50");
        assert_eq!(gib(None), "");
    }

    #[test]
    fn формулы_в_тексте_не_оживают() {
        assert_eq!(
            text(Some("=HYPERLINK(\"x\")")),
            "\"'=HYPERLINK(\"\"x\"\")\""
        );
        assert_eq!(text(Some("+7 900")), "'+7 900");
        assert_eq!(text(Some("@nick")), "'@nick");
        assert_eq!(text(Some("\t=1+1")), " =1+1");
        assert_eq!(text(Some("Иван; Петров")), "\"Иван; Петров\"");
        assert_eq!(text(Some("две\nстроки")), "две строки");
        assert_eq!(text(None), "");
    }

    #[test]
    fn формат_выгрузки_по_умолчанию_csv() {
        assert_eq!(ExportFormat::parse(None), Some(ExportFormat::Csv));
        assert_eq!(ExportFormat::parse(Some("json")), Some(ExportFormat::Json));
        assert_eq!(ExportFormat::parse(Some("xlsx")), None);
    }
}
