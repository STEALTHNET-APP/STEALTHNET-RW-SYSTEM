use super::*;
use sn_payments::SecondTill;

pub const TILL_INCOMPLETE: &str = "settings.till_incomplete";
pub const TILL_UNSUPPORTED: &str = "settings.till_unsupported";
pub const TILL_IN_USE: &str = "settings.till_in_use";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredTill {
    pub no: Till,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "nowhere")]
    pub places: PaymentChannels,
    #[serde(default)]
    pub config: Map<String, Value>,
}

fn nowhere() -> PaymentChannels {
    PaymentChannels {
        cabinet: false,
        bot: false,
        miniapp: false,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct TillUpdate {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub places: Option<PaymentChannels>,
    #[serde(default)]
    pub config: Map<String, Value>,
    #[serde(default)]
    pub clear: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct TillUsage {
    pub invoices: i64,
    pub refunds: i64,
    pub renewals: i64,
    pub cards: i64,
}

impl TillUsage {
    pub const fn is_empty(self) -> bool {
        self.invoices == 0 && self.refunds == 0 && self.renewals == 0 && self.cards == 0
    }
}

pub(super) async fn second_state(
    db: &mut impl Db,
    secrets: Option<&SecretBox>,
    provider: &dyn PaymentProvider,
    stored: Option<StoredTill>,
) -> ServiceResult<Option<SecondTill>> {
    let Some(stored) = stored.filter(|t| !t.no.is_first() && provider.supports_tills()) else {
        return Ok(None);
    };
    let key = Shop::new(provider.id(), stored.no).key();
    let mut config = ProviderConfig::new(stored.config);
    for field in provider.settings_schema().iter().filter(|f| f.is_secret()) {
        if let Some(value) =
            read_secret(db, secrets, &secret_keys::provider(&key, field.key)).await?
        {
            config.set(field.key, Value::String(value));
        }
    }
    Ok(Some(SecondTill {
        till: stored.no,
        enabled: stored.enabled,
        places: stored.places,
        config,
    }))
}

impl SettingsOps<'_> {
    fn split_provider(&self, id: &str) -> ServiceResult<Arc<dyn PaymentProvider>> {
        let provider = self
            .services
            .payments()
            .get(id)
            .filter(|p| p.kind() == ProviderKind::External)
            .ok_or(ServiceError::NotFound("платёжная система"))?;
        if !provider.supports_tills() {
            return Err(ServiceError::rejected(
                TILL_UNSUPPORTED,
                format!("У {} может быть только одна касса", provider.title()),
            ));
        }
        Ok(provider)
    }

    pub async fn update_till(
        &self,
        id: &str,
        update: &TillUpdate,
        admin: AdminId,
        granted: &[Permission],
    ) -> ServiceResult<ProviderDetails> {
        let provider = self.split_provider(id)?;
        let id = provider.id();
        let schema = provider.settings_schema();
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::Tills, 0).await?;
        let mut stored = self.stored_provider(&mut tx, id).await?;
        let created = stored.second.is_none();
        let mut second = match stored.second.take() {
            Some(second) => second,
            None => StoredTill {
                no: stored.last_till.unwrap_or(Till::FIRST).next(),
                enabled: false,
                places: nowhere(),
                config: Map::new(),
            },
        };
        let shop_key = Shop::new(id, second.no).key();
        let before = second.config.clone();
        let changes = apply_fields(&schema, &update.config, &update.clear, &mut second.config)?;
        let guarded = guarded_changes(&schema, &before, &second.config);
        guard_fields(provider.as_ref(), &guarded, granted)?;
        if let Some(enabled) = update.enabled {
            second.enabled = enabled;
        }
        if let Some(places) = update.places {
            second.places = places;
        }
        let secrets = self.services.secrets();
        let mut merged = second.config.clone();
        let mut saved = Vec::new();
        for field in schema.iter().filter(|f| f.is_secret()) {
            if let Some(value) = read_secret(
                &mut tx,
                secrets,
                &secret_keys::provider(&shop_key, field.key),
            )
            .await?
            {
                saved.push(field.key);
                merged.insert(field.key.to_string(), Value::String(value));
            }
        }
        secrets_again(&schema, &before, &second.config, &saved, &changes)?;
        for change in &changes {
            match change {
                SecretChange::Set(key, value) => {
                    merged.insert(key.clone(), Value::String(value.clone()));
                }
                SecretChange::Delete(key) => {
                    merged.remove(key);
                }
            }
        }
        let merged = ProviderConfig::new(merged);
        if second.enabled {
            provider
                .validate_settings(&merged)
                .map_err(|e| ServiceError::rejected(TILL_INCOMPLETE, e.to_string()))?;
            if !provider.is_configured(&merged) {
                return Err(ServiceError::rejected(
                    TILL_INCOMPLETE,
                    format!(
                        "Вторую кассу {} пока нельзя включить: заполнены не все ключи",
                        provider.title()
                    ),
                ));
            }
        }
        for change in &changes {
            let (key, value) = match change {
                SecretChange::Set(key, value) => (key, Some(value.as_str())),
                SecretChange::Delete(key) => (key, None),
            };
            write_secret(
                &mut tx,
                secrets,
                &secret_keys::provider(&shop_key, key),
                value,
                Some(admin),
            )
            .await?;
        }
        let mut details = serde_json::json!({
            "provider": id,
            "till": second.no,
            "enabled": second.enabled,
            "created": created,
            "places": places_list(second.places),
            "fields": update.config.keys().collect::<Vec<_>>(),
            "secrets": changes.iter().map(|c| match c {
                SecretChange::Set(key, _) | SecretChange::Delete(key) => key.as_str(),
            }).collect::<Vec<_>>(),
        });
        if let Some(details) = details.as_object_mut() {
            for (field, old, new) in &guarded {
                details.insert(format!("{}_before", field.key), Value::String(old.clone()));
                details.insert(field.key.to_string(), Value::String(new.clone()));
            }
        }
        stored.last_till = Some(second.no.max(stored.last_till.unwrap_or_default()));
        stored.second = Some(second);
        tx.settings()
            .set_as(&keys::provider(id), &stored, Some(admin))
            .await?;
        if !update.config.is_empty() || !update.clear.is_empty() {
            tx.settings()
                .delete(&keys::provider_check(&shop_key))
                .await?;
        }
        tx.audit()
            .record(&Actor::Admin(admin).audit("settings.provider", "provider", None, details))
            .await?;
        tx.commit().await?;
        self.saved().await?;
        self.provider(id)
    }

    pub async fn till_usage(&self, id: &str) -> ServiceResult<TillUsage> {
        let provider = self.split_provider(id)?;
        let mut conn = self.services.store().conn().await?;
        let Some(second) = self.stored_provider(&mut conn, provider.id()).await?.second else {
            return Ok(TillUsage::default());
        };
        usage_of(&mut conn, Shop::new(provider.id(), second.no)).await
    }

    pub async fn remove_till(
        &self,
        id: &str,
        confirmed: bool,
        admin: AdminId,
    ) -> ServiceResult<ProviderDetails> {
        let provider = self.split_provider(id)?;
        let id = provider.id();
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::Tills, 0).await?;
        let mut stored = self.stored_provider(&mut tx, id).await?;
        let Some(second) = stored.second.take() else {
            return Err(ServiceError::NotFound("вторая касса"));
        };
        let shop = Shop::new(id, second.no);
        let usage = usage_of(&mut tx, shop).await?;
        if !usage.is_empty() && !confirmed {
            return Err(ServiceError::rejected(
                TILL_IN_USE,
                "Во второй кассе остались счета, возвраты, автосписания или карты. Подтвердите удаление ключей",
            ));
        }
        let key = shop.key();
        for field in provider.settings_schema().iter().filter(|f| f.is_secret()) {
            tx.secrets()
                .delete(&secret_keys::provider(&key, field.key))
                .await?;
        }
        tx.settings().delete(&keys::provider_check(&key)).await?;
        stored.last_till = Some(second.no.max(stored.last_till.unwrap_or_default()));
        tx.settings()
            .set_as(&keys::provider(id), &stored, Some(admin))
            .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "settings.provider",
                "provider",
                None,
                serde_json::json!({
                    "provider": id,
                    "till": second.no,
                    "removed": true,
                    "invoices": usage.invoices,
                    "refunds": usage.refunds,
                    "renewals": usage.renewals,
                    "cards": usage.cards,
                }),
            ))
            .await?;
        tx.commit().await?;
        self.saved().await?;
        self.provider(id)
    }

    pub async fn check_till(&self, id: &str, admin: AdminId) -> ServiceResult<CheckRecord> {
        let provider = self.split_provider(id)?;
        let till = self
            .services
            .payments()
            .snapshot()
            .states
            .get(provider.id())
            .and_then(|state| state.second.as_ref().map(|second| second.till))
            .ok_or(ServiceError::NotFound("вторая касса"))?;
        self.check_shop(Shop::new(provider.id(), till), admin).await
    }
}

fn places_list(places: PaymentChannels) -> Vec<&'static str> {
    [
        (places.bot, "bot"),
        (places.miniapp, "miniapp"),
        (places.cabinet, "cabinet"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect()
}

pub(super) fn guard_fields(
    provider: &dyn PaymentProvider,
    guarded: &[(&SettingField, String, String)],
    granted: &[Permission],
) -> ServiceResult<()> {
    let refused = guarded.iter().find_map(|(field, ..)| {
        field
            .need
            .filter(|need| !granted.contains(need))
            .map(|need| (field, need))
    });
    let Some((field, need)) = refused else {
        return Ok(());
    };
    Err(ServiceError::rejected(
        FIELD_FORBIDDEN,
        format!(
            "«{}» у {} может менять только владелец или администратор с правами «Настройки» и «{}»",
            field.label,
            provider.title(),
            crate::ext_modules::manifest::permission_title(need)
        ),
    ))
}

async fn usage_of(db: &mut impl Db, shop: Shop<'_>) -> ServiceResult<TillUsage> {
    Ok(sqlx::query_as(
        "SELECT \
         (SELECT count(*) FROM payments WHERE provider = $1 AND till = $2 AND status = 'pending') AS invoices, \
         (SELECT count(*) FROM provider_refunds r JOIN payments p ON p.id = r.payment_id \
          WHERE p.provider = $1 AND p.till = $2 AND r.status = 'pending') AS refunds, \
         (SELECT count(*) FROM provider_subscriptions WHERE provider = $1 AND till = $2 \
          AND status IN ('pending', 'active', 'cancelling')) AS renewals, \
         (SELECT count(*) FROM saved_payment_methods WHERE provider = $1 AND till = $2 \
          AND revoked_at IS NULL) AS cards",
    )
    .bind(shop.provider)
    .bind(shop.till.number())
    .fetch_one(db.conn())
    .await?)
}
