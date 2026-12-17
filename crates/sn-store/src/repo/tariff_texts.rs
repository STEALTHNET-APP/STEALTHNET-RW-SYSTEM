use crate::error::StoreResult;
use crate::repo::SettingsRepo;
use sn_domain::ids::{AdminId, TariffId};
use sn_domain::tariff_texts::TariffTexts;
use std::collections::BTreeMap;

const PREFIX: &str = "tariff.texts.";

fn key(id: TariffId) -> String {
    format!("{PREFIX}{id}")
}

impl SettingsRepo<'_> {
    pub async fn tariff_texts(&mut self) -> StoreResult<BTreeMap<TariffId, TariffTexts>> {
        Ok(self
            .with_prefix(PREFIX)
            .await?
            .into_iter()
            .filter_map(|(key, value)| {
                let id = key.strip_prefix(PREFIX)?.parse().ok()?;
                let texts: TariffTexts = serde_json::from_value(value).ok()?;
                (!texts.is_empty()).then_some((TariffId(id), texts))
            })
            .collect())
    }

    pub async fn tariff_texts_of(&mut self, id: TariffId) -> StoreResult<TariffTexts> {
        Ok(self
            .get(&key(id))
            .await?
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default())
    }

    pub async fn set_tariff_texts(
        &mut self,
        id: TariffId,
        texts: &TariffTexts,
        by: Option<AdminId>,
    ) -> StoreResult<()> {
        if texts.is_empty() {
            self.delete(&key(id)).await?;
            return Ok(());
        }
        self.set_as(&key(id), texts, by).await
    }
}
