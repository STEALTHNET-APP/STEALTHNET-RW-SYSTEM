use sn_agent::VERSION;
use sn_agent::config::Config;
use sn_agent::machine::Machine;
use sn_agent::meter::Meter;
use sn_agent::pace::{Outcome, Pace};
use sn_agent::report::Report;
use sn_agent::send::Sending;
use std::io::{self, Read};
use std::process::ExitCode;
use std::thread::sleep;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_secs(1);
const FIRST: Duration = Duration::from_secs(3);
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

fn run(config: &Config) -> ! {
    let mut watch = Watch::start();
    let mut pace = Pace::default();
    let mut due = Instant::now() + FIRST;
    let mut sending: Option<Sending> = None;
    loop {
        watch.tick();
        let outcome = match &mut sending {
            Some(current) => current.poll(),
            None if Instant::now() < due => None,
            None => match watch.report().map(|body| Sending::start(config, &body)) {
                Some(Ok(started)) => {
                    sending = Some(started);
                    None
                }
                Some(Err(err)) => Some(Outcome::Failed(format!("curl не запустился: {err}"))),
                None => None,
            },
        };
        if let Some(outcome) = outcome {
            sending = None;
            let step = pace.next(outcome);
            due = Instant::now() + Duration::from_secs(step.wait);
            if let Some(text) = step.say {
                eprintln!("{text}");
            }
        }
    }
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
        Some("--print") => {
            let mut watch = Watch::start();
            watch.tick();
            match watch.report() {
                Some(json) => {
                    println!("{json}");
                    ExitCode::SUCCESS
                }
                None => ExitCode::FAILURE,
            }
        }
        Some(_) => {
            eprintln!(
                "stealthnet-agent {VERSION}: запускается службой systemd.\n--print показывает, что агент отправляет панели"
            );
            ExitCode::from(2)
        }
    }
}
