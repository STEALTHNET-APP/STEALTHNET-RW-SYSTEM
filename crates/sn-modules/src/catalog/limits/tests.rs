use super::*;
use chrono::TimeZone;

fn utc(day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, day, hour, minute, 0)
        .unwrap()
}

fn moscow() -> FixedOffset {
    offset_of(180)
}

fn sub(trial: bool, unlimited: bool, devices: Option<u32>) -> SubFacts {
    SubFacts {
        subscription_id: SubscriptionId(1),
        client_id: ClientId(2),
        tariff_id: None,
        trial,
        unlimited,
        devices,
    }
}

fn input() -> RuleInput {
    RuleInput {
        enabled: true,
        audience: Audience::All,
        traffic: TrafficScope::Any,
        tariff_ids: Vec::new(),
        client_ids: Vec::new(),
        devices_min: None,
        period: Period::Day,
        limit_gb: 50.0,
        per_device: false,
        warn: true,
        alert: false,
        restriction: Restriction::None,
        squad: None,
        hold_hours: None,
        message: None,
        message_en: None,
        note: None,
    }
}

fn name(id: i64, name: &str, category: &str, deleted: bool, twin: bool) -> store::TariffName {
    store::TariffName {
        id: TariffId(id),
        name: name.into(),
        category: category.into(),
        deleted,
        twin,
    }
}

#[test]
fn окно_суток_и_недели_считается_по_часам_панели() {
    let day = window(Period::Day, utc(18, 21, 30), moscow());
    assert_eq!(day.start, NaiveDate::from_ymd_opt(2026, 11, 19).unwrap());
    assert_eq!(day.starts_at, utc(18, 21, 0));
    assert_eq!(day.ends_at, utc(19, 21, 0));
    let week = window(Period::Week, utc(18, 12, 0), moscow());
    assert_eq!(week.start, NaiveDate::from_ymd_opt(2026, 11, 16).unwrap());
    assert_eq!(week.starts_at, utc(15, 21, 0));
    assert_eq!(week.ends_at, utc(22, 21, 0));
    let sunday_night = window(Period::Week, utc(22, 20, 59), moscow());
    assert_eq!(sunday_night.start, week.start);
    let monday = window(Period::Week, utc(22, 21, 0), moscow());
    assert_eq!(monday.start, NaiveDate::from_ymd_opt(2026, 11, 23).unwrap());
    assert_eq!(until_text(day.ends_at, moscow()), "20.11 в 00:00");
    assert_eq!(offset_of(5000), offset_of(1439));
}

#[test]
fn счётчик_начинает_окно_с_последнего_замера_у_границы() {
    let offset = offset_of(0);
    let first = advance(None, 100, utc(18, 23, 50), offset);
    assert_eq!(first.used(Period::Day), 0);
    let later = advance(Some(&first), 160, utc(18, 23, 55), offset);
    assert_eq!(later.used(Period::Day), 60);
    let after_midnight = advance(Some(&later), 170, utc(19, 0, 5), offset);
    assert_eq!(after_midnight.day_base, 160);
    assert_eq!(after_midnight.used(Period::Day), 10);
    assert_eq!(after_midnight.used(Period::Week), 70);
    let evening = advance(None, 100, utc(18, 20, 0), offset);
    let after_gap = advance(Some(&evening), 500, utc(19, 6, 0), offset);
    assert_eq!(after_gap.used(Period::Day), 0);
    assert_eq!(after_gap.used(Period::Week), 400);
    let reset = advance(Some(&later), 40, utc(18, 23, 58), offset);
    assert_eq!(reset.used(Period::Day), 0);
    assert_eq!(reset.used(Period::Week), 0);
    let next_week = advance(Some(&later), 900, utc(23, 9, 0), offset);
    assert_eq!(next_week.used(Period::Week), 0);
}

#[test]
fn правило_выбирает_подписки_по_свойствам_тарифа() {
    let mut rule = validate(&input(), utc(18, 0, 0)).unwrap();
    assert!(rule.matches(&sub(true, true, None)));
    assert!(rule.matches(&sub(false, false, Some(3))));
    rule.audience = Audience::Paid;
    rule.traffic = TrafficScope::Unlimited;
    assert!(!rule.matches(&sub(true, true, None)));
    assert!(rule.matches(&sub(false, true, None)));
    assert!(!rule.matches(&sub(false, false, None)));
    rule.devices_min = Some(3);
    assert!(!rule.matches(&sub(false, true, Some(2))));
    assert!(!rule.matches(&sub(false, true, None)));
    assert!(rule.matches(&sub(false, true, Some(5))));
    assert_eq!(rule.threshold(&sub(false, true, Some(5))), 50 * GIB);
    rule.per_device = true;
    assert_eq!(rule.threshold(&sub(false, true, Some(5))), 250 * GIB);
    assert_eq!(rule.threshold(&sub(false, true, None)), 50 * GIB);
    assert_eq!(
        rule.describe(&TariffNames::new()),
        "Платные без лимита трафика, от 3 устройств · 50\u{a0}ГБ на устройство в сутки"
    );
    rule.enabled = false;
    assert!(!rule.matches(&sub(false, true, Some(5))));
}

#[test]
fn правило_для_выбранных_тарифов_берёт_только_их_подписки() {
    let mut rule = validate(
        &RuleInput {
            audience: Audience::Trial,
            traffic: TrafficScope::Unlimited,
            tariff_ids: vec![TariffId(7), TariffId(9), TariffId(7)],
            ..input()
        },
        utc(18, 0, 0),
    )
    .unwrap();
    assert_eq!(rule.tariff_ids, [TariffId(7), TariffId(9)]);
    assert_eq!(
        (rule.audience, rule.traffic),
        (Audience::All, TrafficScope::Any)
    );
    let on = |tariff: Option<i64>, devices: Option<u32>| SubFacts {
        tariff_id: tariff.map(TariffId),
        ..sub(false, false, devices)
    };
    assert!(rule.matches(&on(Some(7), None)));
    assert!(rule.matches(&on(Some(9), None)));
    assert!(!rule.matches(&on(Some(8), None)));
    assert!(!rule.matches(&on(None, None)));
    assert!(!rule.matches(&sub(true, true, None)));
    rule.devices_min = Some(3);
    assert!(!rule.matches(&on(Some(7), Some(2))));
    assert!(rule.matches(&on(Some(7), Some(3))));
}

#[test]
fn правило_называет_выбранные_тарифы() {
    let names: TariffNames = [
        name(1, "Стандарт", "Обычные", false, true),
        name(2, "Семейный", "Обычные", false, false),
        name(3, "Старый", "Архив", true, false),
        name(4, "Стандарт", "Архив", true, true),
        name(5, "Пятый", "Обычные", false, false),
    ]
    .into_iter()
    .map(|name| (name.id, name))
    .collect();
    let group = |ids: &[i64], devices_min: Option<u32>| {
        validate(
            &RuleInput {
                tariff_ids: ids.iter().copied().map(TariffId).collect(),
                devices_min,
                ..input()
            },
            utc(18, 0, 0),
        )
        .unwrap()
        .group(&names)
    };
    assert_eq!(group(&[2], None), "Тариф «Семейный»");
    assert_eq!(
        group(&[2, 1], Some(5)),
        "Тарифы «Семейный», «Стандарт» (Обычные), от 5 устройств"
    );
    assert_eq!(
        group(&[3, 4], None),
        "Тарифы «Старый» (удалён), «Стандарт» (Архив, удалён)"
    );
    assert_eq!(
        group(&[2, 3, 5, 1, 4], None),
        "Тарифы «Семейный», «Старый» (удалён), «Пятый» и ещё 2"
    );
    assert_eq!(group(&[77], None), "Тариф №77");
}

#[test]
fn свой_текст_правила_проверяется_как_тексты_бота() {
    let now = utc(18, 0, 0);
    let with = |restriction, ru: Option<&str>, en: Option<&str>| {
        validate(
            &RuleInput {
                restriction,
                message: ru.map(str::to_string),
                message_en: en.map(str::to_string),
                ..input()
            },
            now,
        )
    };
    let saved = with(
        Restriction::None,
        Some("  На вашем тарифе <b>{limit}</b> {per}, а прошло {used} & больше  "),
        Some("{used} of {limit} {per}"),
    )
    .unwrap();
    assert_eq!(
        saved.message.as_deref(),
        Some("На вашем тарифе <b>{limit}</b> {per}, а прошло {used} &amp; больше")
    );
    assert_eq!(saved.message_en.as_deref(), Some("{used} of {limit} {per}"));
    let empty = with(Restriction::None, Some("  \n "), Some("")).unwrap();
    assert_eq!((empty.message, empty.message_en), (None, None));
    let reason = |restriction, ru: Option<&str>, en: Option<&str>| match with(restriction, ru, en) {
        Err(ModuleError::Invalid(text)) => text,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        reason(Restriction::None, Some("Ограничили до {until}"), None),
        "Сообщение клиенту: подстановки {until} здесь нет, можно: {when}, {used}, {limit}, {per}, {tariff}, {sub_index}, {id}, {user}"
    );
    assert!(with(Restriction::Disable, Some("Ограничили до {until}"), None).is_ok());
    assert!(with(Restriction::None, Some("Здравствуйте, {user}"), None).is_ok());
    for restriction in [Restriction::None, Restriction::Disable] {
        let named = with(restriction, Some("{tariff} №{sub_index}"), None).unwrap();
        assert_eq!(named.message.as_deref(), Some("{tariff} №{sub_index}"));
    }
    assert_eq!(
        reason(Restriction::None, Some("<b>жирный"), None),
        "Сообщение клиенту: тег <b> не закрыт"
    );
    assert_eq!(
        reason(Restriction::None, Some("Текст"), Some("<i>text")),
        "Сообщение клиенту на английском: тег <i> не закрыт"
    );
    assert_eq!(
        reason(Restriction::None, None, Some("Only English")),
        "Напишите сообщение клиенту на русском"
    );
    let long = "я".repeat(MESSAGE_MAX);
    assert!(with(Restriction::None, Some(&long), None).is_ok());
    assert_eq!(
        reason(Restriction::None, Some(&format!("{long}я")), None),
        "Сообщение клиенту: длиннее 3500 знаков"
    );
}

#[test]
fn правило_проверяется_перед_сохранением() {
    let now = utc(18, 0, 0);
    let half = RuleInput {
        limit_gb: 0.5,
        ..input()
    };
    assert_eq!(validate(&half, now).unwrap().limit_bytes, GIB / 2);
    for bad in [
        RuleInput {
            limit_gb: 0.0,
            ..input()
        },
        RuleInput {
            limit_gb: f64::NAN,
            ..input()
        },
        RuleInput {
            devices_min: Some(0),
            ..input()
        },
        RuleInput {
            restriction: Restriction::Squad,
            ..input()
        },
        RuleInput {
            warn: false,
            ..input()
        },
        RuleInput {
            note: Some("я".repeat(201)),
            ..input()
        },
    ] {
        assert!(validate(&bad, now).is_err(), "{bad:?}");
    }
    let squad = Uuid::from_u128(7);
    let moved = validate(
        &RuleInput {
            restriction: Restriction::Squad,
            squad: Some(squad),
            warn: false,
            note: Some("  ночной сквад  ".into()),
            ..input()
        },
        now,
    )
    .unwrap();
    assert_eq!(moved.squad, Some(squad));
    assert_eq!(moved.note.as_deref(), Some("ночной сквад"));
    let plain = validate(
        &RuleInput {
            squad: Some(squad),
            ..input()
        },
        now,
    )
    .unwrap();
    assert_eq!(plain.squad, None);
}

#[test]
fn уведомление_клиенту_несёт_готовые_значения() {
    let exceed = store::Exceed {
        id: 1,
        rule_id: 2,
        subscription_id: SubscriptionId(3),
        client_id: ClientId(4),
        period: Period::Day,
        window_start: NaiveDate::from_ymd_opt(2026, 11, 18).unwrap(),
        window_end: utc(18, 21, 0),
        limit_bytes: 50 * GIB,
        used_bytes: 63 * GIB + GIB / 5,
        warn: true,
        alert: true,
        restriction: Restriction::Disable,
        squad: None,
        previous_squads: Vec::new(),
        restrict_tries: 0,
        exceeded_at: utc(18, 12, 0),
        warned_at: None,
        restricted_at: None,
        restrict_note: None,
        lifted_at: None,
        lift_reason: None,
        lift_due_at: None,
        hold_hours: None,
    };
    let warning = notice(&exceed, TEMPLATE_RESTRICTED, None, moscow());
    assert_eq!(warning.template, TEMPLATE_RESTRICTED);
    assert_eq!(warning.params["used"], "63,2\u{a0}ГБ");
    assert_eq!(warning.params["limit"], "50\u{a0}ГБ");
    assert_eq!(warning.params["when"], "Сегодня");
    assert_eq!(warning.params["per"], "в сутки");
    assert_eq!(warning.params["until"], "19.11 в 00:00");
    assert_eq!(warning.params["also_mail"], true);
    assert_eq!(warning.params["subscription_id"], 3);
    assert!(warning.params.get("text").is_none());
    let lifted = notice(&exceed, TEMPLATE_LIFTED, None, moscow());
    assert_eq!(lifted.params["also_mail"], false);
    assert_eq!(lifted.params["subscription_id"], 3);
    let own = |restriction, text_en: Option<&str>| RuleMessage {
        restriction,
        text: "Свой текст".into(),
        text_en: text_en.map(str::to_string),
    };
    let restricted = own(Restriction::Disable, Some("Own text"));
    let told = |template, own: &RuleMessage| notice(&exceed, template, Some(own), moscow()).params;
    let params = told(TEMPLATE_RESTRICTED, &restricted);
    assert_eq!(params["text"], "Свой текст");
    assert_eq!(params["text_en"], "Own text");
    assert_eq!(params["until"], "19.11 в 00:00");
    assert!(told(TEMPLATE_WARNING, &restricted).get("text").is_none());
    assert!(told(TEMPLATE_LIFTED, &restricted).get("text").is_none());
    let warn = own(Restriction::None, None);
    let params = told(TEMPLATE_WARNING, &warn);
    assert_eq!(params["text"], "Свой текст");
    assert!(params.get("text_en").is_none());
    assert!(told(TEMPLATE_RESTRICTED, &warn).get("text").is_none());
    let held = store::Exceed {
        lift_due_at: Some(utc(21, 12, 0)),
        ..exceed
    };
    let params = notice(&held, TEMPLATE_RESTRICTED, None, moscow()).params;
    assert_eq!(params["until"], "21.11 в 15:00");
    assert_eq!(params["until_at"], serde_json::json!(utc(21, 12, 0)));
}

#[test]
fn правило_для_выбранных_клиентов_берёт_только_их() {
    let now = utc(18, 0, 0);
    let chosen = RuleInput {
        audience: Audience::Clients,
        traffic: TrafficScope::Limited,
        tariff_ids: vec![TariffId(7)],
        client_ids: vec![ClientId(2), ClientId(5), ClientId(2)],
        ..input()
    };
    let rule = validate(&chosen, now).unwrap();
    assert_eq!(rule.client_ids, [ClientId(2), ClientId(5)]);
    assert!(rule.tariff_ids.is_empty());
    assert_eq!(rule.traffic, TrafficScope::Any);
    assert!(rule.matches(&sub(true, true, None)));
    assert!(rule.matches(&sub(false, false, Some(3))));
    assert!(!rule.matches(&SubFacts {
        client_id: ClientId(3),
        ..sub(false, true, None)
    }));
    assert_eq!(
        rule.describe(&TariffNames::new()),
        "Выбранные клиенты (2) · 50\u{a0}ГБ в сутки"
    );
    let empty = Rule {
        client_ids: Vec::new(),
        ..rule
    };
    assert!(!empty.matches(&sub(true, true, None)));
    let nobody = RuleInput {
        client_ids: Vec::new(),
        ..chosen.clone()
    };
    assert!(validate(&nobody, now).is_err());
    let many = RuleInput {
        client_ids: (1..=1_001).map(ClientId).collect(),
        ..chosen
    };
    assert!(validate(&many, now).is_err());
    let ignored = RuleInput {
        client_ids: vec![ClientId(2)],
        ..input()
    };
    assert!(validate(&ignored, now).unwrap().client_ids.is_empty());
}

#[test]
fn срок_меры_от_часа_до_тридцати_дней_и_только_вместе_с_мерой() {
    let now = utc(18, 0, 0);
    let with = |restriction, hold_hours| RuleInput {
        restriction,
        hold_hours,
        ..input()
    };
    for hours in [1, 72, 720] {
        let rule = validate(&with(Restriction::Disable, Some(hours)), now).unwrap();
        assert_eq!(rule.hold_hours, Some(hours));
    }
    for hours in [0, 721, u32::MAX] {
        assert!(validate(&with(Restriction::Disable, Some(hours)), now).is_err());
    }
    let warning = validate(&with(Restriction::None, Some(72)), now).unwrap();
    assert_eq!(warning.hold_hours, None);
    let usual = validate(&with(Restriction::Disable, None), now).unwrap();
    assert_eq!(usual.hold_hours, None);
}

#[test]
fn старое_правило_без_новых_полей_читается_как_раньше() {
    let old: RuleInput = serde_json::from_value(serde_json::json!({
        "audience": "paid", "traffic": "unlimited", "period": "day",
        "limit_gb": 50, "warn": true, "restriction": "disable"
    }))
    .unwrap();
    let rule = validate(&old, utc(18, 0, 0)).unwrap();
    assert_eq!(rule.audience, Audience::Paid);
    assert!(rule.client_ids.is_empty());
    assert_eq!(rule.hold_hours, None);
}

#[test]
fn список_не_трогать_понимает_номера_и_отвергает_остальное() {
    let config = |text: &str| ModuleConfig::from_value(&serde_json::json!({ "skip": text }));
    let parsed = skip::parse(&config("12, №7;\n#40  12")).unwrap();
    assert_eq!(parsed.into_iter().collect::<Vec<_>>(), [7, 12, 40]);
    assert!(skip::parse(&config("")).unwrap().is_empty());
    assert!(
        skip::parse(&ModuleConfig::from_value(&serde_json::json!({})))
            .unwrap()
            .is_empty()
    );
    for bad in ["@ivan", "0", "-5", "12, abc"] {
        assert!(skip::parse(&config(bad)).is_err(), "{bad}");
    }
    let many: Vec<String> = (1..=1_001).map(|n| n.to_string()).collect();
    assert!(skip::parse(&config(&many.join(","))).is_err());
}
