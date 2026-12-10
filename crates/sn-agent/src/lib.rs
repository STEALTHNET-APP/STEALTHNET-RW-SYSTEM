pub mod config;
pub mod json;
pub mod machine;
pub mod meter;
pub mod pace;
pub mod quality;
pub mod report;
pub mod send;
pub mod sockets;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
