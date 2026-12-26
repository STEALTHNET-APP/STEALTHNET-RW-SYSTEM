use super::payments::price;
use super::status::{email_of, live};
use super::turns::Turns;
use super::{AppApi, AppError, AppResult, CodeSent, Refusal, stamp};
use crate::auth::RequestMeta;
use crate::clients::{DELIVERY_UNDERWAY, SUBSCRIPTION_APPEARED, payment_underway};
use crate::email_change::{
    APP_CODE_REQUIRED, CURRENT_CODE_REQUIRED, EmailProof, EmailProofInput, PASSWORD_INVALID,
    PASSWORD_REQUIRED, ProofFor, confirmed_email,
};
use crate::error::ServiceError;
use crate::limits::rules;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Number;
use sn_domain::access::ClientPrincipal;
use sn_domain::client::{Identity, IdentityKind};
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::money::Money;
use sn_domain::subscription::Subscription;
use sn_store::{Db, StoreError};
use std::sync::Arc;
use std::time::Duration;

const TURN: Duration = Duration::from_secs(20);

#[derive(Debug, Default)]
pub(crate) struct DeleteGate {
    turns: Turns<ClientId>,
}

impl DeleteGate {
    async fn turn(&self, client_id: ClientId) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        let slot = Arc::clone(&self.turns.slot(client_id));
        tokio::time::timeout(TURN, slot.lock_owned()).await.ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfirmBy {
    Confirm,
    Password,
    EmailCode,
    AppCode,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeletionTerms {
    pub confirm_by: ConfirmBy,
    pub email: Option<String>,
    pub telegram_linked: bool,
    #[serde(serialize_with = "stamp::option::serialize")]
    pub subscription_expires_at: Option<DateTime<Utc>>,
    pub autorenew: bool,
    pub balance: Number,
    pub currency: &'static str,
}

#[derive(Debug, Clone, Default)]
pub struct DeletionRequest {
    pub confirm: bool,
    pub password: Option<String>,
    pub code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deletion {
    Deleted,
    CodeSent(CodeSent),
}

fn payment_in_progress() -> Refusal {
    Refusal::of(
        409,
        "payment_in_progress",
        "Оплата ещё обрабатывается. Повторите удаление через минуту.",
        "A payment is still being processed. Try deleting the account again in a minute.",
    )
}

fn renewal_active() -> Refusal {
    Refusal::of(
        409,
        "renewal_active",
        "Не получилось отключить автопродление. Напишите в поддержку, чтобы удалить аккаунт.",
        "Auto-renewal could not be turned off. Contact support to delete the account.",
    )
}

fn unconfirmed(err: ServiceError) -> AppError {
    let code = match &err {
        ServiceError::Rejected { code, .. } => *code,
        _ => return err.into(),
    };
    match code {
        PASSWORD_REQUIRED => Refusal::of(
            400,
            "password_required",
            "Введите пароль, чтобы удалить аккаунт.",
            "Enter your password to delete the account.",
        ),
        PASSWORD_INVALID => Refusal::of(
            400,
            "wrong_password",
            "Пароль не подошёл.",
            "The password is wrong.",
        ),
        APP_CODE_REQUIRED | CURRENT_CODE_REQUIRED => Refusal::of(
            400,
            "code_required",
            "Введите код, чтобы удалить аккаунт.",
            "Enter the code to delete the account.",
        ),
        _ => return err.into(),
    }
    .into()
}

fn linked(identities: &[Identity], kind: IdentityKind) -> bool {
    identities.iter().any(|identity| identity.kind == kind)
}

impl AppApi<'_> {
    pub async fn deletion_terms(&self, principal: &ClientPrincipal) -> AppResult<DeletionTerms> {
        let client_id = principal.client_id;
        let confirm_by = self.confirm_by(client_id).await?;
        let now = self.services.now();
        let currency = self.services.settings().currency;
        let mut conn = self.services.store().conn().await?;
        let identities = conn.clients().identities(client_id).await?;
        let subscriptions = open_subscriptions(&mut conn, client_id).await?;
        let summary = conn
            .clients()
            .delete_summary(&[client_id], now, currency)
            .await?;
        Ok(DeletionTerms {
            confirm_by,
            email: email_of(&identities).map(str::to_string),
            telegram_linked: linked(&identities, IdentityKind::Telegram),
            subscription_expires_at: subscriptions
                .iter()
                .filter(|subscription| live(subscription, now))
                .filter_map(|subscription| subscription.mirror.expire_at)
                .max(),
            autorenew: summary.autorenew > 0 || subscriptions.iter().any(|s| s.autorenew.enabled),
            balance: price(Money::new(summary.balance_minor, currency)),
            currency: currency.code(),
        })
    }

    async fn confirm_by(&self, client_id: ClientId) -> AppResult<ConfirmBy> {
        match self.services.auth().email_proof(client_id).await? {
            Some(EmailProof::Totp) => return Ok(ConfirmBy::AppCode),
            Some(EmailProof::Password) => return Ok(ConfirmBy::Password),
            None => {}
        }
        if !self.services.mail().available() {
            return Ok(ConfirmBy::Confirm);
        }
        let mut conn = self.services.store().conn().await?;
        Ok(match confirmed_email(&mut conn, client_id).await? {
            Some(_) => ConfirmBy::EmailCode,
            None => ConfirmBy::Confirm,
        })
    }

    pub async fn delete_account(
        &self,
        principal: &ClientPrincipal,
        request: &DeletionRequest,
        meta: &RequestMeta,
    ) -> AppResult<Deletion> {
        let client_id = principal.client_id;
        self.pace(rules::APP_DELETE_CLIENT, &client_id.to_string())
            .await?;
        let Some(_turn) = self.services.delete_gate().turn(client_id).await else {
            tracing::warn!(client = %client_id, "удаление аккаунта из приложения ждёт очереди дольше 20 секунд");
            return Err(Refusal::vpn_unavailable().into());
        };
        if self.account_gone(client_id).await? {
            return Ok(Deletion::Deleted);
        }
        let confirm_by = self.confirm_by(client_id).await?;
        if confirm_by == ConfirmBy::Confirm && !request.confirm {
            return Err(Refusal::invalid_request(&["confirm"]).into());
        }
        self.may_be_deleted(client_id).await?;
        if confirm_by == ConfirmBy::EmailCode && blank(&request.code) {
            let sent = self
                .services
                .auth()
                .email_proof_start_for(ProofFor::AccountDelete, principal, meta)
                .await?;
            return Ok(Deletion::CodeSent(CodeSent {
                email: sent.email,
                expires_at: sent.expires_at,
            }));
        }
        if confirm_by != ConfirmBy::Confirm {
            let proof = EmailProofInput {
                password: request.password.as_deref(),
                code: request.code.as_deref(),
            };
            self.services
                .auth()
                .check_proof_for(ProofFor::AccountDelete, principal, proof)
                .await
                .map_err(unconfirmed)?;
        }
        self.measure_free(client_id).await;
        match self.services.clients().delete_own(client_id).await {
            Ok(()) => Ok(Deletion::Deleted),
            Err(err) if matches!(err.code(), DELIVERY_UNDERWAY | SUBSCRIPTION_APPEARED) => {
                Err(payment_in_progress().into())
            }
            Err(ServiceError::NotFound(_) | ServiceError::Store(StoreError::NotFound(_))) => {
                if self.account_gone(client_id).await? {
                    Ok(Deletion::Deleted)
                } else {
                    Err(renewal_active().into())
                }
            }
            Err(err) => Err(err.into()),
        }
    }

    async fn account_gone(&self, client_id: ClientId) -> AppResult<bool> {
        let mut conn = self.services.store().conn().await?;
        match conn.clients().get(client_id).await {
            Ok(_) => Ok(false),
            Err(StoreError::NotFound(_)) => Ok(true),
            Err(err) => Err(err.into()),
        }
    }

    async fn may_be_deleted(&self, client_id: ClientId) -> AppResult<()> {
        let (subscriptions, in_remna) = {
            let mut conn = self.services.store().conn().await?;
            if conn.clients().get(client_id).await?.is_blocked() {
                return Err(Refusal::blocked().into());
            }
            if payment_underway(&mut conn, client_id, self.services.now()).await? {
                return Err(payment_in_progress().into());
            }
            let subscriptions = open_subscriptions(&mut conn, client_id).await?;
            let free = conn.app_free().get(client_id).await?;
            let in_remna = subscriptions.iter().any(|s| s.remna.is_some())
                || free.is_some_and(|row| row.remna.is_some());
            let ids: Vec<SubscriptionId> = subscriptions.iter().map(|s| s.id).collect();
            (ids, in_remna)
        };
        for subscription in subscriptions {
            match self
                .services
                .renewals()
                .ensure_cancellable(subscription)
                .await
            {
                Err(ServiceError::NotFound(_)) => return Err(renewal_active().into()),
                checked => checked?,
            }
        }
        if in_remna {
            self.services.remna()?.internal_squads().await?;
        }
        Ok(())
    }
}

fn blank(value: &Option<String>) -> bool {
    value.as_deref().is_none_or(|value| value.trim().is_empty())
}

async fn open_subscriptions(db: &mut impl Db, client_id: ClientId) -> AppResult<Vec<Subscription>> {
    Ok(db
        .subscriptions()
        .by_client(client_id)
        .await?
        .into_iter()
        .filter(|subscription| subscription.ended_at.is_none())
        .collect())
}
