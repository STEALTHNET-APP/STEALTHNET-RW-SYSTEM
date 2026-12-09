use crate::module::Module;
use async_trait::async_trait;
use sn_domain::module::ModuleId;

pub struct AlertChannelsModule;

#[async_trait]
impl Module for AlertChannelsModule {
    fn id(&self) -> ModuleId {
        ModuleId::AlertChannels
    }
}
