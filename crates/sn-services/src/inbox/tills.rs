use super::*;
use crate::renewals;
use sn_payments::RenewalEvent;

pub(crate) const TILL_MISMATCH: &str = "payment.till_mismatch";

pub(super) struct Verified {
    pub till: Till,
    pub outcome: WebhookOutcome,
}

pub(super) fn other_till(owner: Till, till: Till) -> ServiceError {
    ServiceError::rejected(
        TILL_MISMATCH,
        format!(
            "уведомление подписано ключами кассы №{till}, а платёж выставлен через кассу №{owner}: платёж не изменён"
        ),
    )
}

fn series(outcome: &WebhookOutcome) -> Option<&str> {
    if let Some(event) = outcome.renewal_event() {
        return Some(match event {
            RenewalEvent::Failed { series, .. }
            | RenewalEvent::Activated { series, .. }
            | RenewalEvent::PastDue { series } => series,
            RenewalEvent::Cancelled { contract, .. } => contract,
        });
    }
    match &outcome.payment {
        Some(PaymentRef::Renewal(renewal)) => Some(&renewal.series),
        _ => None,
    }
}

impl PaymentInbox<'_> {
    pub(super) async fn owner_till(
        &self,
        shop: Shop<'_>,
        outcome: &WebhookOutcome,
    ) -> ServiceResult<Till> {
        let tills = self.services.payments().tills(shop.provider);
        if shop.till.is_first() && tills.len() == 1 && outcome.payment.is_none() {
            return Ok(shop.till);
        }
        let mut conn = self.services.store().conn().await?;
        if let Some(series) = series(outcome) {
            if renewals::series_of_contract(&mut conn, shop, series)
                .await?
                .is_some()
            {
                return Ok(shop.till);
            }
            if let Some(till) = renewals::till_of_contract(&mut conn, shop.provider, series).await?
            {
                return Ok(till);
            }
        }
        let found = match &outcome.payment {
            Some(PaymentRef::Payment(id)) => conn.payments().get(*id).await.map(Some),
            Some(PaymentRef::PublicId(id)) => conn.payments().by_public_id(*id).await.map(Some),
            Some(
                PaymentRef::ProviderTxid(txid)
                | PaymentRef::Buyer(Buyer { txid, .. })
                | PaymentRef::Renewal(RenewalRef { txid, .. }),
            ) => {
                let found = conn.payments().tills_of_txid(shop.provider, txid).await?;
                return Ok(match found.first() {
                    Some(first) if !found.contains(&shop.till) => *first,
                    _ => shop.till,
                });
            }
            None => return Ok(shop.till),
        };
        match found {
            Ok(Some(payment)) if payment.provider.as_str() == shop.provider => Ok(payment.till),
            Ok(_) | Err(StoreError::NotFound(_)) => Ok(shop.till),
            Err(err) => Err(err.into()),
        }
    }

    pub(super) async fn verify(
        &self,
        provider: &dyn PaymentProvider,
        addressed: Till,
        request: &WebhookRequest,
    ) -> ServiceResult<Result<Verified, PaymentError>> {
        let registry = self.services.payments();
        let id = provider.id();
        let mut tills = vec![addressed];
        tills.extend(registry.tills(id).into_iter().filter(|t| *t != addressed));
        tills.retain(|till| registry.accepts_webhooks(Shop::new(id, *till)));
        let mut refused = None;
        for till in tills {
            let shop = Shop::new(id, till);
            match provider
                .parse_webhook(&registry.config(shop), request)
                .await
            {
                Ok(outcome) => {
                    return Ok(Ok(self.own_keys(provider, shop, outcome, request).await?));
                }
                Err(err) => {
                    let silent = matches!(err, PaymentError::Transport(_))
                        && matches!(refused, Some(PaymentError::BadSignature));
                    if silent || refused.is_none() {
                        refused = Some(err);
                    }
                }
            }
        }
        Ok(Err(refused.unwrap_or(PaymentError::BadSignature)))
    }

    async fn own_keys(
        &self,
        provider: &dyn PaymentProvider,
        shop: Shop<'_>,
        outcome: WebhookOutcome,
        request: &WebhookRequest,
    ) -> ServiceResult<Verified> {
        let registry = self.services.payments();
        let verified = Verified {
            till: shop.till,
            outcome,
        };
        if registry.tills(shop.provider).len() == 1 {
            return Ok(verified);
        }
        let owner = self.owner_till(shop, &verified.outcome).await?;
        let own = Shop::new(shop.provider, owner);
        if owner == shop.till || !registry.accepts_webhooks(own) {
            return Ok(verified);
        }
        match provider.parse_webhook(&registry.config(own), request).await {
            Ok(again) if self.owner_till(own, &again).await? == owner => Ok(Verified {
                till: owner,
                outcome: again,
            }),
            _ => Ok(verified),
        }
    }
}
