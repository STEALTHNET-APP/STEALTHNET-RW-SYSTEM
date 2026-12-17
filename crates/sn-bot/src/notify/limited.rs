use super::raw;
use crate::handler::{base_name, subscription_number};
use serde_json::{Value, json};
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::lang;
use sn_domain::mail_letters::Values;
use sn_modules::catalog::limits::{self, quotas};
use sn_modules::catalog::torrents;
use sn_services::Services;
use sn_store::{Db, StoreResult};
use std::borrow::Cow;

const TEMPLATES: [&str; 10] = [
    limits::TEMPLATE_WARNING,
    limits::TEMPLATE_RESTRICTED,
    limits::TEMPLATE_LIFTED,
    quotas::TEMPLATE_EARLY,
    quotas::TEMPLATE_WARNING,
    quotas::TEMPLATE_CUT,
    quotas::TEMPLATE_BACK,
    torrents::TEMPLATE_WARNING,
    torrents::TEMPLATE_RESTRICTED,
    torrents::TEMPLATE_LIFTED,
];
const TARIFF: &str = "tariff";
const INDEX: &str = "sub_index";
const NO_INDEX: &str = "—";

pub(super) fn words(params: &Value) -> (String, String) {
    (
        raw(params, TARIFF).unwrap_or_else(|| lang::pick("Подписка", "Subscription").to_string()),
        raw(params, INDEX).unwrap_or_else(|| NO_INDEX.to_string()),
    )
}

pub(super) fn values(params: &Value) -> Values {
    let (tariff, index) = words(params);
    Values::new().with(TARIFF, tariff).with(INDEX, index)
}

pub(super) async fn known<'a>(
    services: &Services,
    client_id: ClientId,
    template: &str,
    params: &'a Value,
) -> StoreResult<Cow<'a, Value>> {
    if !TEMPLATES.contains(&template) || !params.is_object() {
        return Ok(Cow::Borrowed(params));
    }
    let subscriptions = {
        let mut conn = services.store().conn().await?;
        conn.subscriptions().by_client(client_id).await?
    };
    let held: Vec<SubscriptionId> = subscriptions
        .iter()
        .filter(|s| s.ended_at.is_none())
        .map(|s| s.id)
        .collect();
    let told = ["subscription_id", "buy"]
        .into_iter()
        .find_map(|key| params.get(key)?.as_i64())
        .map(SubscriptionId);
    let only = match held.as_slice() {
        [only] => Some(*only),
        _ => None,
    };
    let Some(id) = told.or(only) else {
        return Ok(Cow::Borrowed(params));
    };
    let mut full = params.clone();
    full[INDEX] = json!(subscription_number(&held, id));
    if let Some(subscription) = subscriptions.iter().find(|s| s.id == id) {
        full[TARIFF] = json!(base_name(services, subscription).await);
    }
    Ok(Cow::Owned(full))
}
