use crate::client::Locale;
use crate::connect::{ConnectApp, ConnectApps, LinkButton, Platform, app_scheme};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PICKS_MAX: usize = 3;
pub const KEY_MAX: usize = 128;
pub const PHONES: [Platform; 2] = [Platform::Ios, Platform::Android];
pub const OTHERS: [Platform; 5] = [
    Platform::Windows,
    Platform::Macos,
    Platform::Linux,
    Platform::AndroidTv,
    Platform::AppleTv,
];

pub type Picks = BTreeMap<Platform, Vec<String>>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotConnect {
    #[serde(default)]
    pub on: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub menu: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub other_device: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apps: Option<Picks>,
}

impl BotConnect {
    pub fn is_default(&self) -> bool {
        *self == BotConnect::default()
    }

    pub fn clean(&self, apps: &ConnectApps) -> Result<BotConnect, String> {
        let Some(picks) = &self.apps else {
            return Ok(self.clone());
        };
        let mut out = Picks::new();
        for (platform, ids) in picks {
            let known: Vec<String> = apps
                .on(*platform)
                .iter()
                .filter(|app| app.enabled && ids.contains(&app.id))
                .map(|app| app.id.clone())
                .collect();
            if known.len() > PICKS_MAX {
                return Err(format!(
                    "{}: в боте можно показать не больше {PICKS_MAX} приложений",
                    platform.title()
                ));
            }
            if !known.is_empty() {
                out.insert(*platform, known);
            }
        }
        Ok(BotConnect {
            on: self.on,
            menu: self.menu,
            other_device: self.other_device,
            apps: Some(out).filter(|picks| !picks.is_empty()),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Auto<'a> {
    pub platform: Platform,
    pub app: &'a ConnectApp,
    pub link: &'a str,
}

impl Auto<'_> {
    pub fn launches(&self) -> bool {
        app_scheme(self.link).is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Download<'a> {
    pub platform: Platform,
    pub app: &'a ConnectApp,
    pub button: &'a LinkButton,
    pub several: bool,
}

impl Download<'_> {
    pub fn name(&self, locale: Locale) -> String {
        if self.several {
            format!("{}, {}", self.app.name, self.button.label.get(locale))
        } else {
            self.app.name.clone()
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Plan<'a> {
    apps: &'a ConnectApps,
    picks: Option<&'a Picks>,
}

impl<'a> Plan<'a> {
    pub fn new(apps: &'a ConnectApps, settings: &'a BotConnect) -> Plan<'a> {
        Plan {
            apps,
            picks: settings.apps.as_ref(),
        }
    }

    pub fn chosen(&self, platform: Platform) -> Vec<&'a ConnectApp> {
        let enabled = || self.apps.on(platform).iter().filter(|app| app.enabled);
        let Some(picks) = self.picks else {
            return enabled().take(1).collect();
        };
        let Some(ids) = picks.get(&platform) else {
            return Vec::new();
        };
        let picked: Vec<&ConnectApp> = enabled()
            .filter(|app| ids.contains(&app.id))
            .take(PICKS_MAX)
            .collect();
        if picked.is_empty() {
            enabled().take(1).collect()
        } else {
            picked
        }
    }

    pub fn autos(&self, platforms: &[Platform]) -> Vec<Auto<'a>> {
        let mut out: Vec<Auto<'a>> = Vec::new();
        for platform in platforms {
            for app in self.chosen(*platform) {
                let known = out
                    .iter()
                    .any(|auto| auto.app.id == app.id && auto.app.name == app.name);
                if let Some(link) = app.add_link()
                    && !known
                {
                    out.push(Auto {
                        platform: *platform,
                        app,
                        link,
                    });
                }
            }
        }
        out
    }

    pub fn downloads(&self, platform: Platform) -> Vec<Download<'a>> {
        self.chosen(platform)
            .into_iter()
            .flat_map(|app| {
                let buttons = app.install_buttons();
                buttons.iter().map(move |button| Download {
                    platform,
                    app,
                    button,
                    several: buttons.len() > 1,
                })
            })
            .collect()
    }

    pub fn has_others(&self) -> bool {
        !self.autos(&OTHERS).is_empty()
            || OTHERS
                .iter()
                .any(|platform| !self.downloads(*platform).is_empty())
    }
}

pub fn launch_fragment(key: &str, app: &str, platform: Platform) -> String {
    format!("k={key}&a={app}&p={}", platform.code())
}

pub fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= KEY_MAX
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub fn key_of(raw: &str) -> Option<&str> {
    let raw = raw.trim();
    let key = if raw.contains("://") {
        crate::settings::short_from_url(raw)?
    } else {
        raw
    };
    valid_key(key).then_some(key)
}

pub fn old_link(path: &str, query: Option<&str>) -> Option<String> {
    if path.trim_end_matches('/') != "/connect" {
        return None;
    }
    let query = query?;
    query
        .split('&')
        .any(|part| part.strip_prefix("key=").is_some_and(|key| !key.is_empty()))
        .then(|| format!("/open-app#{query}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connect::{Step, Text};

    fn app(id: &str, name: &str, link: Option<&str>, stores: &[&str]) -> ConnectApp {
        ConnectApp {
            id: id.into(),
            name: name.into(),
            icon: None,
            enabled: true,
            featured: false,
            steps: vec![
                Step::Install {
                    text: Text::default(),
                    buttons: stores
                        .iter()
                        .map(|label| LinkButton {
                            label: Text::new(label, ""),
                            url: "https://example.com/app".into(),
                        })
                        .collect(),
                },
                Step::Add {
                    text: Text::default(),
                    link: link.map(str::to_string),
                },
                Step::Connect {
                    text: Text::default(),
                    buttons: Vec::new(),
                },
            ],
        }
    }

    fn list(raw: Vec<(Platform, Vec<ConnectApp>)>) -> ConnectApps {
        ConnectApps(raw.into_iter().collect())
    }

    fn names<'a>(autos: &[Auto<'a>]) -> Vec<&'a str> {
        autos.iter().map(|auto| auto.app.name.as_str()).collect()
    }

    #[test]
    fn одно_приложение_на_двух_платформах_даёт_одну_кнопку() {
        let apps = ConnectApps::standard();
        let settings = BotConnect::default();
        let plan = Plan::new(&apps, &settings);
        let autos = plan.autos(&PHONES);
        assert_eq!(names(&autos), vec!["Happ"]);
        assert!(autos[0].launches());
        assert_eq!(plan.downloads(Platform::Ios).len(), 1);
        assert_eq!(
            plan.downloads(Platform::Ios)[0].name(Locale::Ru),
            "Happ".to_string()
        );
        assert_eq!(names(&plan.autos(&OTHERS)), vec!["Hiddify"]);
        assert!(plan.has_others());
    }

    #[test]
    fn разные_приложения_и_магазины_видны_по_отдельности() {
        let apps = list(vec![
            (
                Platform::Ios,
                vec![
                    app(
                        "incy",
                        "INCY",
                        Some("incy://add/{url}"),
                        &["App Store", "App Store (Global)"],
                    ),
                    app("happ", "Happ", Some("happ://add/{url}"), &["App Store"]),
                ],
            ),
            (
                Platform::Android,
                vec![app(
                    "happ",
                    "Happ",
                    Some("happ://add/{url}"),
                    &["Google Play"],
                )],
            ),
        ]);
        let settings = BotConnect::default();
        let plan = Plan::new(&apps, &settings);
        assert_eq!(names(&plan.autos(&PHONES)), vec!["INCY", "Happ"]);
        let stores: Vec<String> = plan
            .downloads(Platform::Ios)
            .iter()
            .map(|d| d.name(Locale::En))
            .collect();
        assert_eq!(stores, vec!["INCY, App Store", "INCY, App Store (Global)"]);
        assert!(!plan.has_others());
    }

    #[test]
    fn выключенное_пропускается_а_без_ссылки_остаётся_только_скачивание() {
        let mut off = app("off", "Off", Some("off://{url}"), &["Store"]);
        off.enabled = false;
        let apps = list(vec![(
            Platform::Ios,
            vec![off, app("plain", "Plain", None, &["Store"])],
        )]);
        let settings = BotConnect::default();
        let plan = Plan::new(&apps, &settings);
        assert!(plan.autos(&PHONES).is_empty());
        assert_eq!(plan.downloads(Platform::Ios)[0].app.name, "Plain");
        assert!(plan.downloads(Platform::Android).is_empty());
    }

    #[test]
    fn отмеченные_приложения_заменяют_первые() {
        let apps = list(vec![
            (
                Platform::Ios,
                vec![
                    app("a", "A", Some("aa://{url}"), &["Store"]),
                    app("b", "B", Some("bb://{url}"), &["Store"]),
                ],
            ),
            (
                Platform::Android,
                vec![app("c", "C", Some("cc://{url}"), &["Store"])],
            ),
        ]);
        let settings = BotConnect {
            on: true,
            apps: Some(Picks::from([(
                Platform::Ios,
                vec!["b".into(), "gone".into()],
            )])),
            ..BotConnect::default()
        };
        let plan = Plan::new(&apps, &settings);
        assert_eq!(names(&plan.autos(&PHONES)), vec!["B"]);
        assert!(plan.downloads(Platform::Android).is_empty());
        let clean = settings.clean(&apps).unwrap();
        assert_eq!(clean.apps.unwrap()[&Platform::Ios], vec!["b".to_string()]);
        let gone = BotConnect {
            on: true,
            apps: Some(Picks::from([(Platform::Ios, vec!["gone".into()])])),
            ..BotConnect::default()
        };
        assert_eq!(names(&Plan::new(&apps, &gone).autos(&PHONES)), vec!["A"]);
        assert_eq!(gone.clean(&apps).unwrap().apps, None);
    }

    #[test]
    fn кнопка_в_меню_по_умолчанию_выключена_и_не_пишется_в_настройку() {
        let old: BotConnect = serde_json::from_value(serde_json::json!({ "on": true })).unwrap();
        assert!(!old.menu);
        assert_eq!(
            serde_json::to_value(&old).unwrap(),
            serde_json::json!({ "on": true })
        );
        let on = BotConnect {
            menu: true,
            ..old.clone()
        };
        assert!(!on.is_default());
        assert_eq!(
            serde_json::to_value(&on).unwrap(),
            serde_json::json!({ "on": true, "menu": true })
        );
        let apps = list(vec![]);
        assert!(on.clean(&apps).unwrap().menu);
        let picked = BotConnect {
            apps: Some(Picks::new()),
            ..on
        };
        assert!(picked.clean(&apps).unwrap().menu);
    }

    #[test]
    fn кнопка_другого_устройства_по_умолчанию_выключена_и_не_пишется_в_настройку() {
        let old: BotConnect = serde_json::from_value(serde_json::json!({ "on": true })).unwrap();
        assert!(!old.other_device);
        let on = BotConnect {
            other_device: true,
            apps: Some(Picks::new()),
            ..BotConnect::default()
        };
        assert!(!on.is_default());
        let clean = on.clean(&list(vec![])).unwrap();
        assert!(clean.other_device);
        assert_eq!(
            serde_json::to_value(&clean).unwrap(),
            serde_json::json!({ "on": false, "other_device": true })
        );
    }

    #[test]
    fn больше_трёх_приложений_платформы_не_сохраняется() {
        let ids = ["a", "b", "c", "d"];
        let apps = list(vec![(
            Platform::Ios,
            ids.iter()
                .map(|id| app(id, id, Some("xx://{url}"), &[]))
                .collect(),
        )]);
        let settings = BotConnect {
            on: true,
            apps: Some(Picks::from([(
                Platform::Ios,
                ids.iter().map(|id| id.to_string()).collect(),
            )])),
            ..BotConnect::default()
        };
        assert!(settings.clean(&apps).unwrap_err().contains("не больше 3"));
    }

    #[test]
    fn ключ_берётся_из_кода_и_из_прежней_ссылки() {
        assert_eq!(key_of(" AbC_12-3 "), Some("AbC_12-3"));
        assert_eq!(key_of("https://sub.example.com/AbC123"), Some("AbC123"));
        assert_eq!(
            key_of("https://sub.example.com/api/sub/AbC123/?x=1#y"),
            Some("AbC123")
        );
        assert_eq!(key_of("https://evil.example/AbC123"), Some("AbC123"));
        for raw in [
            "",
            "https://sub.example.com",
            "https://sub.example.com/",
            "a b",
            "a/b",
            "javascript:alert(1)",
            "%D0%B0",
        ] {
            assert_eq!(key_of(raw), None, "{raw}");
        }
        assert_eq!(key_of(&"a".repeat(KEY_MAX + 1)), None);
    }

    #[test]
    fn прежний_адрес_узнаётся_только_с_ключом() {
        let query = "key=https%3A%2F%2Fsub.example.com%2FAbC&client=happ&lang=ru";
        let wanted = Some(format!("/open-app#{query}"));
        assert_eq!(old_link("/connect", Some(query)), wanted);
        assert_eq!(old_link("/connect/", Some(query)), wanted);
        assert_eq!(old_link("/connect", None), None);
        assert_eq!(old_link("/connect", Some("client=happ")), None);
        assert_eq!(old_link("/connect", Some("key=&client=happ")), None);
        assert_eq!(old_link("/connect", Some("monkey=1")), None);
        assert_eq!(old_link("/connect/how", Some(query)), None);
        assert_eq!(old_link("/connected", Some(query)), None);
    }

    #[test]
    fn по_умолчанию_выключено() {
        assert!(BotConnect::default().is_default());
        assert!(!BotConnect::default().on);
        let old: BotConnect = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(old.is_default());
    }
}
