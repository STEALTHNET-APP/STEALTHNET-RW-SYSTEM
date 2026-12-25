use super::bot::{ScreenFailure, describe, invalid};
use super::cabinet::Place;
use super::{ExtModulesOps, store};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sn_domain::client::Locale;
use sn_domain::ids::ClientId;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::OnceCell;

pub const STATUS_KIND: &str = "cabinet_status";
pub const LABEL_MAX: usize = 32;
pub const STATUS_MAX: usize = 24;
pub const PROGRESS_MAX: u64 = 1_000_000;
const TIMEOUT: Duration = Duration::from_millis(1500);
const KEEP: Duration = Duration::from_secs(60);
const KEEP_FAILURE: Duration = Duration::from_secs(30);
const LOG_EVERY: Duration = Duration::from_secs(600);
const ASK_WINDOW: Duration = Duration::from_secs(60);
const ASKS_MAX: u32 = 30;
const CARDS_MAX: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Progress {
    pub value: u64,
    pub max: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModuleCard {
    pub visible: bool,
    pub label: Option<String>,
    pub status: Option<String>,
    pub progress: Option<Progress>,
}

impl ModuleCard {
    pub const PLAIN: ModuleCard = ModuleCard {
        visible: true,
        label: None,
        status: None,
        progress: None,
    };
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Key {
    pub client: ClientId,
    pub module: String,
    pub locale: Locale,
    pub place: Place,
}

type Answer = Option<ModuleCard>;
type Cell = Arc<OnceCell<Answer>>;

struct Slot {
    at: Instant,
    cell: Cell,
}

impl Slot {
    fn fresh(&self, now: Instant) -> bool {
        let keep = match self.cell.get() {
            Some(None) => KEEP_FAILURE,
            _ => KEEP,
        };
        now.saturating_duration_since(self.at) < keep
    }
}

struct Written {
    at: Instant,
    skipped: u64,
}

#[derive(Default)]
struct Shelf {
    slots: HashMap<Key, Slot>,
    asked: HashMap<ClientId, (Instant, u32)>,
    written: HashMap<String, Written>,
}

#[derive(Default)]
pub struct StatusShelf(Mutex<Shelf>);

impl StatusShelf {
    fn lock(&self) -> MutexGuard<'_, Shelf> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn known(&self, key: &Key, now: Instant) -> Answer {
        self.lock()
            .slots
            .get(key)
            .filter(|slot| slot.fresh(now))
            .and_then(|slot| slot.cell.get().cloned())
            .map(|answer| answer.unwrap_or(ModuleCard::PLAIN))
    }

    fn cell(&self, key: &Key, now: Instant) -> Option<Cell> {
        let mut shelf = self.lock();
        if let Some(slot) = shelf.slots.get(key).filter(|slot| slot.fresh(now)) {
            return Some(slot.cell.clone());
        }
        if shelf.asked.len() >= CARDS_MAX {
            shelf
                .asked
                .retain(|_, (since, _)| now.saturating_duration_since(*since) < ASK_WINDOW);
        }
        if shelf.asked.len() >= CARDS_MAX && !shelf.asked.contains_key(&key.client) {
            return None;
        }
        let (since, asks) = shelf.asked.entry(key.client).or_insert((now, 0));
        if now.saturating_duration_since(*since) >= ASK_WINDOW {
            *since = now;
            *asks = 0;
        }
        if *asks >= ASKS_MAX {
            return None;
        }
        *asks += 1;
        if shelf.slots.len() >= CARDS_MAX && !shelf.slots.contains_key(key) {
            shelf.slots.retain(|_, slot| slot.fresh(now));
        }
        if shelf.slots.len() >= CARDS_MAX && !shelf.slots.contains_key(key) {
            return None;
        }
        let cell = Cell::default();
        shelf.slots.insert(
            key.clone(),
            Slot {
                at: now,
                cell: cell.clone(),
            },
        );
        Some(cell)
    }

    fn forget(&self, client: ClientId, module: &str) {
        self.lock()
            .slots
            .retain(|key, _| key.client != client || key.module != module);
    }

    fn due(&self, module: &str, now: Instant) -> Option<u64> {
        let mut shelf = self.lock();
        match shelf.written.get_mut(module) {
            Some(line) if now.saturating_duration_since(line.at) < LOG_EVERY => {
                line.skipped += 1;
                None
            }
            Some(line) => {
                line.at = now;
                Some(std::mem::take(&mut line.skipped))
            }
            None => {
                shelf.written.insert(
                    module.to_string(),
                    Written {
                        at: now,
                        skipped: 0,
                    },
                );
                Some(0)
            }
        }
    }
}

fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'
                ..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'
        )
}

fn line(body: &Map<String, Value>, key: &str, max: usize) -> Result<Option<String>, ScreenFailure> {
    let raw = match body.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(raw)) => raw.trim(),
        Some(_) => return Err(invalid(format!("{key}: ждали строку"))),
    };
    if raw.chars().count() > max {
        return Err(invalid(format!("{key}: длиннее {max} символов")));
    }
    if raw.chars().any(|c| hidden(c) || matches!(c, '<' | '>')) || raw.contains("://") {
        return Err(invalid(format!(
            "{key}: только текст в одну строку, без разметки и ссылок"
        )));
    }
    Ok((!raw.is_empty()).then(|| raw.to_string()))
}

fn progress(body: &Map<String, Value>) -> Result<Option<Progress>, ScreenFailure> {
    let raw = match body.get("progress") {
        None | Some(Value::Null) => return Ok(None),
        Some(raw) => raw,
    };
    let number = |key: &str| raw.get(key).and_then(Value::as_u64);
    match (number("value"), number("max")) {
        (Some(value), Some(max)) if value <= max && (1..=PROGRESS_MAX).contains(&max) => {
            Ok(Some(Progress { value, max }))
        }
        _ => Err(invalid(
            "progress: ждали целые value и max, где 0 ≤ value ≤ max",
        )),
    }
}

fn parse_card(body: &[u8]) -> Result<ModuleCard, ScreenFailure> {
    let Ok(Value::Object(body)) = serde_json::from_slice::<Value>(body) else {
        return Err(invalid("модуль ответил не тем: ждали объект JSON"));
    };
    let visible = match body.get("visible") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(visible)) => *visible,
        Some(_) => return Err(invalid("visible: ждали true или false")),
    };
    Ok(ModuleCard {
        visible,
        label: line(&body, "label", LABEL_MAX)?,
        status: line(&body, "status", STATUS_MAX)?,
        progress: progress(&body)?,
    })
}

impl ExtModulesOps<'_> {
    pub fn known_status(
        &self,
        module: &str,
        client: ClientId,
        locale: Locale,
        place: Place,
    ) -> Option<ModuleCard> {
        let key = Key {
            client,
            module: module.to_string(),
            locale,
            place,
        };
        self.services.status_shelf().known(&key, Instant::now())
    }

    pub(super) fn forget_status(&self, client: ClientId, module: &str) {
        self.services.status_shelf().forget(client, module);
    }

    pub async fn cabinet_status(
        &self,
        module: &str,
        client: ClientId,
        locale: Locale,
        place: Place,
    ) -> Result<ModuleCard, ScreenFailure> {
        let unreachable =
            |err: crate::error::ServiceError| ScreenFailure::Unreachable(err.to_string());
        let row = {
            let mut conn = self
                .services
                .store()
                .conn()
                .await
                .map_err(|e| unreachable(e.into()))?;
            store::get(&mut conn, module).await.map_err(unreachable)?
        };
        let asks = row
            .filter(|row| row.enabled && row.managed && row.manifest.run.is_some())
            .and_then(|row| row.manifest.cabinet)
            .ok_or(ScreenFailure::Missing)?
            .status_path
            .is_some();
        if !asks {
            return Ok(ModuleCard::PLAIN);
        }
        let key = Key {
            client,
            module: module.to_string(),
            locale,
            place,
        };
        let Some(cell) = self.services.status_shelf().cell(&key, Instant::now()) else {
            return Ok(ModuleCard::PLAIN);
        };
        let answer = cell
            .get_or_init(|| async {
                match self.ask_status(&key).await {
                    Ok(card) => Some(card),
                    Err(failure) => {
                        if let Some(skipped) =
                            self.services.status_shelf().due(module, Instant::now())
                        {
                            tracing::warn!(module, why = %describe(&failure), skipped, "модуль не прислал статус кнопки, клиенты видят обычную");
                        }
                        None
                    }
                }
            })
            .await;
        Ok(answer.clone().unwrap_or(ModuleCard::PLAIN))
    }

    async fn ask_status(&self, key: &Key) -> Result<ModuleCard, ScreenFailure> {
        let data = json!({
            "client_id": key.client,
            "locale": key.locale,
            "place": key.place,
        });
        let body = self
            .ask_module(&key.module, STATUS_KIND, "sta", data, TIMEOUT, |manifest| {
                manifest.cabinet.as_ref()?.status_path.as_deref()
            })
            .await?;
        parse_card(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(value: Value) -> Result<ModuleCard, ScreenFailure> {
        parse_card(value.to_string().as_bytes())
    }

    fn why(value: Value) -> String {
        match card(value) {
            Err(ScreenFailure::Invalid(why)) => why,
            other => panic!("ждали отказ, а вышло {other:?}"),
        }
    }

    fn key(client: i64, module: &str, locale: Locale) -> Key {
        Key {
            client: ClientId(client),
            module: module.into(),
            locale,
            place: Place::Miniapp,
        }
    }

    fn full() -> ModuleCard {
        ModuleCard {
            visible: true,
            label: Some("Задания".into()),
            status: Some("Есть приз".into()),
            progress: Some(Progress { value: 3, max: 5 }),
        }
    }

    #[test]
    fn ответ_модуля_разбирается_и_все_поля_необязательны() {
        assert_eq!(card(json!({})).unwrap(), ModuleCard::PLAIN);
        assert_eq!(
            card(json!({ "visible": null, "label": null, "status": "  ", "progress": null }))
                .unwrap(),
            ModuleCard::PLAIN
        );
        assert_eq!(
            card(json!({
                "visible": true,
                "label": " Задания ",
                "status": "Есть приз",
                "progress": { "value": 3, "max": 5 },
                "icon": "skull"
            }))
            .unwrap(),
            full()
        );
        let only = card(json!({ "progress": { "value": 0, "max": 5 } })).unwrap();
        assert_eq!(only.progress, Some(Progress { value: 0, max: 5 }));
        assert!(only.visible && only.status.is_none());
        assert!(!card(json!({ "visible": false })).unwrap().visible);
        assert!(card(json!({ "label": "я".repeat(32), "status": "я".repeat(24) })).is_ok());
    }

    #[test]
    fn мусор_разметка_и_лишняя_длина_не_проходят() {
        assert_eq!(
            why(json!({ "label": "я".repeat(33) })),
            "label: длиннее 32 символов"
        );
        assert_eq!(
            why(json!({ "status": "я".repeat(25) })),
            "status: длиннее 24 символов"
        );
        for text in [
            "<b>3 из 5</b>",
            "https://example.com",
            "3\nиз 5",
            "3\u{202e}5",
            "a\u{200b}b",
        ] {
            assert_eq!(
                why(json!({ "status": text })),
                "status: только текст в одну строку, без разметки и ссылок",
                "{text}"
            );
        }
        assert_eq!(why(json!({ "status": 3 })), "status: ждали строку");
        assert_eq!(
            why(json!({ "visible": "no" })),
            "visible: ждали true или false"
        );
        for raw in [
            json!(3),
            json!({ "value": 3 }),
            json!({ "value": 6, "max": 5 }),
            json!({ "value": -1, "max": 5 }),
            json!({ "value": 1.5, "max": 5 }),
            json!({ "value": 0, "max": 0 }),
            json!({ "value": 1, "max": 1_000_001 }),
        ] {
            assert!(why(json!({ "progress": raw })).starts_with("progress:"));
        }
        for body in [&b"not json"[..], b"[]", b"\"3\"", b""] {
            assert!(matches!(parse_card(body), Err(ScreenFailure::Invalid(_))));
        }
    }

    #[test]
    fn ответ_помнится_минуту_а_сбой_полминуты() {
        let shelf = StatusShelf::default();
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let good = key(1, "game", Locale::Ru);
        let bad = key(1, "shop", Locale::Ru);
        assert_eq!(shelf.known(&good, start), None);
        shelf.cell(&good, start).unwrap().set(Some(full())).unwrap();
        shelf.cell(&bad, start).unwrap().set(None).unwrap();
        assert_eq!(shelf.known(&good, at(59)), Some(full()));
        assert_eq!(shelf.known(&good, at(60)), None);
        assert_eq!(shelf.known(&bad, at(29)), Some(ModuleCard::PLAIN));
        assert_eq!(shelf.known(&bad, at(30)), None);
        assert!(shelf.cell(&good, at(59)).unwrap().get().is_some());
        assert!(shelf.cell(&good, at(60)).unwrap().get().is_none());
    }

    #[test]
    fn чужой_статус_и_чужой_язык_не_подходят_а_сброс_касается_одного_клиента() {
        let shelf = StatusShelf::default();
        let now = Instant::now();
        let mine = key(1, "game", Locale::Ru);
        let english = key(1, "game", Locale::En);
        let other = key(2, "game", Locale::Ru);
        for each in [&mine, &english] {
            shelf.cell(each, now).unwrap().set(Some(full())).unwrap();
        }
        assert_eq!(shelf.known(&other, now), None);
        shelf.cell(&other, now).unwrap().set(Some(full())).unwrap();
        let late = key(1, "shop", Locale::Ru);
        let asking = shelf.cell(&late, now).unwrap();
        shelf.forget(ClientId(1), "game");
        shelf.forget(ClientId(1), "shop");
        asking.set(Some(full())).unwrap();
        for gone in [&mine, &english, &late] {
            assert_eq!(shelf.known(gone, now), None);
        }
        assert_eq!(shelf.known(&other, now), Some(full()));
    }

    #[test]
    fn число_запросов_и_память_ограничены() {
        let shelf = StatusShelf::default();
        let now = Instant::now();
        for n in 0..ASKS_MAX {
            assert!(
                shelf
                    .cell(&key(1, &format!("m{n}"), Locale::Ru), now)
                    .is_some()
            );
        }
        let more = key(1, "more", Locale::Ru);
        assert!(shelf.cell(&more, now).is_none());
        assert!(shelf.cell(&key(1, "m0", Locale::Ru), now).is_some());
        assert!(shelf.cell(&key(2, "more", Locale::Ru), now).is_some());
        assert!(shelf.cell(&more, now + ASK_WINDOW).is_some());

        let shelf = StatusShelf::default();
        for n in 0..CARDS_MAX {
            let id = i64::try_from(n).unwrap();
            assert!(shelf.cell(&key(id, "game", Locale::Ru), now).is_some());
        }
        let extra = key(-1, "game", Locale::Ru);
        assert!(shelf.cell(&extra, now).is_none());
        assert!(shelf.cell(&extra, now + KEEP).is_some());
        assert_eq!(shelf.lock().slots.len(), 1);
    }

    #[test]
    fn сбой_модуля_пишется_в_журнал_раз_в_десять_минут() {
        let shelf = StatusShelf::default();
        let now = Instant::now();
        assert_eq!(shelf.due("game", now), Some(0));
        assert_eq!(shelf.due("game", now), None);
        assert_eq!(shelf.due("game", now + Duration::from_secs(599)), None);
        assert_eq!(shelf.due("shop", now), Some(0));
        assert_eq!(shelf.due("game", now + LOG_EVERY), Some(2));
    }
}
