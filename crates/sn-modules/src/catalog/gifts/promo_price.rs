use super::{GiftError, GiftRejection, GiftRequest, giftable, parse_request, term_ru};
use crate::catalog::promo::{self, PromoError, Purpose};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::module::ItemHook;
use sn_domain::pricing::{self, Quote, QuoteRequest};
use sn_domain::promotion::{PromotionTerms, running_for};
use sn_store::{Db, StoreResult};
use std::net::IpAddr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromoPrice {
    pub quote: Quote,
    pub promotion: Option<PromotionTerms>,
    pub others_only: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum PromoPriceError {
    #[error(transparent)]
    Promo(#[from] PromoError),
    #[error(transparent)]
    Gift(#[from] GiftError),
}

impl From<ModuleError> for PromoPriceError {
    fn from(err: ModuleError) -> Self {
        PromoPriceError::Gift(GiftError::Module(err))
    }
}

pub async fn quote(
    ctx: &ModuleContext,
    hook: &ItemHook,
    code: &str,
    address: Option<IpAddr>,
) -> Result<PromoPrice, PromoPriceError> {
    let GiftRequest {
        tariff_id,
        period_id,
    } = parse_request(&hook.kind, &hook.payload)?;
    let (tariff, promotion) = {
        let mut conn = ctx.store.conn().await.map_err(ModuleError::from)?;
        let tariff = giftable(&mut conn, tariff_id).await?;
        tariff
            .sellable_period(period_id, hook.currency)
            .map_err(|_| GiftError::Rejected(GiftRejection::NoPeriod))?;
        let now = ctx.core.now();
        let running = conn
            .promotions()
            .running(now)
            .await
            .map_err(ModuleError::from)?;
        let promotion = running_for(&running, tariff.id, now);
        (tariff, promotion)
    };
    let found = promo::check_from(
        ctx,
        hook.client_id,
        address,
        code,
        Purpose::Gift {
            tariff: tariff_id,
            currency: hook.currency,
        },
    )
    .await?;
    let adjustments: Vec<_> = found.adjustment().into_iter().collect();
    let mut quote = pricing::quote(&QuoteRequest {
        currency: hook.currency,
        tariff: &tariff,
        period_id,
        extra_devices: 0,
        sell_extra_devices: false,
        adjustments: &adjustments,
        promotion: promotion.as_ref(),
        personal: None,
    })
    .map_err(|err| ModuleError::Invalid(err.to_string()))?;
    if let Some(line) = quote.lines.first_mut() {
        line.label = format!("Подарок: «{}» на {}", tariff.name, term_ru(quote.days));
    }
    let others_only = found.others_only && promo::promo_in_quote(&quote).is_some();
    Ok(PromoPrice {
        quote,
        promotion,
        others_only,
    })
}

pub(super) async fn others_only(db: &mut impl Db, quote: &Quote) -> StoreResult<bool> {
    match promo::promo_in_quote(quote) {
        Some((promo_id, _)) => promo::others_only(db, promo_id).await,
        None => Ok(false),
    }
}
