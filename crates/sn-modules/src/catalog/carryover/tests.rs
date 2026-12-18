use super::*;
use chrono::NaiveDate;

fn config(value: serde_json::Value) -> ModuleConfig {
    ModuleConfig::from_value(&value)
}

fn body(service: &str, ends_on: NaiveDate, files: Vec<i64>) -> NewRequestBody {
    NewRequestBody {
        service: service.into(),
        ends_on,
        message: None,
        files,
    }
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[test]
fn настройки_по_умолчанию_только_без_оплат_и_180_дней() {
    let settings = Settings::parse(&config(serde_json::json!({}))).unwrap();
    assert_eq!(settings.who, Who::Unpaid);
    assert_eq!(settings.max_days, 180);
    assert_eq!(settings.day_cap(), 180);
    let open = Settings::parse(&config(
        serde_json::json!({ "who": "all", "max_days": "0" }),
    ))
    .unwrap();
    assert_eq!(open.who, Who::All);
    assert_eq!(open.day_cap(), DAYS_MAX);
    assert!(Settings::parse(&config(serde_json::json!({ "max_days": 4000 }))).is_err());
    assert!(Settings::parse(&config(serde_json::json!({ "max_days": -1 }))).is_err());
    assert!(Settings::parse(&config(serde_json::json!({ "who": "paid" }))).is_err());
}

#[test]
fn заявка_проверяет_сервис_дату_и_скриншоты() {
    let today = day(2026, 12, 18);
    let (service, message, files) = check_body(
        &body("  Быстрый   VPN ", day(2027, 2, 1), vec![7, 3, 7]),
        today,
    )
    .unwrap();
    assert_eq!(service, "Быстрый VPN");
    assert_eq!(message, None);
    assert_eq!(files, vec![3, 7]);
    let code = |result: Result<(String, Option<String>, Vec<i64>), CarryError>| match result {
        Err(CarryError::Refused(refusal)) => refusal.code,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        code(check_body(&body(" ", day(2027, 2, 1), vec![1]), today)),
        "carryover.service"
    );
    assert_eq!(
        code(check_body(
            &body(&"я".repeat(101), day(2027, 2, 1), vec![1]),
            today
        )),
        "carryover.service"
    );
    assert_eq!(
        code(check_body(&body("VPN", today, vec![1]), today)),
        "carryover.date"
    );
    assert_eq!(
        code(check_body(&body("VPN", day(2029, 1, 1), vec![1]), today)),
        "carryover.date"
    );
    assert_eq!(
        code(check_body(&body("VPN", day(2027, 2, 1), vec![]), today)),
        "carryover.files"
    );
    assert_eq!(
        code(check_body(
            &body("VPN", day(2027, 2, 1), vec![1, 2, 3, 4, 5, 6]),
            today
        )),
        "carryover.files"
    );
    let mut long = body("VPN", day(2027, 2, 1), vec![1]);
    long.message = Some("а".repeat(1001));
    assert_eq!(code(check_body(&long, today)), "carryover.message");
}

#[test]
fn поле_выбора_с_подписями() {
    let schema = CarryoverModule.settings_schema();
    assert_eq!(schema.len(), 2);
    assert!(
        CarryoverModule
            .validate_config(&config(serde_json::json!({})))
            .is_ok()
    );
}
