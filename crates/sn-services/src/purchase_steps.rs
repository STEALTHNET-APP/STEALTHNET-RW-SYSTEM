use crate::services::Services;
use sn_domain::access::ClientChannel;
use sn_domain::ids::{ClientId, TariffId};
use sn_domain::module::ModuleId;
use sn_modules::catalog::analytics::steps;

pub use sn_modules::catalog::analytics::steps::PurchaseStep;

impl Services {
    pub fn mark_purchase(
        &self,
        client: ClientId,
        channel: ClientChannel,
        step: PurchaseStep,
        tariff: Option<TariffId>,
    ) {
        if !self.modules().is_enabled(ModuleId::Analytics) {
            return;
        }
        let store = self.store().clone();
        tokio::spawn(async move {
            if let Err(err) = steps::record(&store, client, channel, step, tariff).await {
                tracing::warn!(error = %err, "шаг покупки не записан");
            }
        });
    }
}
