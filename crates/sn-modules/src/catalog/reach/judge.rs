use chrono::{DateTime, Utc};
use serde::Serialize;

pub const FAILS_TO_BLOCK: i32 = 3;
pub const PASSES_TO_OPEN: i32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Unknown,
    Open,
    Blocked,
    Skipped,
}

impl State {
    pub const fn as_str(self) -> &'static str {
        match self {
            State::Unknown => "unknown",
            State::Open => "open",
            State::Blocked => "blocked",
            State::Skipped => "skipped",
        }
    }

    pub fn parse(raw: &str) -> State {
        match raw {
            "open" => State::Open,
            "blocked" => State::Blocked,
            "skipped" => State::Skipped,
            _ => State::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Fail { problem: String, target: String },
    Skip(String),
    Hold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Same,
    Blocked,
    Opened,
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub state: State,
    pub fails: i32,
    pub passes: i32,
    pub since: DateTime<Utc>,
    pub checked_at: Option<DateTime<Utc>>,
    pub first_fail_at: Option<DateTime<Utc>>,
    pub blocked_at: Option<DateTime<Utc>>,
    pub problem: Option<String>,
    pub target: Option<String>,
}

impl Track {
    pub fn new(now: DateTime<Utc>) -> Self {
        Track {
            state: State::Unknown,
            fails: 0,
            passes: 0,
            since: now,
            checked_at: None,
            first_fail_at: None,
            blocked_at: None,
            problem: None,
            target: None,
        }
    }

    fn enter(&mut self, state: State, now: DateTime<Utc>) {
        if self.state != state {
            self.state = state;
            self.since = now;
        }
    }

    pub fn step(&mut self, verdict: Verdict, now: DateTime<Utc>) -> Change {
        match verdict {
            Verdict::Hold => Change::Same,
            Verdict::Skip(reason) => {
                let was = self.state;
                self.checked_at = Some(now);
                self.fails = 0;
                self.passes = 0;
                self.first_fail_at = None;
                self.problem = Some(reason);
                self.target = None;
                self.enter(State::Skipped, now);
                if was == State::Blocked {
                    Change::Dropped
                } else {
                    Change::Same
                }
            }
            Verdict::Pass => {
                self.checked_at = Some(now);
                self.fails = 0;
                self.first_fail_at = None;
                self.passes = self.passes.saturating_add(1);
                if self.state == State::Blocked && self.passes < PASSES_TO_OPEN {
                    return Change::Same;
                }
                let was = self.state;
                self.problem = None;
                self.target = None;
                self.enter(State::Open, now);
                if was == State::Blocked {
                    Change::Opened
                } else {
                    Change::Same
                }
            }
            Verdict::Fail { problem, target } => {
                self.checked_at = Some(now);
                if self.state == State::Skipped {
                    self.enter(State::Unknown, now);
                }
                self.passes = 0;
                self.fails = self.fails.saturating_add(1);
                let first = *self.first_fail_at.get_or_insert(now);
                self.problem = Some(problem);
                self.target = Some(target);
                if self.state == State::Blocked || self.fails < FAILS_TO_BLOCK {
                    return Change::Same;
                }
                self.enter(State::Blocked, now);
                self.blocked_at = Some(first);
                Change::Blocked
            }
        }
    }
}
