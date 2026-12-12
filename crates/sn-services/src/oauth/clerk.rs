use super::protocol::{
    APPLE_HOSTED, APPLE_RELAY, GOOGLE_HOSTED, HTTP, IdClaims, ProtocolError, clean, decoding_key,
};
use jsonwebtoken::{Algorithm, Validation};
use serde::Deserialize;
use sn_domain::client::{IdentityKind, normalize_identity};
use sn_modules::catalog::oauth::Provider;

const LEEWAY_SECONDS: u64 = 30;
const TOKEN_MAX: usize = 8192;

#[derive(Debug, Deserialize)]
struct SessionClaims {
    sub: String,
    #[serde(default)]
    azp: Option<String>,
    #[serde(default)]
    sts: Option<String>,
}

fn origin_of(value: &str) -> &str {
    value.trim().trim_end_matches('/')
}

pub async fn verify_session(
    frontend: &str,
    token: &str,
    origins: &[String],
) -> Result<String, ProtocolError> {
    let token = token.trim();
    if token.is_empty() || token.len() > TOKEN_MAX {
        return Err(ProtocolError::BadToken("нет токена сессии".into()));
    }
    let header = jsonwebtoken::decode_header(token)
        .map_err(|err| ProtocolError::BadToken(format!("заголовок: {err}")))?;
    if header.alg != Algorithm::RS256 {
        return Err(ProtocolError::BadToken(format!(
            "подпись {:?} вместо RS256",
            header.alg
        )));
    }
    let kid = header
        .kid
        .ok_or_else(|| ProtocolError::BadToken("в заголовке нет kid".into()))?;
    let issuer = origin_of(frontend);
    let key = decoding_key(&format!("{issuer}/.well-known/jwks.json"), &kid).await?;
    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_issuer(&[issuer]);
    validation.set_required_spec_claims(&["exp", "iat", "iss", "sub"]);
    validation.validate_nbf = true;
    validation.validate_aud = false;
    validation.leeway = LEEWAY_SECONDS;
    let claims = jsonwebtoken::decode::<SessionClaims>(token, &key, &validation)
        .map_err(|err| ProtocolError::BadToken(err.to_string()))?
        .claims;
    let azp = claims
        .azp
        .as_deref()
        .map(origin_of)
        .filter(|azp| !azp.is_empty())
        .ok_or_else(|| ProtocolError::BadToken("в токене нет azp".into()))?;
    if !origins.iter().any(|allowed| origin_of(allowed) == azp) {
        return Err(ProtocolError::BadToken(format!("чужой azp {azp}")));
    }
    if claims.sts.as_deref() == Some("pending") {
        return Err(ProtocolError::Refused("сессия Clerk ждёт шага".into()));
    }
    normalize_identity(IdentityKind::Clerk, &claims.sub)
        .map_err(|_| ProtocolError::BadToken("sub не похож на пользователя Clerk".into()))
}

#[derive(Debug, Deserialize)]
struct Verification {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    strategy: Option<String>,
}

#[derive(Debug, Deserialize)]
struct EmailAddress {
    id: String,
    email_address: String,
    #[serde(default)]
    verification: Option<Verification>,
}

#[derive(Debug, Deserialize)]
struct User {
    id: String,
    #[serde(default)]
    primary_email_address_id: Option<String>,
    #[serde(default)]
    email_addresses: Vec<EmailAddress>,
    #[serde(default)]
    first_name: Option<String>,
    #[serde(default)]
    last_name: Option<String>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    banned: Option<bool>,
    #[serde(default)]
    locked: Option<bool>,
}

pub fn proven_by(strategy: &str, email: &str) -> bool {
    let Some((_, domain)) = email.rsplit_once('@') else {
        return false;
    };
    match strategy {
        "email_code" | "email_link" | "reset_password_email_code" => true,
        "from_oauth_google" | "from_oauth_token_google" => GOOGLE_HOSTED.contains(&domain),
        "from_oauth_apple" | "from_oauth_token_apple" => {
            APPLE_HOSTED.contains(&domain) || domain == APPLE_RELAY
        }
        _ => false,
    }
}

pub async fn fetch_user(api: &str, secret: &str, user: &str) -> Result<IdClaims, ProtocolError> {
    let response = HTTP
        .get(format!("{}/users/{user}", api.trim_end_matches('/')))
        .bearer_auth(secret)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|err| ProtocolError::Unavailable(err.without_url().to_string()))?;
    let status = response.status();
    if matches!(status.as_u16(), 401 | 403 | 404) {
        return Err(ProtocolError::Refused(format!(
            "пользователь Clerk: ответ {status}"
        )));
    }
    if !status.is_success() {
        return Err(ProtocolError::Unavailable(format!(
            "пользователь Clerk: ответ {status}"
        )));
    }
    let found: User = response
        .json()
        .await
        .map_err(|_| ProtocolError::BadToken("неверный ответ о пользователе Clerk".into()))?;
    if found.id != user {
        return Err(ProtocolError::BadToken(
            "пользователь Clerk не совпал".into(),
        ));
    }
    if found.banned.unwrap_or(false) || found.locked.unwrap_or(false) {
        return Err(ProtocolError::Refused(
            "пользователь Clerk заблокирован".into(),
        ));
    }
    let primary = found
        .primary_email_address_id
        .as_deref()
        .and_then(|id| found.email_addresses.iter().find(|e| e.id == id));
    let email = primary
        .and_then(|e| clean(Some(e.email_address.clone()), 254))
        .map(|e| e.to_lowercase())
        .filter(|e| normalize_identity(IdentityKind::Email, e).is_ok());
    let verification = primary.and_then(|e| e.verification.as_ref());
    let verified =
        email.is_some() && verification.and_then(|v| v.status.as_deref()) == Some("verified");
    let strategy = verification
        .and_then(|v| v.strategy.as_deref())
        .unwrap_or_default();
    let proven = verified && email.as_deref().is_some_and(|e| proven_by(strategy, e));
    tracing::info!(
        email = email.is_some(),
        verified,
        proven,
        strategy,
        "пользователь Clerk получен"
    );
    Ok(IdClaims {
        provider: Provider::Clerk,
        sub: found.id,
        subject_alias: None,
        email,
        email_verified: verified,
        private_email: false,
        hosted_domain: None,
        name: None,
        first_name: clean(found.first_name, 80),
        last_name: clean(found.last_name, 80),
        login: clean(found.username, 64),
        proven,
    })
}
