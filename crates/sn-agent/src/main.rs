use sn_agent::VERSION;
use sn_agent::config::Config;
use sn_agent::machine::Machine;
use sn_agent::meter::Meter;
use sn_agent::pace::{self, Outcome, Pace};
use sn_agent::quality::Quality;
use sn_agent::report::Report;
use sn_agent::send::{self, Sending};
use std::collections::VecDeque;
use std::io::{self, Read};
use std::process::ExitCode;
use std::thread::sleep;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_secs(1);
const FIRST: Duration = Duration::from_secs(3);
const SAMPLE: Duration = Duration::from_secs(10);
const CONFIG_LARGEST: u64 = 8192;
const BAD_CONFIG: u8 = 78;

struct Watch {
    machine: Machine,
    meter: Meter,
    last: Instant,
}

impl Watch {
    fn start() -> Self {
        let machine = Machine::default();
        let meter = Meter::new(machine.counters(), machine.trouble());
        Watch {
            machine,
            meter,
            last: Instant::now(),
        }
    }

    fn tick(&mut self) {
        sleep(TICK);
        let seconds = self.last.elapsed().as_secs_f64();
        self.last = Instant::now();
        self.meter.tick(self.machine.counters(), seconds);
    }

    fn report(&mut self) -> Option<String> {
        let rates = self.meter.take(self.machine.trouble())?;
        Some(
            Report {
                about: self.machine.about(),
                level: self.machine.level(),
                rates,
            }
            .json(),
        )
    }
}

enum Letter {
    Report,
    Quality,
}

fn look(quality: &mut Quality, trouble: &mut Option<String>) {
    let Some(looked) = quality.look(Instant::now()) else {
        return;
    };
    let problem = looked
        .err()
        .map(|err| format!("ядро не показало соединения: {err}"));
    if let Some(problem) = problem.as_ref().filter(|p| Some(*p) != trouble.as_ref()) {
        eprintln!("{problem}");
    }
    *trouble = problem;
}

fn run(config: &Config) -> ! {
    let mut watch = Watch::start();
    let mut pace = Pace::default();
    let mut quality = Quality::default();
    let mut trouble: Option<String> = None;
    let mut due = Instant::now() + FIRST;
    let mut queue: VecDeque<String> = VecDeque::new();
    let mut sending: Option<(Letter, Sending)> = None;
    loop {
        watch.tick();
        look(&mut quality, &mut trouble);
        queue.extend(quality.ready(Instant::now()));
        if !quality.on() {
            queue.clear();
        }

        if let Some((letter, current)) = &mut sending {
            let Some(outcome) = current.poll() else {
                continue;
            };
            match letter {
                Letter::Report => due = settle(&mut pace, &mut quality, outcome),
                Letter::Quality if matches!(outcome, Outcome::Accepted(_)) => {}
                Letter::Quality => queue.clear(),
            }
            sending = None;
        } else if Instant::now() >= due {
            let Some(body) = watch.report() else {
                continue;
            };
            match Sending::start(config, send::REPORT, &body) {
                Ok(started) => sending = Some((Letter::Report, started)),
                Err(err) => {
                    let outcome = Outcome::Failed(format!("curl не запустился: {err}"));
                    due = settle(&mut pace, &mut quality, outcome);
                }
            }
        } else if let Some(body) = queue.pop_front() {
            sending = Sending::start(config, send::QUALITY, &body)
                .ok()
                .map(|started| (Letter::Quality, started));
        }
    }
}

fn settle(pace: &mut Pace, quality: &mut Quality, outcome: Outcome) -> Instant {
    let step = pace.next(outcome);
    if let Some(text) = step.say {
        eprintln!("{text}");
    }
    let now = Instant::now();
    quality.watch(pace.ports(), now);
    now + Duration::from_secs(step.wait)
}

fn print(ports: Option<String>) -> io::Result<ExitCode> {
    let mut watch = Watch::start();
    watch.tick();
    let Some(json) = watch.report() else {
        return Ok(ExitCode::FAILURE);
    };
    println!("{json}");
    if let Some(list) = ports {
        let mut quality = Quality::default();
        quality.watch(&pace::ports(&list), Instant::now());
        quality.look_now()?;
        sleep(SAMPLE);
        quality.look_now()?;
        for body in quality.take() {
            println!("{body}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        None => {
            let mut text = String::new();
            let read = io::stdin().take(CONFIG_LARGEST).read_to_string(&mut text);
            match read
                .map_err(|_| "настройки не прочитались")
                .and_then(|_| Config::parse(&text))
            {
                Ok(config) => run(&config),
                Err(problem) => {
                    eprintln!("{problem}");
                    ExitCode::from(BAD_CONFIG)
                }
            }
        }
        Some("--version") => {
            println!("stealthnet-agent {VERSION}");
            ExitCode::SUCCESS
        }
        Some("--print") => match print(std::env::args().nth(2)) {
            Ok(code) => code,
            Err(err) => {
                eprintln!("ядро не показало соединения: {err}");
                ExitCode::FAILURE
            }
        },
        Some(_) => {
            eprintln!(
                "stealthnet-agent {VERSION}: запускается службой systemd.\n--print показывает, что агент отправляет панели, --print 443 — вместе с замерами связи на порту 443"
            );
            ExitCode::from(2)
        }
    }
}
