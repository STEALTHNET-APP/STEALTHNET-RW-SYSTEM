use crate::config::fields;

pub const INTERVAL: u64 = 60;
pub const SHORTEST: u64 = 30;
pub const LONGEST: u64 = 900;
pub const PORTS_MOST: usize = 16;
const REFUSED: [u64; 4] = [60, 120, 300, 900];
const PATIENT_TRIES: u32 = 10;
const UNREACHABLE: u64 = 180;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Accepted(String),
    Refused(u16),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pace {
    interval: u64,
    ports: Vec<u16>,
    refusals: usize,
    failures: u32,
    trouble: Option<String>,
    greeted: bool,
}

impl Default for Pace {
    fn default() -> Self {
        Pace {
            interval: INTERVAL,
            ports: Vec::new(),
            refusals: 0,
            failures: 0,
            trouble: None,
            greeted: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub wait: u64,
    pub say: Option<String>,
}

pub fn ports(list: &str) -> Vec<u16> {
    let mut out: Vec<u16> = list
        .split(',')
        .filter_map(|port| port.trim().parse().ok())
        .filter(|port| *port > 0)
        .collect();
    out.sort_unstable();
    out.dedup();
    out.truncate(PORTS_MOST);
    out
}

impl Pace {
    pub fn ports(&self) -> &[u16] {
        &self.ports
    }

    pub fn next(&mut self, outcome: Outcome) -> Step {
        match outcome {
            Outcome::Accepted(reply) => {
                self.ports.clear();
                for (key, value) in fields(&reply) {
                    match key {
                        "interval" => {
                            if let Ok(seconds) = value.parse::<u64>() {
                                self.interval = seconds.clamp(SHORTEST, LONGEST);
                            }
                        }
                        "ports" => self.ports = ports(value),
                        _ => {}
                    }
                }
                self.refusals = 0;
                self.failures = 0;
                let recovered = self.trouble.take().is_some();
                let first = !std::mem::replace(&mut self.greeted, true);
                Step {
                    wait: self.interval,
                    say: (recovered || first).then(|| "панель принимает данные".to_string()),
                }
            }
            Outcome::Refused(code) => {
                self.ports.clear();
                self.failures = 0;
                let wait = REFUSED[self.refusals.min(REFUSED.len() - 1)];
                self.refusals += 1;
                Step {
                    wait: wait.max(self.interval),
                    say: self.changed(format!(
                        "панель не приняла данные (ответ {code}): модуль выключен, доступ отозван или сервер убран"
                    )),
                }
            }
            Outcome::Failed(problem) => {
                self.refusals = 0;
                self.failures += 1;
                let wait = if self.failures <= PATIENT_TRIES {
                    self.interval
                } else {
                    self.interval.max(UNREACHABLE)
                };
                Step {
                    wait,
                    say: self.changed(format!("панель недоступна: {problem}")),
                }
            }
        }
    }

    fn changed(&mut self, trouble: String) -> Option<String> {
        if self.trouble.as_ref() == Some(&trouble) {
            return None;
        }
        self.trouble = Some(trouble.clone());
        Some(trouble)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(pace: &mut Pace, outcome: Outcome) -> u64 {
        pace.next(outcome).wait
    }

    #[test]
    fn интервал_от_панели_в_своих_пределах() {
        let mut pace = Pace::default();
        for (reply, seconds) in [
            ("", 60),
            ("interval=120\n", 120),
            ("новое=1\ninterval=5\n", 30),
            ("interval=999999", 900),
            ("interval=-1", 900),
            ("interval=rm -rf /", 900),
            ("<html>", 900),
            ("interval=60", 60),
        ] {
            assert_eq!(
                wait(&mut pace, Outcome::Accepted(reply.into())),
                seconds,
                "{reply}"
            );
        }
    }

    #[test]
    fn порты_от_панели_в_своих_пределах() {
        let mut pace = Pace::default();
        let many: Vec<String> = (1..=40).map(|n| n.to_string()).collect();
        for (reply, expected) in [
            (
                "interval=60\nports=8443, 443\n".to_string(),
                vec![443, 8443],
            ),
            (
                "ports=443,443,0,70000,-5,ssh,`id`,443".to_string(),
                vec![443],
            ),
            ("ports=".to_string(), vec![]),
            (format!("ports={}", many.join(",")), (1..=16).collect()),
            ("interval=60\n".to_string(), vec![]),
        ] {
            pace.next(Outcome::Accepted(reply.clone()));
            assert_eq!(pace.ports(), expected, "{reply}");
        }
    }

    #[test]
    fn отказ_панели_останавливает_замеры_а_обрыв_нет() {
        let mut pace = Pace::default();
        pace.next(Outcome::Accepted("ports=443".into()));
        pace.next(Outcome::Failed("502".into()));
        assert_eq!(pace.ports(), [443]);
        pace.next(Outcome::Refused(404));
        assert!(pace.ports().is_empty());
    }

    #[test]
    fn отказ_растягивает_паузу_до_пятнадцати_минут() {
        let mut pace = Pace::default();
        let waits: Vec<u64> = (0..6)
            .map(|_| wait(&mut pace, Outcome::Refused(401)))
            .collect();
        assert_eq!(waits, vec![60, 120, 300, 900, 900, 900]);
        assert_eq!(wait(&mut pace, Outcome::Accepted(String::new())), 60);
        assert_eq!(wait(&mut pace, Outcome::Refused(404)), 60);
    }

    #[test]
    fn перезапуск_панели_не_сбивает_минутный_ритм() {
        let mut pace = Pace::default();
        for _ in 0..10 {
            assert_eq!(wait(&mut pace, Outcome::Failed("502".into())), 60);
        }
        assert_eq!(wait(&mut pace, Outcome::Failed("502".into())), 180);
        assert_eq!(wait(&mut pace, Outcome::Accepted(String::new())), 60);
    }

    #[test]
    fn в_журнал_пишется_только_перемена() {
        let mut pace = Pace::default();
        let mut say = |outcome| pace.next(outcome).say;
        assert!(say(Outcome::Accepted(String::new())).is_some());
        assert!(say(Outcome::Accepted(String::new())).is_none());
        assert!(say(Outcome::Refused(401)).unwrap().contains("401"));
        assert!(say(Outcome::Refused(401)).is_none());
        assert!(say(Outcome::Failed("нет связи".into())).is_some());
        assert!(say(Outcome::Failed("нет связи".into())).is_none());
        assert!(say(Outcome::Accepted(String::new())).is_some());
    }
}
