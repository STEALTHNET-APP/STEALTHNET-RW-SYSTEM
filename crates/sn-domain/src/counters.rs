use serde::{Deserialize, Serialize};

pub const METRIKA_MAX: usize = 12;
pub const GOOGLE_MIN: usize = 4;
pub const GOOGLE_MAX: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CountersIssue {
    #[error("Номер счётчика Метрики — только цифры, например 12345678")]
    Metrika,
    #[error("Идентификатор Google Analytics 4 начинается с G-, например G-ABCD12345")]
    Google,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Service {
    Metrika,
    Google,
}

impl Service {
    pub const ALL: [Service; 2] = [Service::Metrika, Service::Google];

    fn accepts(self, id: &str) -> bool {
        match self {
            Service::Metrika => {
                (1..=METRIKA_MAX).contains(&id.len())
                    && !id.starts_with('0')
                    && id.bytes().all(|b| b.is_ascii_digit())
            }
            Service::Google => id.strip_prefix("G-").is_some_and(|tail| {
                (GOOGLE_MIN..=GOOGLE_MAX).contains(&tail.len())
                    && tail
                        .bytes()
                        .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Landing,
    Cabinet,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counter {
    #[serde(default)]
    pub id: String,
    #[serde(default = "yes")]
    pub landing: bool,
    #[serde(default = "yes")]
    pub cabinet: bool,
}

impl Default for Counter {
    fn default() -> Self {
        Counter {
            id: String::new(),
            landing: true,
            cabinet: true,
        }
    }
}

impl Counter {
    fn shown_in(&self, place: Place) -> bool {
        match place {
            Place::Landing => self.landing,
            Place::Cabinet => self.cabinet,
        }
    }

    fn checked(self, service: Service, issue: CountersIssue) -> Result<Counter, CountersIssue> {
        let id = match service {
            Service::Metrika => self.id.trim().to_string(),
            Service::Google => self.id.trim().to_ascii_uppercase(),
        };
        if id.is_empty() {
            return Ok(Counter::default());
        }
        if !service.accepts(&id) {
            return Err(issue);
        }
        Ok(Counter { id, ..self })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counters {
    #[serde(default)]
    pub metrika: Counter,
    #[serde(default)]
    pub google: Counter,
    #[serde(default)]
    pub ask_consent: bool,
}

impl Counters {
    pub fn checked(self) -> Result<Counters, CountersIssue> {
        Ok(Counters {
            metrika: self
                .metrika
                .checked(Service::Metrika, CountersIssue::Metrika)?,
            google: self
                .google
                .checked(Service::Google, CountersIssue::Google)?,
            ask_consent: self.ask_consent,
        })
    }

    fn of(&self, service: Service) -> &Counter {
        match service {
            Service::Metrika => &self.metrika,
            Service::Google => &self.google,
        }
    }

    pub fn id(&self, service: Service) -> Option<&str> {
        let counter = self.of(service);
        ((counter.landing || counter.cabinet) && service.accepts(&counter.id))
            .then_some(counter.id.as_str())
    }

    pub fn active(&self) -> bool {
        Service::ALL.iter().any(|one| self.id(*one).is_some())
    }

    pub fn in_place(&self, place: Place) -> Vec<Service> {
        Service::ALL
            .into_iter()
            .filter(|one| self.id(*one).is_some() && self.of(*one).shown_in(place))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(metrika: &str, google: &str) -> Counters {
        Counters {
            metrika: Counter {
                id: metrika.to_string(),
                ..Counter::default()
            },
            google: Counter {
                id: google.to_string(),
                ..Counter::default()
            },
            ask_consent: false,
        }
    }

    #[test]
    fn по_умолчанию_счётчики_выключены() {
        let counters = Counters::default();
        assert!(!counters.active());
        assert!(!counters.ask_consent);
        assert!(counters.in_place(Place::Landing).is_empty());
        assert!(counters.in_place(Place::Cabinet).is_empty());
        assert_eq!(
            serde_json::from_str::<Counters>("{}").unwrap(),
            Counters::default()
        );
    }

    #[test]
    fn номера_приводятся_к_одному_виду() {
        let counters = with(" 98765432 ", " g-example123\n").checked().unwrap();
        assert_eq!(counters.id(Service::Metrika), Some("98765432"));
        assert_eq!(counters.id(Service::Google), Some("G-EXAMPLE123"));
        for id in ["1", "123456789012"] {
            assert!(with(id, "").checked().is_ok(), "{id}");
        }
        for id in ["G-ABCD", "G-ABCDEFGHIJ1234567890"] {
            assert!(with("", id).checked().is_ok(), "{id}");
        }
    }

    #[test]
    fn вместо_номера_нельзя_вставить_код_или_адрес() {
        for id in [
            "0",
            "012345",
            "1234567890123",
            "12 34",
            "-5",
            "+5",
            "1.5",
            "１２３",
            "12345678\"",
            "https://mc.yandex.ru/watch/1",
            "<script src=//evil.example></script>",
            "1);alert(1",
        ] {
            assert_eq!(with(id, "").checked(), Err(CountersIssue::Metrika), "{id}");
        }
        for id in [
            "G-",
            "G-ABC",
            "G-ABCDEFGHIJ12345678901",
            "GABCD12345",
            "UA-12345-1",
            "GTM-ABCD12",
            "AW-123456789",
            "G-ABCD 1234",
            "G-ABCD&x=1",
            "G-АБВГД123",
            "G-ABCD'>",
            "https://www.googletagmanager.com/gtag/js?id=G-ABCD12345",
        ] {
            assert_eq!(with("", id).checked(), Err(CountersIssue::Google), "{id}");
        }
    }

    #[test]
    fn испорченный_номер_из_базы_не_включает_счётчик() {
        let counters = with("1);alert(1", "G-ABCD\"><script>");
        assert!(!counters.active());
        assert_eq!(counters.id(Service::Metrika), None);
        assert_eq!(counters.id(Service::Google), None);
    }

    #[test]
    fn места_выбираются_отдельно_для_каждого_счётчика() {
        let mut counters = with("98765432", "G-EXAMPLE123");
        counters.google.cabinet = false;
        assert_eq!(counters.in_place(Place::Landing), Service::ALL.to_vec());
        assert_eq!(counters.in_place(Place::Cabinet), vec![Service::Metrika]);
        counters.google.landing = false;
        assert_eq!(counters.id(Service::Google), None);
        counters.metrika.landing = false;
        counters.metrika.cabinet = false;
        assert!(!counters.active());
    }

    #[test]
    fn пустой_номер_сбрасывает_и_места() {
        let mut counters = with("", "");
        counters.metrika.landing = false;
        assert_eq!(counters.checked().unwrap(), Counters::default());
    }
}
