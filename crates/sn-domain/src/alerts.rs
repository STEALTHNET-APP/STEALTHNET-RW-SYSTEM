use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SETTING_KEY: &str = "alerts.telegram";
pub const START_PREFIX: &str = "alerts_";
pub const TOPIC_RIGHT: &str = "manage_topics";
pub const TOPIC_MAX: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertKind {
    Support,
    Orders,
    Stars,
    Refunds,
    Withdrawals,
    Payments,
    Traffic,
    Nodes,
    Clients,
    Sales,
    Security,
    Sync,
    Backups,
    Bot,
    Proxy,
    Captcha,
}

impl AlertKind {
    pub const ALL: [AlertKind; 16] = [
        AlertKind::Support,
        AlertKind::Orders,
        AlertKind::Stars,
        AlertKind::Refunds,
        AlertKind::Withdrawals,
        AlertKind::Payments,
        AlertKind::Traffic,
        AlertKind::Nodes,
        AlertKind::Clients,
        AlertKind::Sales,
        AlertKind::Security,
        AlertKind::Sync,
        AlertKind::Backups,
        AlertKind::Bot,
        AlertKind::Proxy,
        AlertKind::Captcha,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            AlertKind::Support => "support",
            AlertKind::Orders => "orders",
            AlertKind::Stars => "stars",
            AlertKind::Refunds => "refunds",
            AlertKind::Withdrawals => "withdrawals",
            AlertKind::Payments => "payments",
            AlertKind::Traffic => "traffic",
            AlertKind::Nodes => "nodes",
            AlertKind::Clients => "clients",
            AlertKind::Sales => "sales",
            AlertKind::Security => "security",
            AlertKind::Sync => "sync",
            AlertKind::Backups => "backups",
            AlertKind::Bot => "bot",
            AlertKind::Proxy => "proxy",
            AlertKind::Captcha => "captcha",
        }
    }

    pub const fn title_ru(self) -> &'static str {
        match self {
            AlertKind::Support => "Обращения в поддержку",
            AlertKind::Orders => "Заказы и списания с карты на ручной проверке",
            AlertKind::Stars => "Оплаты звёздами на разборе",
            AlertKind::Refunds => "Возвраты: автоматические и незавершённые",
            AlertKind::Withdrawals => "Заявки на вывод",
            AlertKind::Payments => "Споры и возвраты в платёжных системах",
            AlertKind::Traffic => "Превышения трафика",
            AlertKind::Nodes => "Ноды",
            AlertKind::Clients => "Новые клиенты",
            AlertKind::Sales => "Новые оплаты",
            AlertKind::Security => "Безопасность: вход и журнал действий",
            AlertKind::Sync => "Перенос в Remnawave и обратно",
            AlertKind::Backups => "Резервные копии: сбои и восстановление",
            AlertKind::Bot => "Сбои вебхука и флуд в боте",
            AlertKind::Proxy => "Исходящий прокси: сбои и восстановление",
            AlertKind::Captcha => "Капча антибота: сбои",
        }
    }

    pub const fn topic_ru(self) -> &'static str {
        match self {
            AlertKind::Support => "Поддержка",
            AlertKind::Orders => "Заказы",
            AlertKind::Stars => "Звёзды",
            AlertKind::Refunds => "Возвраты",
            AlertKind::Withdrawals => "Выводы",
            AlertKind::Payments => "Платежи",
            AlertKind::Traffic => "Трафик",
            AlertKind::Nodes => "Ноды",
            AlertKind::Clients => "Клиенты",
            AlertKind::Sales => "Оплаты",
            AlertKind::Security => "Безопасность",
            AlertKind::Sync => "Remnawave",
            AlertKind::Backups => "Резервные копии",
            AlertKind::Bot => "Бот",
            AlertKind::Proxy => "Прокси",
            AlertKind::Captcha => "Капча",
        }
    }

    pub const fn icons(self) -> &'static [&'static str] {
        match self {
            AlertKind::Support => &["💬", "🗣"],
            AlertKind::Orders => &["🛒", "🛍"],
            AlertKind::Stars => &["⭐", "🏆"],
            AlertKind::Refunds => &["💸", "💱"],
            AlertKind::Withdrawals => &["🪙", "💼"],
            AlertKind::Payments => &["⁉", "❗"],
            AlertKind::Traffic => &["📈"],
            AlertKind::Nodes => &["💻", "⚡"],
            AlertKind::Clients => &["🎉", "👀"],
            AlertKind::Sales => &["💰"],
            AlertKind::Security => &["👮‍♂", "🪪"],
            AlertKind::Sync => &["🏁"],
            AlertKind::Backups => &["📁", "🗳"],
            AlertKind::Bot => &["🤖"],
            AlertKind::Proxy => &["✈", "🛃"],
            AlertKind::Captcha => &["✅"],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertRoute {
    pub on: bool,
    #[serde(default)]
    pub topic: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AlertsConfig {
    #[serde(default)]
    pub chat_id: Option<i64>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub forum: bool,
    #[serde(default)]
    pub routes: BTreeMap<AlertKind, AlertRoute>,
}

pub type TopicMap = BTreeMap<String, i64>;

impl AlertsConfig {
    pub fn route(&self, kind: AlertKind) -> AlertRoute {
        self.routes.get(&kind).cloned().unwrap_or(AlertRoute {
            on: true,
            topic: Some(kind.topic_ru().to_string()),
        })
    }

    pub fn topic_for(&self, kind: AlertKind) -> Option<String> {
        if !self.forum {
            return None;
        }
        self.topic_name(kind)
    }

    fn topic_name(&self, kind: AlertKind) -> Option<String> {
        self.route(kind)
            .topic
            .map(|t| clean_topic(&t))
            .filter(|t| !t.is_empty())
    }

    fn uses_topic(&self, name: &str) -> bool {
        AlertKind::ALL
            .into_iter()
            .any(|kind| self.topic_name(kind).as_deref() == Some(name))
    }

    pub fn topic_renames(&self, next: &AlertsConfig) -> Vec<(String, String)> {
        let mut renames: Vec<(String, String)> = Vec::new();
        for kind in AlertKind::ALL {
            let (Some(old), Some(new)) = (self.topic_name(kind), next.topic_name(kind)) else {
                continue;
            };
            if old == new
                || next.uses_topic(&old)
                || self.uses_topic(&new)
                || renames.iter().any(|(from, to)| *from == old || *to == new)
            {
                continue;
            }
            renames.push((old, new));
        }
        renames
    }

    pub fn topic_kind(&self, name: &str, kinds: &[AlertKind]) -> Option<AlertKind> {
        let here = |kind: &AlertKind| self.topic_for(*kind).as_deref() == Some(name);
        kinds
            .iter()
            .copied()
            .find(|kind| self.route(*kind).on && here(kind))
            .or_else(|| AlertKind::ALL.into_iter().find(here))
    }
}

pub fn emoji_key(raw: &str) -> String {
    raw.chars().filter(|c| *c != '\u{fe0f}').collect()
}

pub fn clean_topic(raw: &str) -> String {
    let joined: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(TOPIC_MAX).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn по_умолчанию_всё_включено_и_разложено_по_темам() {
        let mut config = AlertsConfig {
            forum: true,
            ..AlertsConfig::default()
        };
        assert!(config.route(AlertKind::Stars).on);
        assert_eq!(
            config.topic_for(AlertKind::Stars).as_deref(),
            Some("Звёзды")
        );
        config.routes.insert(
            AlertKind::Orders,
            AlertRoute {
                on: true,
                topic: Some("  Деньги   и заказы ".into()),
            },
        );
        assert_eq!(
            config.topic_for(AlertKind::Orders).as_deref(),
            Some("Деньги и заказы")
        );
        config.routes.insert(
            AlertKind::Refunds,
            AlertRoute {
                on: true,
                topic: Some("   ".into()),
            },
        );
        assert_eq!(config.topic_for(AlertKind::Refunds), None);
        config.forum = false;
        assert_eq!(config.topic_for(AlertKind::Stars), None);
    }

    #[test]
    fn ноды_включены_по_умолчанию_и_идут_в_свою_тему() {
        let config = AlertsConfig {
            forum: true,
            ..AlertsConfig::default()
        };
        assert!(config.route(AlertKind::Nodes).on);
        assert_eq!(config.topic_for(AlertKind::Nodes).as_deref(), Some("Ноды"));
        assert_eq!(
            serde_json::to_value(AlertKind::Nodes).unwrap(),
            serde_json::json!("nodes")
        );
        let saved: AlertsConfig = serde_json::from_value(serde_json::json!({
            "chat_id": -100_500,
            "forum": true,
            "routes": {"support": {"on": false, "topic": null}}
        }))
        .unwrap();
        assert!(saved.route(AlertKind::Nodes).on);
        assert!(!saved.route(AlertKind::Support).on);
        for kind in [AlertKind::Clients, AlertKind::Sales] {
            assert!(saved.route(kind).on);
        }
        assert_eq!(
            saved.topic_for(AlertKind::Clients).as_deref(),
            Some("Клиенты")
        );
        assert_eq!(saved.topic_for(AlertKind::Sales).as_deref(), Some("Оплаты"));
        assert_eq!(
            serde_json::to_value(AlertKind::Sales).unwrap(),
            serde_json::json!("sales")
        );
    }

    #[test]
    fn безопасность_входа_включена_по_умолчанию_и_идёт_в_свою_тему() {
        let saved: AlertsConfig = serde_json::from_value(serde_json::json!({
            "chat_id": -100_500,
            "forum": true,
            "routes": {"support": {"on": true, "topic": "Поддержка"}}
        }))
        .unwrap();
        assert!(saved.route(AlertKind::Security).on);
        assert_eq!(
            saved.topic_for(AlertKind::Security).as_deref(),
            Some("Безопасность")
        );
        assert_eq!(
            AlertKind::Security.title_ru(),
            "Безопасность: вход и журнал действий"
        );
        assert_eq!(
            serde_json::to_value(AlertKind::Security).unwrap(),
            serde_json::json!("security")
        );
        assert!(AlertKind::ALL.contains(&AlertKind::Security));
    }

    #[test]
    fn сбои_капчи_включены_по_умолчанию_и_идут_в_свою_тему() {
        let saved: AlertsConfig = serde_json::from_value(serde_json::json!({
            "chat_id": -100_500,
            "forum": true,
            "routes": {"proxy": {"on": false, "topic": "Прокси"}}
        }))
        .unwrap();
        assert!(saved.route(AlertKind::Captcha).on);
        assert_eq!(
            saved.topic_for(AlertKind::Captcha).as_deref(),
            Some("Капча")
        );
        assert_eq!(
            serde_json::to_value(AlertKind::Captcha).unwrap(),
            serde_json::json!("captcha")
        );
        assert!(AlertKind::ALL.contains(&AlertKind::Captcha));
        assert_eq!(AlertKind::Captcha.as_str(), "captcha");
    }

    #[test]
    fn у_каждой_темы_своя_иконка() {
        let first: Vec<&str> = AlertKind::ALL
            .iter()
            .map(|kind| kind.icons().first().copied().unwrap_or_default())
            .collect();
        assert!(first.iter().all(|icon| !icon.is_empty()));
        let unique: std::collections::BTreeSet<&str> = first.iter().copied().collect();
        assert_eq!(unique.len(), first.len());
        assert_eq!(AlertKind::Sales.icons()[0], "💰");
        assert_eq!(emoji_key("⭐️"), emoji_key("⭐"));
        assert_eq!(emoji_key("👮‍♂️"), "👮\u{200d}♂");
    }

    #[test]
    fn иконку_общей_темы_даёт_первый_включённый_вид() {
        let mut config = AlertsConfig {
            forum: true,
            ..AlertsConfig::default()
        };
        for kind in [AlertKind::Orders, AlertKind::Sales] {
            config.routes.insert(
                kind,
                AlertRoute {
                    on: true,
                    topic: Some("Деньги".into()),
                },
            );
        }
        let all = AlertKind::ALL.to_vec();
        assert_eq!(config.topic_kind("Деньги", &all), Some(AlertKind::Orders));
        config.routes.insert(
            AlertKind::Orders,
            AlertRoute {
                on: false,
                topic: Some("Деньги".into()),
            },
        );
        assert_eq!(config.topic_kind("Деньги", &all), Some(AlertKind::Sales));
        assert_eq!(
            config.topic_kind("Резервные копии", &[AlertKind::Support]),
            Some(AlertKind::Backups)
        );
        assert_eq!(config.topic_kind("Чужая тема", &all), None);
        config.forum = false;
        assert_eq!(config.topic_kind("Деньги", &all), None);
    }

    fn with_topics(pairs: &[(AlertKind, Option<&str>)]) -> AlertsConfig {
        let mut config = AlertsConfig {
            forum: true,
            ..AlertsConfig::default()
        };
        for (kind, topic) in pairs {
            config.routes.insert(
                *kind,
                AlertRoute {
                    on: true,
                    topic: topic.map(str::to_string),
                },
            );
        }
        config
    }

    #[test]
    fn переименование_темы_в_настройках_узнаётся() {
        let before = with_topics(&[
            (AlertKind::Sales, Some("Оплаты")),
            (AlertKind::Stars, Some("Деньги")),
            (AlertKind::Refunds, Some("Деньги")),
        ]);
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());

        let after = with_topics(&[
            (AlertKind::Sales, Some("  Продажи ")),
            (AlertKind::Stars, Some("Деньги")),
            (AlertKind::Refunds, Some("Деньги")),
        ]);
        assert_eq!(
            before.topic_renames(&after),
            vec![pair("Оплаты", "Продажи")]
        );

        let one_left = with_topics(&[
            (AlertKind::Sales, Some("Оплаты")),
            (AlertKind::Stars, Some("Звёзды")),
            (AlertKind::Refunds, Some("Деньги")),
        ]);
        assert!(before.topic_renames(&one_left).is_empty());

        let both_moved = with_topics(&[
            (AlertKind::Sales, Some("Оплаты")),
            (AlertKind::Stars, Some("Касса")),
            (AlertKind::Refunds, Some("Касса")),
        ]);
        assert_eq!(
            before.topic_renames(&both_moved),
            vec![pair("Деньги", "Касса")]
        );

        let split = with_topics(&[
            (AlertKind::Sales, Some("Оплаты")),
            (AlertKind::Stars, Some("Звёзды")),
            (AlertKind::Refunds, Some("Возвраты")),
        ]);
        assert_eq!(before.topic_renames(&split), vec![pair("Деньги", "Звёзды")]);

        let merged = with_topics(&[
            (AlertKind::Sales, Some("Деньги")),
            (AlertKind::Stars, Some("Деньги")),
            (AlertKind::Refunds, Some("Деньги")),
        ]);
        assert!(before.topic_renames(&merged).is_empty());

        let swapped = with_topics(&[
            (AlertKind::Sales, Some("Деньги")),
            (AlertKind::Stars, Some("Оплаты")),
            (AlertKind::Refunds, Some("Оплаты")),
        ]);
        assert!(before.topic_renames(&swapped).is_empty());

        let general = with_topics(&[
            (AlertKind::Sales, None),
            (AlertKind::Stars, Some("Деньги")),
            (AlertKind::Refunds, Some("Деньги")),
        ]);
        assert!(before.topic_renames(&general).is_empty());

        let mut off = after.clone();
        off.forum = false;
        assert_eq!(before.topic_renames(&off), vec![pair("Оплаты", "Продажи")]);
    }
}
