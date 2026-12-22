use super::*;
use sn_modules::catalog::referral;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entered {
    Session(Box<CabinetLogin>),
    Known,
}

fn expired() -> ServiceError {
    rejected(
        "guest_buy.link",
        "Ссылка для входа уже сработала или устарела. Получите письмо ещё раз",
    )
}

impl GuestBuy<'_> {
    pub async fn enter(&self, raw: &str, meta: &RequestMeta) -> ServiceResult<Entered> {
        let token = secret_of(Some(raw)).ok_or_else(expired)?;
        self.services
            .limits()
            .hit_ip(rules::GUEST_ENTER_IP, meta.ip.as_deref())
            .await?;
        let now = self.services.now();
        let mut tx = self.services.store().begin().await?;
        let purchase = tx
            .guest_purchases()
            .by_login(&token_hash(token))
            .await?
            .filter(|found| found.is_open() && found.login_expires_at.is_some_and(|at| at > now))
            .ok_or_else(expired)?;
        let email = purchase.email.clone().ok_or_else(expired)?;
        if tx.clients().get(purchase.client_id).await?.is_blocked() {
            return Err(ServiceError::Forbidden);
        }
        let identity = NewIdentity::new(IdentityKind::Email, &email, true)?;
        if !tx
            .clients()
            .add_identity_if_free(purchase.client_id, &identity)
            .await?
        {
            tx.rollback().await?;
            return Ok(Entered::Known);
        }
        tx.guest_purchases().entered(purchase.id, now).await?;
        let login = cabinet_session(&mut tx, purchase.client_id, now, meta, true).await?;
        crate::remna_contacts::queue(&mut tx, purchase.client_id).await?;
        tx.commit().await?;
        self.credit_referral(&purchase).await;
        Ok(Entered::Session(Box::new(login)))
    }

    async fn credit_referral(&self, purchase: &GuestPurchase) {
        let Some(code) = purchase.referral.as_deref() else {
            return;
        };
        let ctx = self.services.module_context();
        if let Err(err) = referral::guest_entered(&ctx, purchase.client_id, code).await {
            tracing::warn!(client = %purchase.client_id, error = %err, "приглашение после покупки без регистрации не учтено");
        }
    }
}
