use crate::Actor;
use crate::auth::{
    Auth, ClientLogin, MAX_PASSWORD_LEN, MIN_PASSWORD_LEN, RequestMeta, hash_password_async,
};
use crate::email_change::{EmailPending, EmailProofInput, EmailTake};
use crate::error::{ServiceError, ServiceResult};
use crate::limits::rules;
use crate::login::issue_session_scoped;
use crate::telegram_link::TelegramLinkStart;
use crate::two_factor::{CabinetLogin, cabinet_session_as};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sn_domain::access::{ClientChannel, ClientPrincipal};
use sn_domain::client::IdentityKind;
use sn_domain::ids::ClientId;
use sn_store::{Db, SessionScope, Tx};

pub const SOURCE_SOFTWARE: &str = "stealthnet_software";
pub const LINK_SESSION_MINUTES: i64 = 60;
pub const LINK_REQUIRED: &str = "auth.link_required";
pub const WRONG: &str = "access_code.wrong";
pub const NOT_LINKED: &str = "access_code.not_linked";
pub const PASSWORD_NEEDED: &str = "access_code.password_needed";
pub const OFF: &str = "access_code.off";
pub const LOGIN_AUDIT: &str = "client.access_code_login";
pub const SPENT_AUDIT: &str = "client.access_code_spent";

const ALPHABET: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const HASH_CONTEXT: &str = "stealthnet:client-code:v1:";
const MAX_INPUT: usize = 100;
const LENGTH: usize = 20;
const HASH_LEN: usize = 32;

pub fn normalize(raw: &str) -> Option<String> {
    if raw.len() > MAX_INPUT {
        return None;
    }
    let normalized: String = raw
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let code = normalized.strip_prefix("SN")?;
    (code.len() == LENGTH && code.bytes().all(|b| ALPHABET.contains(&b))).then_some(normalized)
}

pub fn code_hash(raw: &str) -> Option<[u8; HASH_LEN]> {
    let code = normalize(raw)?;
    Some(Sha256::digest(format!("{HASH_CONTEXT}{code}").as_bytes()).into())
}

pub fn stored_hash(raw: &str) -> Option<Vec<u8>> {
    let hex_part = raw.trim().strip_prefix("\\x")?;
    let bytes = hex::decode(hex_part).ok()?;
    (bytes.len() == HASH_LEN).then_some(bytes)
}

fn wrong() -> ServiceError {
    ServiceError::rejected(WRONG, "Код не подошёл. Проверьте его и введите ещё раз")
}

fn off() -> ServiceError {
    ServiceError::rejected(OFF, "Вход по коду доступа выключен")
}

fn not_linked() -> ServiceError {
    ServiceError::rejected(NOT_LINKED, "Сначала привяжите Telegram или почту")
}

fn password_needed() -> ServiceError {
    ServiceError::rejected(
        PASSWORD_NEEDED,
        format!(
            "Придумайте пароль для входа: от {MIN_PASSWORD_LEN} до {MAX_PASSWORD_LEN} символов"
        ),
    )
}

pub(crate) async fn spend(
    tx: &mut Tx,
    client_id: ClientId,
    now: DateTime<Utc>,
    via: &str,
) -> ServiceResult<u64> {
    let done = sqlx::query(
        "UPDATE client_access_codes SET used_at = $2 WHERE client_id = $1 AND used_at IS NULL",
    )
    .bind(client_id.0)
    .bind(now)
    .execute(tx.conn())
    .await?;
    let spent = done.rows_affected();
    if spent > 0 {
        tx.audit()
            .record(&Actor::Client(client_id).audit(
                SPENT_AUDIT,
                "client",
                Some(client_id.0),
                serde_json::json!({ "via": via }),
            ))
            .await?;
    }
    Ok(spent)
}

pub async fn waiting(db: &mut impl Db, client_id: ClientId) -> ServiceResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM client_access_codes WHERE client_id = $1 AND used_at IS NULL)",
    )
    .bind(client_id.0)
    .fetch_one(db.conn())
    .await?)
}

async fn any_waiting(db: &mut impl Db) -> ServiceResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM client_access_codes a JOIN clients c ON c.id = a.client_id \
         WHERE a.used_at IS NULL AND c.deleted_at IS NULL)",
    )
    .fetch_one(db.conn())
    .await?)
}

fn password_fits(password: &str) -> bool {
    let length = password.chars().count();
    (MIN_PASSWORD_LEN..=MAX_PASSWORD_LEN).contains(&length)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LinkOptions {
    pub telegram: bool,
    pub email: bool,
    pub password: bool,
}

impl<'a> Auth<'a> {
    fn access_codes_on(&self) -> bool {
        let access = self.services.settings().client_access;
        access.site_login && access.access_codes
    }

    pub async fn access_codes_offered(&self) -> ServiceResult<bool> {
        if !self.access_codes_on() {
            return Ok(false);
        }
        let mut conn = self.services.store().conn().await?;
        any_waiting(&mut conn).await
    }

    async fn signs_in(&self, db: &mut impl Db, client_id: ClientId) -> ServiceResult<bool> {
        let identities = db.clients().identities(client_id).await?;
        let oauth = self.services.oauth().availability();
        let mut email = false;
        for identity in &identities {
            match identity.kind {
                IdentityKind::Telegram => {
                    if self.services.telegram_links().bot(db).await?.is_some() {
                        return Ok(true);
                    }
                }
                IdentityKind::Email => email = true,
                IdentityKind::Google if oauth.google => return Ok(true),
                IdentityKind::Apple if oauth.apple => return Ok(true),
                IdentityKind::Yandex if oauth.yandex => return Ok(true),
                IdentityKind::Clerk if oauth.clerk => return Ok(true),
                IdentityKind::Google
                | IdentityKind::Apple
                | IdentityKind::Yandex
                | IdentityKind::Clerk => {}
            }
        }
        if !email {
            return Ok(false);
        }
        if self.services.mail().code_login() {
            return Ok(true);
        }
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM client_passwords WHERE client_id = $1 AND NOT must_change)",
        )
        .bind(client_id.0)
        .fetch_one(db.conn())
        .await?)
    }

    pub async fn access_code_login(
        &self,
        code: &str,
        meta: &RequestMeta,
    ) -> ServiceResult<CabinetLogin> {
        self.site_open()?;
        if !self.services.settings().client_access.access_codes {
            return Err(off());
        }
        self.services
            .limits()
            .hit_ip(rules::ACCESS_CODE_IP, meta.ip.as_deref())
            .await?;
        let hash = code_hash(code).ok_or_else(wrong)?;
        let now = self.services.now();
        let mut tx = self.services.store().begin().await?;
        let owner: Option<i64> = sqlx::query_scalar(
            "SELECT a.client_id FROM client_access_codes a JOIN clients c ON c.id = a.client_id \
             WHERE a.code_hash = $1 AND a.used_at IS NULL AND c.deleted_at IS NULL",
        )
        .bind(&hash[..])
        .fetch_optional(tx.conn())
        .await?;
        let client_id = ClientId(owner.ok_or_else(wrong)?);
        let client = tx.clients().lock(client_id).await?;
        if client.is_blocked() {
            return Err(ServiceError::Forbidden);
        }
        let signs_in = self.signs_in(&mut tx, client_id).await?;
        if signs_in {
            spend(&mut tx, client_id, now, "login").await?;
        }
        let mut entry = Actor::Client(client_id).audit(
            LOGIN_AUDIT,
            "client",
            Some(client_id.0),
            serde_json::json!({ "channel": ClientChannel::Cabinet, "link": !signs_in }),
        );
        entry.ip = meta.ip.clone();
        tx.audit().record(&entry).await?;
        let scope = if signs_in {
            SessionScope::Full
        } else {
            SessionScope::LinkLogin
        };
        let login = cabinet_session_as(&mut tx, client_id, now, meta, false, scope).await?;
        tx.commit().await?;
        Ok(login)
    }

    async fn linking(&self, principal: &ClientPrincipal) -> ServiceResult<()> {
        let session = principal.session_id.ok_or(ServiceError::Forbidden)?;
        if principal.channel != ClientChannel::Cabinet || !self.link_login_pending(session).await? {
            return Err(ServiceError::Forbidden);
        }
        Ok(())
    }

    pub async fn access_link_options(
        &self,
        principal: &ClientPrincipal,
    ) -> ServiceResult<LinkOptions> {
        self.linking(principal).await?;
        let mut conn = self.services.store().conn().await?;
        let identities = conn.clients().identities(principal.client_id).await?;
        let telegram = !identities.iter().any(|i| i.kind == IdentityKind::Telegram)
            && self
                .services
                .telegram_links()
                .bot(&mut conn)
                .await?
                .is_some();
        let mail = self.services.mail();
        let email = mail.available();
        Ok(LinkOptions {
            telegram,
            email,
            password: email && !mail.code_login(),
        })
    }

    pub async fn access_link_telegram(
        &self,
        principal: &ClientPrincipal,
        meta: &RequestMeta,
    ) -> ServiceResult<TelegramLinkStart> {
        self.linking(principal).await?;
        self.services
            .telegram_links()
            .start_linking(principal, meta)
            .await
    }

    fn link_password<'p>(&self, password: Option<&'p str>) -> ServiceResult<Option<&'p str>> {
        if self.services.mail().code_login() {
            return Ok(None);
        }
        match password.filter(|p| password_fits(p)) {
            Some(password) => Ok(Some(password)),
            None => Err(password_needed()),
        }
    }

    pub async fn access_link_email(
        &self,
        principal: &ClientPrincipal,
        email: &str,
        password: Option<&str>,
        meta: &RequestMeta,
    ) -> ServiceResult<EmailPending> {
        self.linking(principal).await?;
        self.link_password(password)?;
        self.email_change_start_with(principal, email, EmailProofInput::default(), meta, true)
            .await
    }

    pub async fn access_link_email_confirm(
        &self,
        principal: &ClientPrincipal,
        email: &str,
        code: &str,
        password: Option<&str>,
        meta: &RequestMeta,
    ) -> ServiceResult<()> {
        self.linking(principal).await?;
        let hash = match self.link_password(password)? {
            Some(password) => {
                self.services
                    .limits()
                    .hit(rules::CLIENT_SECURITY, &principal.client_id.to_string())
                    .await?;
                Some(hash_password_async(password).await?)
            }
            None => None,
        };
        let take = EmailTake {
            empty_owner: true,
            password_hash: hash.as_deref(),
        };
        self.email_change_confirm_with(principal, email, code, meta, take)
            .await?;
        Ok(())
    }

    pub async fn access_code_finish(
        &self,
        principal: &ClientPrincipal,
        meta: &RequestMeta,
    ) -> ServiceResult<ClientLogin> {
        self.linking(principal).await?;
        let session = principal.session_id.ok_or(ServiceError::Forbidden)?;
        let client_id = principal.client_id;
        let now = self.services.now();
        let mut tx = self.services.store().begin().await?;
        let client = tx.clients().lock(client_id).await?;
        if client.is_blocked() {
            return Err(ServiceError::Forbidden);
        }
        if !self.signs_in(&mut tx, client_id).await? {
            return Err(not_linked());
        }
        spend(&mut tx, client_id, now, "link").await?;
        sqlx::query(
            "UPDATE client_sessions SET revoked_at = $2 WHERE id = $1 AND revoked_at IS NULL",
        )
        .bind(session)
        .bind(now)
        .execute(tx.conn())
        .await?;
        let login =
            issue_session_scoped(&mut tx, client_id, now, meta, false, SessionScope::Full).await?;
        tx.commit().await?;
        Ok(login)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "SN-7K4M-Q2XD-9HPA-RT6W-ZC3B";
    const HASH: &str = "1ecd41881a130ef3f86fe233e14c120536ab97d1de6e0b1979bd9a6800c74373";

    #[test]
    fn хеш_кода_совпадает_со_старой_панелью() {
        assert_eq!(hex::encode(code_hash(CODE).unwrap()), HASH);
    }

    #[test]
    fn регистр_пробелы_и_дефисы_не_важны() {
        let expected = code_hash(CODE).unwrap();
        for variant in [
            "sn-7k4m-q2xd-9hpa-rt6w-zc3b",
            "SN7K4MQ2XD9HPART6WZC3B",
            " SN 7K4M Q2XD 9HPA RT6W ZC3B ",
            "sn-7K4M-q2xd-9HPA-rt6w-ZC3B\n",
        ] {
            assert_eq!(code_hash(variant), Some(expected), "{variant}");
        }
    }

    #[test]
    fn чужие_строки_кодом_не_считаются() {
        for value in [
            "",
            "SN-1234",
            "123456",
            "SN-OOOO-OOOO-OOOO-OOOO-OOOO",
            "SN-IIII-LLLL-UUUU-0000-0000",
            "SN-7K4M-Q2XD-9HPA-RT6W-ZC3B-1",
            "XX-7K4M-Q2XD-9HPA-RT6W-ZC3B",
            "SN-１２３４-１２３４-１２３４-１２３４-１２３４",
            &format!("SN-7K4M-Q2XD-9HPA-RT6W-ZC3B{}", " ".repeat(80)),
        ] {
            assert!(code_hash(value).is_none(), "{value:?}");
        }
    }

    #[test]
    fn хеш_из_копии_базы_читается_только_целиком() {
        let hash = code_hash(CODE).unwrap();
        let raw = format!("\\x{}", hex::encode(hash));
        assert_eq!(stored_hash(&raw), Some(hash.to_vec()));
        assert_eq!(stored_hash(&raw[..raw.len() - 2]), None);
        assert_eq!(stored_hash(&hex::encode(hash)), None);
        assert_eq!(stored_hash("\\xzz"), None);
    }

    #[test]
    fn пароль_проверяется_по_длине() {
        assert!(!password_fits("короткий"));
        assert!(password_fits("достаточно-длинный"));
        assert!(!password_fits(&"п".repeat(MAX_PASSWORD_LEN + 1)));
    }
}
