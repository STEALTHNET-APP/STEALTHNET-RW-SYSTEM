use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SETTING_KEY: &str = "alerts.telegram";
pub const APART_KEY: &str = "alerts.telegram.apart";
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
    Trials,
    Security,
    Sync,
    Backups,
    Bot,
    Proxy,
    Captcha,
    Domains,
    SupportLate,
    Automations,
    ServerPayments,
    Reports,
    Servers,
    Torrents,
    Antishare,
    Blocks,
    PaymentsDown,
    RevenueLow,
    SupportReplies,
    Prizes,
    Carryover,
}

impl AlertKind {
    pub const ALL: [AlertKind; 31] = [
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
        AlertKind::Trials,
        AlertKind::Security,
        AlertKind::Sync,
        AlertKind::Backups,
        AlertKind::Bot,
        AlertKind::Proxy,
        AlertKind::Captcha,
        AlertKind::Domains,
        AlertKind::SupportLate,
        AlertKind::Automations,
        AlertKind::ServerPayments,
        AlertKind::Reports,
        AlertKind::Servers,
        AlertKind::Torrents,
        AlertKind::Antishare,
        AlertKind::Blocks,
        AlertKind::PaymentsDown,
        AlertKind::RevenueLow,
        AlertKind::SupportReplies,
        AlertKind::Prizes,
        AlertKind::Carryover,
    ];

    pub const fn stored_apart(self) -> bool {
        matches!(
            self,
            AlertKind::Trials
                | AlertKind::Domains
                | AlertKind::SupportLate
                | AlertKind::Automations
                | AlertKind::ServerPayments
                | AlertKind::Reports
                | AlertKind::Servers
                | AlertKind::Torrents
                | AlertKind::Antishare
                | AlertKind::Blocks
                | AlertKind::PaymentsDown
                | AlertKind::RevenueLow
                | AlertKind::SupportReplies
                | AlertKind::Prizes
                | AlertKind::Carryover
        )
    }

    pub const fn on_by_default(self) -> bool {
        !matches!(
            self,
            AlertKind::Trials
                | AlertKind::Domains
                | AlertKind::SupportLate
                | AlertKind::ServerPayments
                | AlertKind::Reports
                | AlertKind::Servers
                | AlertKind::Torrents
                | AlertKind::Antishare
                | AlertKind::Blocks
                | AlertKind::PaymentsDown
                | AlertKind::RevenueLow
                | AlertKind::SupportReplies
                | AlertKind::Prizes
                | AlertKind::Carryover
        )
    }

    pub fn parse(raw: &str) -> Option<AlertKind> {
        AlertKind::ALL.into_iter().find(|kind| kind.as_str() == raw)
    }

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
            AlertKind::Trials => "trials",
            AlertKind::Security => "security",
            AlertKind::Sync => "sync",
            AlertKind::Backups => "backups",
            AlertKind::Bot => "bot",
            AlertKind::Proxy => "proxy",
            AlertKind::Captcha => "captcha",
            AlertKind::Domains => "domains",
            AlertKind::SupportLate => "support_late",
            AlertKind::Automations => "automations",
            AlertKind::ServerPayments => "server_payments",
            AlertKind::Reports => "reports",
            AlertKind::Servers => "servers",
            AlertKind::Torrents => "torrents",
            AlertKind::Antishare => "antishare",
            AlertKind::Blocks => "blocks",
            AlertKind::PaymentsDown => "payments_down",
            AlertKind::RevenueLow => "revenue_low",
            AlertKind::SupportReplies => "support_replies",
            AlertKind::Prizes => "prizes",
            AlertKind::Carryover => "carryover",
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
            AlertKind::Trials => "Пробные периоды",
            AlertKind::Security => "Безопасность: вход и журнал действий",
            AlertKind::Sync => "Перенос в Remnawave и обратно",
            AlertKind::Backups => "Резервные копии: сбои и восстановление",
            AlertKind::Bot => "Сбои вебхука и флуд в боте",
            AlertKind::Proxy => "Исходящий прокси: сбои и восстановление",
            AlertKind::Captcha => "Капча антибота: сбои",
            AlertKind::Domains => "Домены и сертификаты: сроки и ошибки",
            AlertKind::SupportLate => "Обращения без ответа дольше срока",
            AlertKind::Automations => "Автоматизации: уведомления правил",
            AlertKind::ServerPayments => "Оплата серверов и балансы хостеров",
            AlertKind::Reports => "Отчёты по расписанию",
            AlertKind::Servers => "Серверы: связь, нагрузка и атаки",
            AlertKind::Torrents => "Торренты у клиентов",
            AlertKind::Antishare => "Анти-шаринг: новые подозрения",
            AlertKind::Blocks => "Устройства из списка блокировок",
            AlertKind::PaymentsDown => "Платёжка не принимает оплаты",
            AlertKind::RevenueLow => "Выручка ниже обычной",
            AlertKind::SupportReplies => "Ответы поддержки",
            AlertKind::Prizes => "Призы, которые выдаёт администратор",
            AlertKind::Carryover => "Заявки на перенос подписки",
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
            AlertKind::Trials => "Пробные периоды",
            AlertKind::Security => "Безопасность",
            AlertKind::Sync => "Remnawave",
            AlertKind::Backups => "Резервные копии",
            AlertKind::Bot => "Бот",
            AlertKind::Proxy => "Прокси",
            AlertKind::Captcha => "Капча",
            AlertKind::Domains => "Домены",
            AlertKind::SupportLate => "Просроченные обращения",
            AlertKind::Automations => "Автоматизации",
            AlertKind::ServerPayments => "Оплата серверов",
            AlertKind::Reports => "Отчёты",
            AlertKind::Servers => "Серверы",
            AlertKind::Torrents => "Торренты",
            AlertKind::Antishare => "Анти-шаринг",
            AlertKind::Blocks => "Блокировки",
            AlertKind::PaymentsDown => "Сбои платёжек",
            AlertKind::RevenueLow => "Выручка",
            AlertKind::SupportReplies => "Ответы поддержки",
            AlertKind::Prizes => "Призы",
            AlertKind::Carryover => "Перенос подписок",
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
            AlertKind::Trials => &["🎁", "🌟"],
            AlertKind::Security => &["👮‍♂", "🪪"],
            AlertKind::Sync => &["🏁"],
            AlertKind::Backups => &["📁", "🗳"],
            AlertKind::Bot => &["🤖"],
            AlertKind::Proxy => &["✈", "🛃"],
            AlertKind::Captcha => &["✅"],
            AlertKind::Domains => &["🗓", "📝"],
            AlertKind::SupportLate => &["⏰", "‼"],
            AlertKind::Automations => &["📝", "💡"],
            AlertKind::ServerPayments => &["🧮", "📆"],
            AlertKind::Reports => &["📰", "📉"],
            AlertKind::Servers => &["🔭", "🩺"],
            AlertKind::Torrents => &["🏴‍☠", "🔎"],
            AlertKind::Antishare => &["🔎", "👀"],
            AlertKind::Blocks => &["📱", "🪖"],
            AlertKind::PaymentsDown => &["❗", "⁉"],
            AlertKind::RevenueLow => &["📉", "💸"],
            AlertKind::SupportReplies => &["🗣", "💬"],
            AlertKind::Prizes => &["🏆", "🎁"],
            AlertKind::Carryover => &["🧳", "💼"],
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
    #[serde(
        default,
        serialize_with = "kept_routes",
        deserialize_with = "known_routes"
    )]
    pub routes: BTreeMap<AlertKind, AlertRoute>,
    #[serde(skip)]
    pub apart: BTreeMap<AlertKind, AlertRoute>,
}

pub type TopicMap = BTreeMap<String, i64>;

fn kept_routes<S: serde::Serializer>(
    routes: &BTreeMap<AlertKind, AlertRoute>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_map(routes.iter().filter(|(kind, _)| !kind.stored_apart()))
}

fn known_routes<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<AlertKind, AlertRoute>, D::Error> {
    let raw = BTreeMap::<String, serde_json::Value>::deserialize(deserializer)?;
    Ok(known(raw, false))
}

fn known(raw: BTreeMap<String, serde_json::Value>, apart: bool) -> BTreeMap<AlertKind, AlertRoute> {
    raw.into_iter()
        .filter_map(|(name, value)| {
            let kind = AlertKind::parse(&name).filter(|kind| kind.stored_apart() == apart)?;
            let route = serde_json::from_value::<AlertRoute>(value).ok()?;
            Some((kind, route))
        })
        .collect()
}

impl AlertsConfig {
    pub fn route(&self, kind: AlertKind) -> AlertRoute {
        let saved = match kind.stored_apart() {
            true => self.apart.get(&kind),
            false => self.routes.get(&kind),
        };
        saved.cloned().unwrap_or(AlertRoute {
            on: kind.on_by_default(),
            topic: Some(kind.topic_ru().to_string()),
        })
    }

    pub fn set_route(&mut self, kind: AlertKind, route: AlertRoute) {
        match kind.stored_apart() {
            true => self.apart.insert(kind, route),
            false => self.routes.insert(kind, route),
        };
    }

    pub fn read_apart(&mut self, raw: Option<serde_json::Value>) {
        let raw = raw
            .and_then(|value| {
                serde_json::from_value::<BTreeMap<String, serde_json::Value>>(value).ok()
            })
            .unwrap_or_default();
        self.apart = known(raw, true);
    }

    pub fn apart_value(&self) -> Option<serde_json::Value> {
        if self.apart.is_empty() {
            return None;
        }
        let named: BTreeMap<&str, &AlertRoute> = self
            .apart
            .iter()
            .filter(|(kind, _)| kind.stored_apart())
            .map(|(kind, route)| (kind.as_str(), route))
            .collect();
        serde_json::to_value(named).ok()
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
    fn пробные_периоды_выключены_по_умолчанию_и_хранятся_отдельно() {
        let mut config = AlertsConfig {
            forum: true,
            ..AlertsConfig::default()
        };
        assert!(!config.route(AlertKind::Trials).on);
        assert_eq!(
            config.route(AlertKind::Trials).topic.as_deref(),
            Some("Пробные периоды")
        );
        assert_eq!(
            config.topic_for(AlertKind::Trials).as_deref(),
            Some("Пробные периоды")
        );
        assert_eq!(AlertKind::parse("trials"), Some(AlertKind::Trials));
        assert_eq!(AlertKind::parse("будущий"), None);
        assert!(config.apart_value().is_none());
        config.set_route(
            AlertKind::Trials,
            AlertRoute {
                on: true,
                topic: Some("Пробники".into()),
            },
        );
        config.set_route(
            AlertKind::Sales,
            AlertRoute {
                on: false,
                topic: None,
            },
        );
        assert!(config.route(AlertKind::Trials).on);
        assert!(!config.routes.contains_key(&AlertKind::Trials));
        let saved = serde_json::to_value(&config).unwrap();
        assert!(saved["routes"].get("trials").is_none(), "{saved}");
        assert!(saved.get("apart").is_none(), "{saved}");
        assert_eq!(saved["routes"]["sales"]["on"], false);
        let apart = config.apart_value().unwrap();
        assert_eq!(apart["trials"]["topic"], "Пробники");
        let mut back: AlertsConfig = serde_json::from_value(saved).unwrap();
        assert!(!back.route(AlertKind::Trials).on);
        back.read_apart(Some(apart));
        assert_eq!(back, config);
        back.read_apart(Some(serde_json::json!("не карта")));
        assert!(!back.route(AlertKind::Trials).on);
    }

    #[test]
    fn домены_выключены_по_умолчанию_и_хранятся_отдельно() {
        let mut config = AlertsConfig {
            forum: true,
            ..AlertsConfig::default()
        };
        assert!(!config.route(AlertKind::Domains).on);
        assert_eq!(
            config.topic_for(AlertKind::Domains).as_deref(),
            Some("Домены")
        );
        assert_eq!(AlertKind::parse("domains"), Some(AlertKind::Domains));
        config.set_route(
            AlertKind::Domains,
            AlertRoute {
                on: true,
                topic: Some("Сертификаты".into()),
            },
        );
        let saved = serde_json::to_value(&config).unwrap();
        assert!(saved["routes"].get("domains").is_none(), "{saved}");
        let apart = config.apart_value().unwrap();
        assert_eq!(apart["domains"]["topic"], "Сертификаты");
        let mut back: AlertsConfig = serde_json::from_value(saved).unwrap();
        assert!(!back.route(AlertKind::Domains).on);
        back.read_apart(Some(apart));
        assert!(back.route(AlertKind::Domains).on);
        assert!(!back.route(AlertKind::Trials).on);
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum KindBefore {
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

    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    struct ConfigBefore {
        #[serde(default)]
        chat_id: Option<i64>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        forum: bool,
        #[serde(default)]
        routes: BTreeMap<KindBefore, AlertRoute>,
    }

    #[test]
    fn прошлая_версия_читает_настройки_после_включения_пробных_периодов() {
        let mut config = AlertsConfig {
            chat_id: Some(-100_500),
            forum: true,
            ..AlertsConfig::default()
        };
        for kind in AlertKind::ALL {
            config.set_route(
                kind,
                AlertRoute {
                    on: true,
                    topic: Some(format!("Тема {}", kind.as_str())),
                },
            );
        }
        let saved = serde_json::to_value(&config).unwrap();
        let before: ConfigBefore = serde_json::from_value(saved).unwrap();
        assert_eq!(before.chat_id, Some(-100_500));
        let shared = AlertKind::ALL
            .iter()
            .filter(|kind| !kind.stored_apart())
            .count();
        assert_eq!(before.routes.len(), shared);
        assert_eq!(shared, AlertKind::ALL.len() - 15);
        assert_eq!(
            before.routes[&KindBefore::Sales].topic.as_deref(),
            Some("Тема sales")
        );
        let apart = config.apart_value().unwrap();
        assert!(apart.get("trials").is_some());
        assert!(apart.get("support_late").is_some());
        assert!(apart.get("automations").is_some());
        assert!(apart.get("server_payments").is_some());
        assert!(apart.get("antishare").is_some());
        assert!(apart.get("payments_down").is_some());
        assert!(apart.get("revenue_low").is_some());
        assert!(apart.get("support_replies").is_some());
        assert!(apart.get("prizes").is_some());
    }

    #[test]
    fn просрочка_поддержки_выключена_по_умолчанию_и_хранится_отдельно() {
        let mut config = AlertsConfig {
            forum: true,
            ..AlertsConfig::default()
        };
        assert!(!config.route(AlertKind::SupportLate).on);
        assert_eq!(
            config.topic_for(AlertKind::SupportLate).as_deref(),
            Some("Просроченные обращения")
        );
        assert_eq!(
            AlertKind::parse("support_late"),
            Some(AlertKind::SupportLate)
        );
        config.set_route(
            AlertKind::SupportLate,
            AlertRoute {
                on: true,
                topic: Some("Поддержка".into()),
            },
        );
        let saved = serde_json::to_value(&config).unwrap();
        assert!(saved["routes"].get("support_late").is_none(), "{saved}");
        let apart = config.apart_value().unwrap();
        assert_eq!(apart["support_late"]["on"], true);
        let mut back: AlertsConfig = serde_json::from_value(saved).unwrap();
        back.read_apart(Some(apart));
        assert!(back.route(AlertKind::SupportLate).on);
        assert_eq!(
            config.topic_kind("Поддержка", &AlertKind::ALL),
            Some(AlertKind::Support)
        );
        let plain = AlertsConfig {
            forum: true,
            ..AlertsConfig::default()
        };
        let renamed = with_topics(&[(AlertKind::Support, Some("Обращения"))]);
        assert_eq!(
            plain.topic_renames(&renamed),
            vec![("Поддержка".to_string(), "Обращения".to_string())]
        );
    }

    #[test]
    fn оплата_серверов_выключена_по_умолчанию_и_не_мешает_прошлой_версии() {
        let mut config = AlertsConfig {
            chat_id: Some(-100_500),
            forum: true,
            ..AlertsConfig::default()
        };
        assert!(!config.route(AlertKind::ServerPayments).on);
        assert_eq!(
            config.topic_for(AlertKind::ServerPayments).as_deref(),
            Some("Оплата серверов")
        );
        assert_eq!(
            AlertKind::parse("server_payments"),
            Some(AlertKind::ServerPayments)
        );
        config.set_route(
            AlertKind::ServerPayments,
            AlertRoute {
                on: true,
                topic: Some("Деньги на серверы".into()),
            },
        );
        let saved = serde_json::to_value(&config).unwrap();
        assert!(saved["routes"].get("server_payments").is_none(), "{saved}");
        let before: ConfigBefore = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(before.chat_id, Some(-100_500));
        let apart = config.apart_value().unwrap();
        assert_eq!(apart["server_payments"]["topic"], "Деньги на серверы");
        let mut back: AlertsConfig = serde_json::from_value(saved).unwrap();
        assert!(!back.route(AlertKind::ServerPayments).on);
        back.read_apart(Some(apart));
        assert_eq!(back, config);
    }

    #[test]
    fn отчёты_выключены_по_умолчанию_и_хранятся_отдельно() {
        let mut config = AlertsConfig {
            forum: true,
            ..AlertsConfig::default()
        };
        assert!(!config.route(AlertKind::Reports).on);
        assert_eq!(
            config.topic_for(AlertKind::Reports).as_deref(),
            Some("Отчёты")
        );
        assert_eq!(AlertKind::parse("reports"), Some(AlertKind::Reports));
        config.set_route(
            AlertKind::Reports,
            AlertRoute {
                on: true,
                topic: Some("Сводки".into()),
            },
        );
        let saved = serde_json::to_value(&config).unwrap();
        assert!(saved["routes"].get("reports").is_none(), "{saved}");
        let mut back: AlertsConfig = serde_json::from_value(saved).unwrap();
        back.read_apart(config.apart_value());
        assert!(back.route(AlertKind::Reports).on);
        assert_eq!(
            back.topic_for(AlertKind::Reports).as_deref(),
            Some("Сводки")
        );
    }

    #[test]
    fn анти_шаринг_выключен_по_умолчанию_и_хранится_отдельно() {
        let mut config = AlertsConfig {
            forum: true,
            ..AlertsConfig::default()
        };
        assert!(!config.route(AlertKind::Antishare).on);
        assert_eq!(
            config.topic_for(AlertKind::Antishare).as_deref(),
            Some("Анти-шаринг")
        );
        assert_eq!(AlertKind::parse("antishare"), Some(AlertKind::Antishare));
        config.set_route(
            AlertKind::Antishare,
            AlertRoute {
                on: true,
                topic: Some("Безопасность".into()),
            },
        );
        let saved = serde_json::to_value(&config).unwrap();
        assert!(saved["routes"].get("antishare").is_none(), "{saved}");
        let mut back: AlertsConfig = serde_json::from_value(saved).unwrap();
        assert!(!back.route(AlertKind::Antishare).on);
        back.read_apart(config.apart_value());
        assert_eq!(back, config);
        assert_eq!(
            config.topic_kind("Безопасность", &AlertKind::ALL),
            Some(AlertKind::Security)
        );
    }

    #[test]
    fn ответы_поддержки_и_призы_выключены_по_умолчанию_и_хранятся_отдельно() {
        let mut config = AlertsConfig {
            forum: true,
            ..AlertsConfig::default()
        };
        for (kind, name, topic) in [
            (
                AlertKind::SupportReplies,
                "support_replies",
                "Ответы поддержки",
            ),
            (AlertKind::Prizes, "prizes", "Призы"),
            (AlertKind::Carryover, "carryover", "Перенос подписок"),
        ] {
            assert!(!config.route(kind).on);
            assert_eq!(config.topic_for(kind).as_deref(), Some(topic));
            assert_eq!(AlertKind::parse(name), Some(kind));
            config.set_route(
                kind,
                AlertRoute {
                    on: true,
                    topic: Some("Менеджерам".into()),
                },
            );
            let saved = serde_json::to_value(&config).unwrap();
            assert!(saved["routes"].get(name).is_none(), "{saved}");
            assert_eq!(config.apart_value().unwrap()[name]["on"], true);
        }
    }

    #[test]
    fn неизвестный_вид_в_настройках_не_ломает_уведомления() {
        let saved: AlertsConfig = serde_json::from_value(serde_json::json!({
            "chat_id": -100_500,
            "forum": true,
            "routes": {
                "support": {"on": false, "topic": null},
                "будущий_вид": {"on": true, "topic": "Новое"},
                "trials": {"on": true, "topic": "Пробные"},
                "sales": "не маршрут"
            }
        }))
        .unwrap();
        assert!(!saved.route(AlertKind::Support).on);
        assert!(saved.route(AlertKind::Sales).on);
        assert!(!saved.route(AlertKind::Trials).on);
        assert_eq!(saved.routes.len(), 1);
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
