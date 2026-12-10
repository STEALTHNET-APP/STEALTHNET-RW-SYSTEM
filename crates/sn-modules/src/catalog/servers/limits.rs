use crate::catalog::config_number;
use crate::module::ModuleConfig;
use serde::Serialize;
use serde_json::{Map, Value};
use sn_domain::settings::SettingField;

pub struct Rule {
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub usual: i64,
    pub usual_text: &'static str,
    pub low: i64,
    pub high: i64,
}

pub const RULES: [Rule; 7] = [
    Rule {
        key: "offline",
        label: "Не на связи, минут",
        hint: "Сообщить, если данных от сервера нет столько минут. От 2 до 1440, 0\u{a0}— не\u{a0}следить.",
        usual: 5,
        usual_text: "5",
        low: 2,
        high: 1440,
    },
    Rule {
        key: "cpu",
        label: "Процессор занят, %",
        hint: "Предупредить, если процессор занят не меньше этого десять минут подряд. 0\u{a0}— не\u{a0}следить.",
        usual: 90,
        usual_text: "90",
        low: 1,
        high: 100,
    },
    Rule {
        key: "steal",
        label: "Steal, %",
        hint: "Предупредить, если хостер десять минут подряд забирает у сервера столько процессорного времени. 0\u{a0}— не\u{a0}следить.",
        usual: 20,
        usual_text: "20",
        low: 1,
        high: 100,
    },
    Rule {
        key: "memory",
        label: "Память занята, %",
        hint: "Предупредить, если память занята не меньше этого десять минут подряд. 0\u{a0}— не\u{a0}следить.",
        usual: 95,
        usual_text: "95",
        low: 1,
        high: 100,
    },
    Rule {
        key: "disk",
        label: "Диск заполнен, %",
        hint: "Предупредить, если занято столько места на самом заполненном диске сервера. 0\u{a0}— не\u{a0}следить.",
        usual: 90,
        usual_text: "90",
        low: 1,
        high: 100,
    },
    Rule {
        key: "ratio",
        label: "Атака: во сколько раз больше обычного",
        hint: "Атака — это всплеск входящего трафика во столько раз больше обычного для этого сервера, когда сам сервер уже не справляется: отбивает поддельные подключения, теряет пакеты или заполнил таблицу соединений. От 2 до 100, 0\u{a0}— не\u{a0}следить.",
        usual: 3,
        usual_text: "3",
        low: 2,
        high: 100,
    },
    Rule {
        key: "packets",
        label: "Атака: не меньше пакетов в секунду",
        hint: "Всплески слабее этого атакой не считаются. От 1000, 0\u{a0}— не\u{a0}следить за атаками.",
        usual: 20_000,
        usual_text: "20000",
        low: 1000,
        high: 100_000_000,
    },
];

impl Rule {
    pub fn allows(&self, value: i64) -> bool {
        value == 0 || (self.low..=self.high).contains(&value)
    }

    pub fn problem(&self) -> String {
        format!(
            "«{}» — целое число от {} до {} или 0",
            self.label, self.low, self.high
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Limits {
    pub offline: i64,
    pub cpu: i64,
    pub steal: i64,
    pub memory: i64,
    pub disk: i64,
    pub ratio: i64,
    pub packets: i64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits::read(|_| None)
    }
}

impl Limits {
    fn read(value: impl Fn(&Rule) -> Option<i64>) -> Self {
        let of = |index: usize| {
            let rule = &RULES[index];
            value(rule).unwrap_or(rule.usual)
        };
        Limits {
            offline: of(0),
            cpu: of(1),
            steal: of(2),
            memory: of(3),
            disk: of(4),
            ratio: of(5),
            packets: of(6),
        }
    }

    fn get(&self, key: &str) -> Option<i64> {
        Some(match key {
            "offline" => self.offline,
            "cpu" => self.cpu,
            "steal" => self.steal,
            "memory" => self.memory,
            "disk" => self.disk,
            "ratio" => self.ratio,
            "packets" => self.packets,
            _ => return None,
        })
    }

    pub fn from_config(config: &ModuleConfig) -> Self {
        Limits::read(|rule| config_number(config, rule.key).filter(|n| rule.allows(*n)))
    }

    pub fn with(&self, own: &Map<String, Value>) -> Self {
        Limits::read(|rule| {
            own.get(rule.key)
                .and_then(Value::as_i64)
                .filter(|n| rule.allows(*n))
                .or_else(|| self.get(rule.key))
        })
    }
}

pub fn own(raw: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    for (key, value) in raw {
        let Some(rule) = RULES.iter().find(|rule| rule.key == key) else {
            return Err(format!("нет порога «{key}»"));
        };
        if value.is_null() {
            continue;
        }
        match value.as_i64().filter(|n| rule.allows(*n)) {
            Some(value) => out.insert(key.clone(), Value::from(value)),
            None => return Err(rule.problem()),
        };
    }
    Ok(out)
}

pub fn fields() -> Vec<SettingField> {
    RULES
        .iter()
        .map(|rule| {
            SettingField::number(rule.key, rule.label, rule.hint).with_default(rule.usual_text)
        })
        .collect()
}

pub fn problems(config: &ModuleConfig) -> Vec<String> {
    RULES
        .iter()
        .filter(|rule| {
            let blank = match config.get(rule.key) {
                None | Some(Value::Null) => true,
                Some(Value::String(text)) => text.trim().is_empty(),
                Some(_) => false,
            };
            !blank && !config_number(config, rule.key).is_some_and(|n| rule.allows(n))
        })
        .map(Rule::problem)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn умолчания_совпадают_с_подсказками_полей() {
        for (rule, field) in RULES.iter().zip(fields()) {
            assert_eq!(rule.usual.to_string(), rule.usual_text);
            assert_eq!(field.default, Some(rule.usual_text));
            assert!(rule.allows(rule.usual));
            assert_eq!(Limits::default().get(rule.key), Some(rule.usual));
        }
    }

    #[test]
    fn свои_пороги_сервера_важнее_общих() {
        let common = Limits::from_config(&ModuleConfig(map(json!({
            "cpu": "80", "disk": 0, "memory": "много", "offline": 1
        }))));
        assert_eq!(common.cpu, 80);
        assert_eq!(common.disk, 0);
        assert_eq!(common.memory, 95);
        assert_eq!(common.offline, 5);
        let own = common.with(&map(json!({ "cpu": 0, "disk": 70, "packets": 5 })));
        assert_eq!(own.cpu, 0);
        assert_eq!(own.disk, 70);
        assert_eq!(own.packets, 20_000);
    }

    #[test]
    fn чужие_и_невозможные_пороги_отклоняются() {
        assert_eq!(
            own(&map(json!({ "cpu": 50, "disk": null }))).unwrap(),
            map(json!({ "cpu": 50 }))
        );
        assert!(own(&map(json!({ "cpu": 101 }))).is_err());
        assert!(own(&map(json!({ "cpu": "50" }))).is_err());
        assert!(own(&map(json!({ "взлом": 1 }))).is_err());
        assert_eq!(
            problems(&ModuleConfig(map(json!({ "cpu": "90", "disk": "" })))),
            Vec::<String>::new()
        );
        assert_eq!(
            problems(&ModuleConfig(map(json!({ "cpu": "x", "offline": -3 })))).len(),
            2
        );
    }
}
