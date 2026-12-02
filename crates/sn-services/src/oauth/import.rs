use super::*;
use crate::legacy::Source;
use sn_domain::access::AdminRole;

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum YandexNamespace {
    Id,
    Psuid,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct YandexIdentityImport {
    pub source: Source,
    pub legacy_user_id: String,
    pub namespace: YandexNamespace,
    pub subject: String,
    pub oauth_client_id: Option<String>,
    pub verified: bool,
    pub provenance: String,
}

#[derive(Debug, Serialize)]
pub struct YandexIdentityImported {
    pub client_id: ClientId,
    pub imported: bool,
}

fn clean(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn token(value: &str) -> bool {
    clean(value, 128)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn invalid() -> ServiceError {
    ServiceError::rejected(
        "import.yandex_invalid",
        "Нужны проверенный namespace, идентификатор и описание источника; для psuid обязателен исходный OAuth Client ID.",
    )
}

fn conflict() -> ServiceError {
    ServiceError::rejected(
        "import.yandex_conflict",
        "Яндекс уже связан с другим аккаунтом или другим идентификатором. Перенос связи отменён, нужна ручная проверка.",
    )
}

fn subject_of(mapping: &YandexIdentityImport) -> ServiceResult<(&'static str, String)> {
    if !mapping.verified
        || !clean(&mapping.legacy_user_id, 200)
        || !clean(&mapping.provenance, 1000)
    {
        return Err(invalid());
    }
    let (namespace, value) = match mapping.namespace {
        YandexNamespace::Id
            if clean(&mapping.subject, 128)
                && mapping.subject.bytes().all(|b| b.is_ascii_digit())
                && mapping.oauth_client_id.is_none() =>
        {
            ("id", format!("id:{}", mapping.subject))
        }
        YandexNamespace::Psuid if token(&mapping.subject) => {
            let client = mapping
                .oauth_client_id
                .as_deref()
                .filter(|v| token(v))
                .ok_or_else(invalid)?;
            ("psuid", format!("psuid:{client}:{}", mapping.subject))
        }
        _ => return Err(invalid()),
    };
    if value.len() > 255 {
        return Err(invalid());
    }
    Ok((namespace, value))
}

impl OauthOps<'_> {
    pub async fn import_yandex_identity(
        &self,
        actor: &Actor,
        mapping: &YandexIdentityImport,
    ) -> ServiceResult<YandexIdentityImported> {
        let Actor::Admin(admin) = actor else {
            return Err(ServiceError::Forbidden);
        };
        let mut tx = self.services.store().begin().await?;
        let record = tx.admins().get(*admin).await?;
        if record.role != AdminRole::Owner || record.disabled_at.is_some() {
            return Err(ServiceError::Forbidden);
        }
        let (namespace, value) = subject_of(mapping)?;
        let client_id: Option<i64> = sqlx::query_scalar(
            "SELECT new_id FROM legacy_ids WHERE entity = $1 AND old_id = $2 FOR UPDATE",
        )
        .bind(mapping.source.entity("client"))
        .bind(&mapping.legacy_user_id)
        .fetch_optional(tx.conn())
        .await?;
        let client_id = ClientId(client_id.ok_or_else(|| {
            ServiceError::rejected(
                "import.yandex_unmapped",
                "Сначала перенесите клиента: точная связь исходного пользователя не найдена.",
            )
        })?);
        lock_subject(&mut tx, Provider::Yandex, &value).await?;
        tx.clients().lock(client_id).await?;
        let existing = tx.clients().identities(client_id).await?;
        let owner = tx
            .clients()
            .find_by_identity(IdentityKind::Yandex, &value)
            .await?;
        if owner.as_ref().is_some_and(|o| o.id != client_id)
            || existing
                .iter()
                .any(|i| i.kind == IdentityKind::Yandex && (i.value != value || !i.verified))
        {
            return Err(conflict());
        }
        if owner.is_some() {
            tx.commit().await?;
            return Ok(YandexIdentityImported {
                client_id,
                imported: false,
            });
        }
        tx.clients()
            .add_identity(
                client_id,
                &NewIdentity {
                    kind: IdentityKind::Yandex,
                    value,
                    verified: true,
                    meta: serde_json::json!({
                        "namespace": namespace,
                        "source": mapping.source,
                        "legacy_user_id": mapping.legacy_user_id,
                        "oauth_client_id": mapping.oauth_client_id,
                        "provenance": mapping.provenance,
                    }),
                },
            )
            .await?;
        tx.audit()
            .record(&actor.audit(
                "client.yandex_identity_imported",
                "client",
                Some(client_id.0),
                serde_json::json!({
                    "source": mapping.source,
                    "legacy_user_id": mapping.legacy_user_id,
                    "namespace": namespace,
                }),
            ))
            .await?;
        tx.commit().await?;
        Ok(YandexIdentityImported {
            client_id,
            imported: true,
        })
    }
}
