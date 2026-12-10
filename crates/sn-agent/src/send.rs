use crate::VERSION;
use crate::config::Config;
use crate::pace::Outcome;
use std::io::{self, Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const REPORT: &str = "/api/public/m/servers/report";
pub const QUALITY: &str = "/api/public/m/servers/quality";
const CONNECT_SECONDS: u64 = 10;
const TOTAL_SECONDS: u64 = 25;
const PATIENCE: Duration = Duration::from_secs(TOTAL_SECONDS + 10);
const REPLY_LARGEST: u64 = 4096;

pub struct Sending {
    child: Child,
    started: Instant,
}

fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    out.push('"');
    for c in text.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

pub fn request(config: &Config, path: &str, body: &str) -> String {
    let url = format!("{}{path}", config.panel);
    let lines = [
        format!("url = {}", quoted(&url)),
        format!(
            "header = {}",
            quoted(&format!("Authorization: Bearer {}", config.token))
        ),
        "header = \"Content-Type: application/json\"".to_string(),
        "header = \"Expect:\"".to_string(),
        format!(
            "user-agent = {}",
            quoted(&format!("stealthnet-agent/{VERSION}"))
        ),
        format!("data-raw = {}", quoted(body)),
        "proto = \"=https\"".to_string(),
        "max-redirs = 0".to_string(),
        format!("connect-timeout = {CONNECT_SECONDS}"),
        format!("max-time = {TOTAL_SECONDS}"),
        "write-out = \"\\n%{http_code}\"".to_string(),
        "silent".to_string(),
        "show-error".to_string(),
    ];
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

pub fn outcome(finished_well: bool, stdout: &str, stderr: &str) -> Outcome {
    if !finished_well {
        let problem = stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("curl не смог отправить данные");
        return Outcome::Failed(problem.chars().take(200).collect());
    }
    let (reply, code) = stdout.rsplit_once('\n').unwrap_or(("", stdout));
    match code.trim().parse::<u16>() {
        Ok(code) if (200..300).contains(&code) => Outcome::Accepted(reply.to_string()),
        Ok(code) if (400..500).contains(&code) && code != 408 => Outcome::Refused(code),
        Ok(code) => Outcome::Failed(format!("ответ {code}")),
        Err(_) => Outcome::Failed("непонятный ответ curl".to_string()),
    }
}

fn read_all(stream: Option<impl Read>) -> String {
    let mut bytes = Vec::new();
    if let Some(stream) = stream {
        let _ = stream.take(REPLY_LARGEST).read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

impl Sending {
    pub fn start(config: &Config, path: &str, body: &str) -> io::Result<Self> {
        let mut child = Command::new("curl")
            .args(["-q", "--config", "-"])
            .env("HOME", "/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(request(config, path, body).as_bytes());
        }
        Ok(Sending {
            child,
            started: Instant::now(),
        })
    }

    pub fn poll(&mut self) -> Option<Outcome> {
        match self.child.try_wait() {
            Ok(None) if self.started.elapsed() > PATIENCE => {
                let _ = self.child.kill();
                let _ = self.child.wait();
                Some(Outcome::Failed("отправка не уложилась в срок".to_string()))
            }
            Ok(None) => None,
            Ok(Some(status)) => Some(outcome(
                status.success(),
                &read_all(self.child.stdout.take()),
                &read_all(self.child.stderr.take()),
            )),
            Err(err) => Some(Outcome::Failed(err.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config {
            panel: "https://panel.example.com".into(),
            token: "sna_secret".into(),
        }
    }

    #[test]
    fn запрос_только_по_https_и_без_перенаправлений() {
        let text = request(&config(), REPORT, "{\"os\":\"Debian \\\"12\\\"\"}");
        assert!(text.contains("url = \"https://panel.example.com/api/public/m/servers/report\"\n"));
        assert!(text.contains("header = \"Authorization: Bearer sna_secret\"\n"));
        assert!(text.contains("proto = \"=https\"\n"));
        assert!(text.contains("max-redirs = 0\n"));
        assert!(!text.contains("location"));
        assert!(text.contains("data-raw = \"{\\\"os\\\":\\\"Debian \\\\\\\"12\\\\\\\"\\\"}\"\n"));
    }

    #[test]
    fn ответ_панели_разбирается() {
        assert_eq!(
            outcome(true, "interval=60\n\n200", ""),
            Outcome::Accepted("interval=60\n".into())
        );
        assert_eq!(outcome(true, "\n204", ""), Outcome::Accepted("".into()));
        assert_eq!(outcome(true, "{}\n401", ""), Outcome::Refused(401));
        assert_eq!(outcome(true, "\n404", ""), Outcome::Refused(404));
        assert_eq!(outcome(true, "\n429", ""), Outcome::Refused(429));
        assert_eq!(
            outcome(true, "<html>\n502", ""),
            Outcome::Failed("ответ 502".into())
        );
        assert_eq!(
            outcome(true, "\n301", ""),
            Outcome::Failed("ответ 301".into())
        );
        assert_eq!(
            outcome(false, "\n000", "curl: (6) Could not resolve host\n"),
            Outcome::Failed("curl: (6) Could not resolve host".into())
        );
        assert!(matches!(outcome(false, "", ""), Outcome::Failed(_)));
        assert!(matches!(outcome(true, "", ""), Outcome::Failed(_)));
    }

    #[test]
    fn токена_нет_в_аргументах_процесса() {
        let sending = Sending::start(
            &Config {
                panel: "https://127.0.0.1:1".into(),
                token: "sna_secret".into(),
            },
            REPORT,
            "{}",
        );
        let Ok(mut sending) = sending else {
            return;
        };
        let deadline = Instant::now() + PATIENCE;
        let outcome = loop {
            if let Some(outcome) = sending.poll() {
                break outcome;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(50));
        };
        let Outcome::Failed(problem) = outcome else {
            panic!("соединение с закрытым портом не должно удаться");
        };
        assert!(!problem.contains("sna_secret"), "{problem}");
    }
}
