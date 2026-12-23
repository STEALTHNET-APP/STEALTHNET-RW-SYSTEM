use super::ItemRequest;
use crate::promotions::PromotionNote;
use crate::{ServiceError, ServiceResult, Services};
use sn_domain::module::ModuleId;
use sn_domain::pricing::Quote;
use sn_modules::ItemHook;
use sn_modules::catalog::gifts::GiftError;
use sn_modules::catalog::gifts::promo_price::{self, PromoPriceError};
use sn_modules::catalog::promo::PromoError;
use std::net::IpAddr;

pub(super) struct PricedItem {
    pub quote: Quote,
    pub promotion: Option<PromotionNote>,
    pub others_only: bool,
}

fn refusal(err: PromoPriceError) -> ServiceError {
    match err {
        PromoPriceError::Promo(PromoError::Rejected(rejection)) => {
            ServiceError::rejected(rejection.code(), rejection.message())
        }
        PromoPriceError::Promo(PromoError::Grant(refusal)) => {
            ServiceError::rejected(refusal.code, refusal.message)
        }
        PromoPriceError::Promo(PromoError::Module(err)) => err.into(),
        PromoPriceError::Gift(err @ GiftError::Rejected(_)) => {
            sn_modules::ModuleError::from(err).into()
        }
        PromoPriceError::Gift(GiftError::Module(err)) => err.into(),
    }
}

pub(super) async fn priced(
    services: &Services,
    item: &ItemRequest,
    hook: &ItemHook,
    address: Option<IpAddr>,
) -> ServiceResult<PricedItem> {
    let modules = services.modules();
    let ctx = services.module_context();
    let code = item
        .promo_code
        .as_deref()
        .map(str::trim)
        .filter(|code| !code.is_empty());
    let Some(code) = code else {
        return Ok(PricedItem {
            quote: modules.get(item.module).quote_item(&ctx, hook).await?,
            promotion: None,
            others_only: false,
        });
    };
    if item.module != ModuleId::Gifts {
        return Err(ServiceError::rejected(
            "promo.not_applicable",
            "К этой покупке промокод не применяется",
        ));
    }
    if !modules.is_enabled(ModuleId::Promo) {
        return Err(ServiceError::rejected(
            "promo.disabled",
            "Промокоды сейчас не действуют",
        ));
    }
    let priced = promo_price::quote(&ctx, hook, code, address)
        .await
        .map_err(refusal)?;
    let promotion = crate::promotions::note(services, priced.promotion, None, &priced.quote, true);
    Ok(PricedItem {
        quote: priced.quote,
        promotion,
        others_only: priced.others_only,
    })
}
