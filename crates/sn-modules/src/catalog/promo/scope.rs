use super::{NewPromo, PromoCode, PromoKind, PromoRejection, Purpose, Usage, invalid, store};
use crate::error::ModuleError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::ids::TariffId;
use sn_domain::module::ModuleId;
use sn_domain::order::{Order, PurchaseIntent};
use sn_store::{Db, StoreResult};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromoScope {
    #[default]
    Own,
    Gift,
    All,
}

impl PromoScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            PromoScope::Own => "own",
            PromoScope::Gift => "gift",
            PromoScope::All => "all",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "own" => Some(PromoScope::Own),
            "gift" => Some(PromoScope::Gift),
            "all" => Some(PromoScope::All),
            _ => None,
        }
    }

    pub const fn is_own(&self) -> bool {
        matches!(self, PromoScope::Own)
    }

    pub const fn for_own(self) -> bool {
        matches!(self, PromoScope::Own | PromoScope::All)
    }

    pub const fn for_gifts(self) -> bool {
        matches!(self, PromoScope::Gift | PromoScope::All)
    }
}

impl Usage {
    pub(super) fn for_purpose(self, purpose: Purpose) -> Usage {
        let gift = matches!(purpose, Purpose::Gift { .. });
        Usage {
            client_has_purchases: self.client_has_purchases || (gift && self.client_has_gifts),
            ..self
        }
    }
}

pub(super) fn fits(code: &PromoCode, purpose: Purpose) -> Result<(), PromoRejection> {
    match purpose {
        Purpose::Gift { .. } if !code.scope.for_gifts() => Err(PromoRejection::NotForGifts),
        Purpose::Checkout { .. } | Purpose::Check { .. } if !code.scope.for_own() => {
            Err(PromoRejection::GiftOnly)
        }
        _ => Ok(()),
    }
}

pub(super) fn gift_tariff(order: &Order) -> Option<TariffId> {
    match &order.intent {
        PurchaseIntent::Module {
            module: ModuleId::Gifts,
            payload,
            ..
        } => payload
            .get("tariff_id")
            .and_then(serde_json::Value::as_i64)
            .map(TariffId),
        _ => None,
    }
}

pub(super) fn validate(new: &NewPromo, kind: PromoKind) -> Result<(), ModuleError> {
    if new.scope != PromoScope::Own && matches!(kind, PromoKind::Days { .. }) {
        return Err(invalid("промокод на дни не действует на подарки"));
    }
    if new.others_only && !new.scope.for_gifts() {
        return Err(invalid(
            "запрет активировать подарок самому задаётся только промокоду на подарки",
        ));
    }
    Ok(())
}

pub async fn others_only(db: &mut impl Db, promo_id: i64) -> StoreResult<bool> {
    store::others_only(db, promo_id).await
}

pub async fn gifts_accept_codes(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<bool> {
    store::gift_code_open(db, now).await
}
