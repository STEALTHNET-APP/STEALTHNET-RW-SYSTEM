use super::{PaymentInbox, REFUND_REQUESTED_AUDIT, RefundCommand, RefundStep, bonus};
use crate::Actor;
use crate::error::ServiceResult;
use sn_domain::payment::RefundSubscriptionAction;
use sn_modules::{PaymentRefund, PaymentRefunded, RefundBy};
use sn_store::{Db, Tx, audit_entity};

impl PaymentInbox<'_> {
    pub async fn refund_in(
        &self,
        tx: &mut Tx,
        refund: &PaymentRefund,
    ) -> ServiceResult<PaymentRefunded> {
        let payment = tx.payments().lock(refund.payment_id).await?;
        let command = RefundCommand {
            amount: None,
            method: refund.method,
            subscription_action: RefundSubscriptionAction::Keep,
            reason: refund.reason.clone(),
            key: refund.key,
            outside: refund.outside,
            stop_autorenew: None,
        };
        let (actor, admin) = match refund.by {
            RefundBy::Client(id) => (Actor::Client(id), None),
            RefundBy::Admin(id) => (Actor::Admin(id), Some(id)),
        };
        let (action, details, done) =
            match self.refund_locked(tx, &payment, &command, admin).await? {
                RefundStep::Requested {
                    request_id,
                    amount,
                    provider_refund_id,
                    hold,
                } => (
                    REFUND_REQUESTED_AUDIT,
                    serde_json::json!({
                        "request_id": request_id,
                        "amount": amount,
                        "method": command.method,
                        "subscription_action": command.subscription_action,
                        "provider_refund_id": provider_refund_id,
                        "hold_entry_id": hold,
                    }),
                    PaymentRefunded {
                        amount,
                        pending: true,
                    },
                ),
                RefundStep::Recorded { recorded, amount } => (
                    if command.outside {
                        "payment.refund_outside"
                    } else {
                        "payment.refund"
                    },
                    serde_json::json!({
                        "refund_id": recorded.refund_id,
                        "amount": amount,
                        "bonus": bonus::shown(recorded.bonus_minor, amount),
                        "method": command.method,
                        "subscription_action": command.subscription_action,
                    }),
                    PaymentRefunded {
                        amount,
                        pending: false,
                    },
                ),
            };
        tx.audit()
            .record(&actor.audit(action, audit_entity::PAYMENT, Some(payment.id.0), details))
            .await?;
        Ok(done)
    }
}
