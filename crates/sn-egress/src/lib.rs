mod address;
mod body;
mod check;
mod client;
mod handle;
mod plan;
pub mod relay;
mod tunnel;

pub use address::{CREDENTIAL_MAX, Proxy, ProxyError, ProxyServer, Scheme, external, outward};
pub use body::{BodyError, read_body};
pub use check::{Failure, PROBE_TIMEOUT, Problem, Reached, diagnose, explain, probe};
pub use client::{Http, Profile, build, routed};
pub use handle::{Egress, current};
pub use plan::{EnvError, EnvProxy, Plan, ProxySettings, Route, Source};
pub use tunnel::{REACH_TIMEOUT, Refusal, Stage, alive, reach, tunnel_scheme};

#[cfg(test)]
mod tests;
