use crate::module::Module;
use async_trait::async_trait;
use sn_domain::module::ModuleId;

pub struct WebhooksModule;

#[async_trait]
impl Module for WebhooksModule {
    fn id(&self) -> ModuleId {
        ModuleId::Webhooks
    }
}
