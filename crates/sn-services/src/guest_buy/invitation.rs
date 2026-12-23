use super::*;
use sn_domain::module::ModuleId;
use sn_domain::pricing::{QuoteRequest, personal_line, quote};
use sn_modules::catalog::referral::friend_discount;
use sn_modules::catalog::start_param;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct GuestInvitation {
    pub percent: u8,
    pub total: Money,
}

impl GuestBuy<'_> {
    pub async fn invitation(
        &self,
        cart: &GuestCart,
        referral: Option<&str>,
        total: Money,
    ) -> ServiceResult<Option<GuestInvitation>> {
        let Some(code) = start_param::with_referral(None, referral)
            .as_deref()
            .and_then(start_param::referral_code)
        else {
            return Ok(None);
        };
        if !self.services.modules().is_enabled(ModuleId::Referral) {
            return Ok(None);
        }
        let mut conn = self.services.store().conn().await?;
        let Some(personal) = friend_discount::newcomer_terms(&mut conn, &code).await? else {
            return Ok(None);
        };
        let tariff = conn.tariffs().get(cart.tariff_id).await?;
        let now = self.services.now();
        let promotion = crate::promotions::running_terms(&mut conn, tariff.id, now).await?;
        let priced = quote(&QuoteRequest {
            currency: total.currency,
            tariff: &tariff,
            period_id: cart.period_id,
            extra_devices: 0,
            sell_extra_devices: false,
            adjustments: &[],
            promotion: promotion.as_ref(),
            personal: Some(&personal),
        })?;
        Ok(
            (personal_line(&priced).is_some() && priced.total.minor < total.minor).then_some(
                GuestInvitation {
                    percent: personal.percent,
                    total: priced.total,
                },
            ),
        )
    }
}
