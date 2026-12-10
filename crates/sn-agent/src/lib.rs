pub mod config;
pub mod json;
pub mod machine;
pub mod meter;
pub mod pace;
pub mod report;
pub mod send;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
