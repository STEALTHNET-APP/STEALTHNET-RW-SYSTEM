use crate::provider::{PaymentProvider, ProviderConfig, ProviderKind};
use crate::registry::{CheckRecord, ProviderRegistry, ProviderState};
use serde::Serialize;
use sn_domain::access::ClientChannel;
use sn_domain::money::Currency;
use sn_domain::payment::PaymentChannels;
use sn_domain::till::{Shop, Till};

#[derive(Debug, Clone, PartialEq)]
pub struct SecondTill {
    pub till: Till,
    pub enabled: bool,
    pub places: PaymentChannels,
    pub config: ProviderConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TillView {
    pub number: Till,
    pub enabled: bool,
    pub configured: bool,
    pub places: PaymentChannels,
    pub settings: serde_json::Map<String, serde_json::Value>,
    pub check: Option<CheckRecord>,
    pub own_api_url: Option<String>,
}

impl ProviderState {
    pub fn till_for(&self, channel: Option<ClientChannel>) -> Till {
        match (&self.second, channel) {
            (Some(second), Some(channel)) if second.enabled && second.places.allows(channel) => {
                second.till
            }
            _ => Till::FIRST,
        }
    }

    pub fn config_of(&self, till: Till) -> Option<&ProviderConfig> {
        if till.is_first() {
            return Some(&self.config);
        }
        self.second
            .as_ref()
            .filter(|second| second.till == till)
            .map(|second| &second.config)
    }

    pub fn tills(&self) -> Vec<Till> {
        std::iter::once(Till::FIRST)
            .chain(self.second.as_ref().map(|second| second.till))
            .collect()
    }
}

pub(crate) fn splits(provider: &dyn PaymentProvider) -> bool {
    provider.kind() == ProviderKind::External && provider.supports_tills()
}

impl ProviderRegistry {
    pub fn till_for(&self, id: &str, channel: Option<ClientChannel>) -> Till {
        self.snapshot()
            .states
            .get(id)
            .map_or(Till::FIRST, |state| state.till_for(channel))
    }

    pub fn shop_for<'a>(&self, id: &'a str, channel: Option<ClientChannel>) -> Shop<'a> {
        Shop::new(id, self.till_for(id, channel))
    }

    pub fn shop_title<'a>(&self, shop: impl Into<Shop<'a>>) -> String {
        let shop = shop.into();
        let title = self
            .get(shop.provider)
            .map_or_else(|| shop.provider.to_string(), |p| p.title().to_string());
        shop.till.named(&title)
    }

    pub fn tills(&self, id: &str) -> Vec<Till> {
        self.snapshot()
            .states
            .get(id)
            .map_or_else(|| vec![Till::FIRST], ProviderState::tills)
    }

    pub fn open_tills(&self, id: &str) -> Vec<Till> {
        self.snapshot()
            .states
            .get(id)
            .map(|state| {
                let mut tills = vec![Till::FIRST];
                tills.extend(
                    state
                        .second
                        .as_ref()
                        .filter(|second| second.enabled)
                        .map(|second| second.till),
                );
                tills
            })
            .unwrap_or_default()
    }

    pub fn available_in(
        &self,
        id: &str,
        channel: Option<ClientChannel>,
        currency: Currency,
    ) -> bool {
        self.is_available(self.shop_for(id, channel), currency)
    }

    pub(crate) fn second_view(
        &self,
        provider: &dyn PaymentProvider,
        state: &ProviderState,
    ) -> Option<TillView> {
        let second = state.second.as_ref()?;
        Some(TillView {
            number: second.till,
            enabled: second.enabled,
            configured: provider.is_configured(&second.config),
            places: second.places,
            settings: second.config.public_view(&provider.settings_schema()),
            check: self.check(Shop::new(provider.id(), second.till)),
            own_api_url: provider.own_api_url(&second.config),
        })
    }
}
