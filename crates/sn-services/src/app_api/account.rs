use super::status::email_of;
use super::{AppApi, AppResult, AppSession, AppStatus, DeviceId, Refusal, Registration};
use crate::auth::{ClientLogin, RequestMeta, hash_password_async};
use crate::email_change::{EmailProofInput, EmailTake};
use crate::limits::{address_key, rules};
use crate::login::code_values;
use crate::two_factor::CabinetLogin;
use chrono::{DateTime, Utc};
use sn_domain::access::ClientPrincipal;
use sn_domain::client::{IdentityKind, normalize_identity};
use sn_domain::ids::ClientId;
use sn_domain::mail_letters::LetterId;
use sn_store::{AppDeviceInfo, Db, SessionChannel};

const PASSWORD: std::ops::RangeInclusive<usize> = 10..=256;

#[derive(Debug, Clone, Default)]
pub struct LoginRequest {
    pub email: String,
    pub password: Option<String>,
    pub code: Option<String>,
    pub device_id: Option<String>,
    pub info: AppDeviceInfo,
}

#[derive(Debug, Clone)]
pub struct SignIn {
    pub status: AppStatus,
    pub login: ClientLogin,
    pub device: Option<Registration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeSent {
    pub email: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub enum AccountLogin {
    Entered(Box<SignIn>),
    CodeSent(CodeSent),
}

pub(super) fn filled(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn address(raw: &str) -> AppResult<String> {
    normalize_identity(IdentityKind::Email, raw).map_err(|_| Refusal::email_invalid().into())
}

fn password_fits(password: &str) -> bool {
    PASSWORD.contains(&password.chars().count())
}

pub(super) fn device_of(raw: Option<&str>) -> AppResult<Option<DeviceId>> {
    match raw {
        Some(raw) => Ok(Some(
            DeviceId::parse(raw).ok_or_else(Refusal::invalid_device_id)?,
        )),
        None => Ok(None),
    }
}

impl AppApi<'_> {
    pub async fn account_login(
        &self,
        request: &LoginRequest,
        meta: &RequestMeta,
    ) -> AppResult<AccountLogin> {
        let device = device_of(filled(&request.device_id))?;
        self.pace(rules::APP_LOGIN_IP, &address_key(meta.ip.as_deref()))
            .await?;
        let email = address(&request.email)?;
        self.pace(rules::APP_LOGIN_ADDRESS, &email).await?;
        let auth = self.services.auth();
        let login = if self.services.mail().code_login() {
            match filled(&request.code) {
                None => {
                    return Ok(AccountLogin::CodeSent(
                        self.send_login_code(&email, meta).await?,
                    ));
                }
                Some(code) => {
                    if self.known_account(&email).await?.is_none() {
                        return Err(Refusal::code_invalid().into());
                    }
                    auth.email_login_verify(&email, code, meta).await?
                }
            }
        } else {
            let password = request
                .password
                .as_deref()
                .filter(|password| !password.is_empty())
                .ok_or_else(|| Refusal::invalid_request(&["password"]))?;
            auth.email_password_login(&email, password, meta).await?
        };
        self.enter(login, device, &request.info)
            .await
            .map(|entered| AccountLogin::Entered(Box::new(entered)))
    }

    async fn known_account(&self, email: &str) -> AppResult<Option<ClientId>> {
        let mut conn = self.services.store().conn().await?;
        let found = conn
            .clients()
            .find_by_identity(IdentityKind::Email, email)
            .await?;
        Ok(found
            .filter(|client| !client.is_blocked())
            .map(|client| client.id))
    }

    async fn send_login_code(&self, email: &str, meta: &RequestMeta) -> AppResult<CodeSent> {
        let auth = self.services.auth();
        auth.site_open()?;
        let mail = self.services.mail();
        if !mail.available() {
            return Err(Refusal::mail_unavailable().into());
        }
        let limits = self.services.limits();
        limits
            .hit_ip(limits.email_start(), meta.ip.as_deref())
            .await?;
        limits.hit(rules::EMAIL_START_ADDRESS, email).await?;
        limits
            .letters_sent(crate::login::LOGIN_LETTERS, mail.codes_per_hour())
            .await?;
        let known = self.known_account(email).await?;
        let (code, start) = auth.issue_email_code(email, meta).await?;
        if known.is_some() {
            self.services
                .letters()
                .send(LetterId::LoginCode, &start.email, code_values(code))
                .await?;
        }
        Ok(CodeSent {
            email: start.email,
            expires_at: start.expires_at,
        })
    }

    pub async fn second_step(
        &self,
        challenge: &str,
        code: &str,
        device_id: Option<&str>,
        info: &AppDeviceInfo,
        meta: &RequestMeta,
    ) -> AppResult<SignIn> {
        let device = device_of(device_id)?;
        self.pace(rules::APP_LOGIN_IP, &address_key(meta.ip.as_deref()))
            .await?;
        let login = self
            .services
            .auth()
            .cabinet_totp_login(challenge, code, meta)
            .await?;
        self.enter(CabinetLogin::Session(login), device, info).await
    }

    async fn enter(
        &self,
        login: CabinetLogin,
        device: Option<DeviceId>,
        info: &AppDeviceInfo,
    ) -> AppResult<SignIn> {
        let login = match login {
            CabinetLogin::Session(login) => login,
            CabinetLogin::TotpRequired(challenge) => {
                return Err(Refusal::two_factor(&challenge.challenge, challenge.expires_at).into());
            }
        };
        if let Some(session) = login.principal.session_id
            && self
                .services
                .auth()
                .password_change_pending(session)
                .await?
        {
            self.services.auth().client_logout(&login.token).await?;
            return Err(Refusal::password_change_required().into());
        }
        let client_id = login.principal.client_id;
        let registration = match &device {
            Some(device) => Some(self.register(client_id.into(), device, info).await?),
            None => None,
        };
        let status = self.status(client_id, device.as_ref()).await?;
        Ok(SignIn {
            status,
            login,
            device: registration,
        })
    }

    pub async fn register_account(
        &self,
        principal: &ClientPrincipal,
        email: &str,
        password: Option<&str>,
        meta: &RequestMeta,
    ) -> AppResult<CodeSent> {
        let client_id = principal.client_id;
        {
            let mut conn = self.services.store().conn().await?;
            let identities = conn.clients().identities(client_id).await?;
            let known = conn.app_devices().by_client(client_id).await?;
            if known.is_none() || email_of(&identities).is_some() {
                return Err(Refusal::already_account().into());
            }
        }
        let email = address(email)?;
        let password = password.filter(|password| !password.is_empty());
        let by_password = !self.services.mail().code_login();
        let hash = match password {
            Some(password) if password_fits(password) => Some(hash_password_async(password).await?),
            None if !by_password => None,
            _ => return Err(Refusal::password_invalid().into()),
        };
        let pending = self
            .services
            .auth()
            .email_change_start_with(principal, &email, EmailProofInput::default(), meta, true)
            .await?;
        let mut conn = self.services.store().conn().await?;
        conn.app_devices()
            .await_email(client_id, &pending.email, hash.as_deref())
            .await?;
        Ok(CodeSent {
            email: pending.email,
            expires_at: pending.expires_at,
        })
    }

    pub async fn confirm_account(
        &self,
        principal: &ClientPrincipal,
        code: &str,
        device: Option<&DeviceId>,
        meta: &RequestMeta,
    ) -> AppResult<AppStatus> {
        let client_id = principal.client_id;
        let (record, has_email) = {
            let mut conn = self.services.store().conn().await?;
            let identities = conn.clients().identities(client_id).await?;
            (
                conn.app_devices().by_client(client_id).await?,
                email_of(&identities).is_some(),
            )
        };
        if has_email {
            return Err(Refusal::already_account().into());
        }
        let waiting = record
            .as_ref()
            .and_then(|record| record.pending_email.as_deref().zip(Some(record)));
        let Some((email, record)) = waiting else {
            return Err(Refusal::code_invalid().into());
        };
        self.services
            .auth()
            .email_change_confirm_with(
                principal,
                email,
                code,
                meta,
                EmailTake {
                    empty_owner: true,
                    password_hash: record.pending_password_hash.as_deref(),
                },
            )
            .await?;
        {
            let mut conn = self.services.store().conn().await?;
            conn.app_devices().forget_email(client_id).await?;
        }
        self.status(client_id, device).await
    }

    pub async fn reset_password(&self, email: &str, meta: &RequestMeta) -> AppResult<CodeSent> {
        self.pace(rules::APP_LOGIN_IP, &address_key(meta.ip.as_deref()))
            .await?;
        let email = address(email)?;
        let start = self.services.auth().email_reset_start(&email, meta).await?;
        Ok(CodeSent {
            email: start.email,
            expires_at: start.expires_at,
        })
    }

    pub async fn confirm_password(
        &self,
        request: &LoginRequest,
        meta: &RequestMeta,
    ) -> AppResult<SignIn> {
        let device = device_of(filled(&request.device_id))?;
        self.pace(rules::APP_LOGIN_IP, &address_key(meta.ip.as_deref()))
            .await?;
        let email = address(&request.email)?;
        let code = filled(&request.code).ok_or_else(Refusal::code_invalid)?;
        let password = request
            .password
            .as_deref()
            .filter(|password| password_fits(password))
            .ok_or_else(Refusal::password_invalid)?;
        let login = self
            .services
            .auth()
            .email_reset_confirm(&email, code, password, meta)
            .await?;
        self.enter(login, device, &request.info).await
    }

    pub async fn refresh(
        &self,
        session: &AppSession,
        meta: &RequestMeta,
    ) -> AppResult<ClientLogin> {
        let principal = &session.principal;
        self.pace(rules::APP_TOKEN_CLIENT, &principal.client_id.to_string())
            .await?;
        let login = match session.key {
            Some(key) => self.refresh_key(principal.client_id, key, meta).await?,
            None => {
                self.services
                    .auth()
                    .client_session_for(principal.client_id, SessionChannel::Cabinet, meta, false)
                    .await?
            }
        };
        if let Some(session) = principal.session_id {
            let mut conn = self.services.store().conn().await?;
            conn.sessions()
                .shorten_client(session, self.services.now() + super::OLD_TOKEN_LIVES)
                .await?;
        }
        Ok(login)
    }
}
