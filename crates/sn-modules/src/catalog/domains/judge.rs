use chrono::{DateTime, Duration, Utc};
use serde::Serialize;

pub const SOON_DEFAULT: i64 = 14;
pub const URGENT_DEFAULT: i64 = 3;
pub const SOON_RANGE: (i64, i64) = (2, 90);
pub const URGENT_RANGE: (i64, i64) = (1, 30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    New,
    Ok,
    Soon,
    Urgent,
    Expired,
    Invalid,
    Unknown,
    Failed,
    Skipped,
}

impl State {
    pub const ALL: [State; 9] = [
        State::New,
        State::Ok,
        State::Soon,
        State::Urgent,
        State::Expired,
        State::Invalid,
        State::Unknown,
        State::Failed,
        State::Skipped,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            State::New => "new",
            State::Ok => "ok",
            State::Soon => "soon",
            State::Urgent => "urgent",
            State::Expired => "expired",
            State::Invalid => "invalid",
            State::Unknown => "unknown",
            State::Failed => "failed",
            State::Skipped => "skipped",
        }
    }

    pub fn parse(raw: &str) -> State {
        State::ALL
            .into_iter()
            .find(|s| s.as_str() == raw)
            .unwrap_or(State::New)
    }

    pub const fn level(self) -> Option<i16> {
        match self {
            State::Ok => Some(0),
            State::Soon => Some(1),
            State::Urgent => Some(2),
            State::Expired | State::Invalid => Some(3),
            State::New | State::Unknown | State::Failed | State::Skipped => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thresholds {
    pub soon: i64,
    pub urgent: i64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds {
            soon: SOON_DEFAULT,
            urgent: URGENT_DEFAULT,
        }
    }
}

impl Thresholds {
    pub fn windows(self, lifetime: Option<Duration>) -> (Duration, Duration) {
        let soon = Duration::days(self.soon);
        let urgent = Duration::days(self.urgent);
        match lifetime {
            Some(life) if life > Duration::zero() => {
                let cap = life / 4;
                (soon.min(cap), urgent.min(cap))
            }
            _ => (soon, urgent),
        }
    }

    pub fn state(
        self,
        until: DateTime<Utc>,
        now: DateTime<Utc>,
        lifetime: Option<Duration>,
    ) -> State {
        let (soon, urgent) = self.windows(lifetime);
        let left = until - now;
        if left <= Duration::zero() {
            State::Expired
        } else if left <= urgent {
            State::Urgent
        } else if left <= soon {
            State::Soon
        } else {
            State::Ok
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Notice {
    Worse,
    Fixed,
}

impl Notice {
    pub const fn as_str(self) -> &'static str {
        match self {
            Notice::Worse => "worse",
            Notice::Fixed => "fixed",
        }
    }

    pub fn parse(raw: &str) -> Option<Notice> {
        match raw {
            "worse" => Some(Notice::Worse),
            "fixed" => Some(Notice::Fixed),
            _ => None,
        }
    }
}

pub fn decide(state: State, alerted: i16) -> (Option<Notice>, i16) {
    let Some(level) = state.level() else {
        return (None, alerted);
    };
    if level > alerted {
        (Some(Notice::Worse), level)
    } else if level == 0 && alerted > 0 {
        (Some(Notice::Fixed), 0)
    } else {
        (None, level)
    }
}

pub fn rank(state: State) -> i16 {
    match state {
        State::Expired | State::Invalid => 6,
        State::Urgent => 5,
        State::Soon => 4,
        State::Failed => 3,
        State::Skipped | State::Unknown => 2,
        State::New => 1,
        State::Ok => 0,
    }
}
