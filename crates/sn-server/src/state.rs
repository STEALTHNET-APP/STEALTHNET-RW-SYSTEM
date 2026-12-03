use crate::config::ServerConfig;
use crate::static_landing::StaticLanding;
use sn_services::Services;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<ServerConfig>,
    pub services: Services,
    pub shutdown: CancellationToken,
    pub static_landing: Arc<StaticLanding>,
}

impl AppState {
    pub fn new(config: ServerConfig, services: Services) -> Self {
        AppState {
            config: Arc::new(config),
            services,
            shutdown: CancellationToken::new(),
            static_landing: Arc::default(),
        }
    }
}
