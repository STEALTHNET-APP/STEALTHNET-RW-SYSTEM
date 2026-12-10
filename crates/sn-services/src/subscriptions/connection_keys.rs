use super::{SubscriptionOps, staff_only};
use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::remna_sync::same_user;
use serde::Serialize;
use sn_domain::ids::SubscriptionId;
use sn_remnawave::{ConnectionKeys, RemnaError, Secret};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeysView {
    pub active: Vec<Secret>,
    pub disabled: Vec<Secret>,
    pub hidden: Vec<Secret>,
}

impl From<ConnectionKeys> for KeysView {
    fn from(keys: ConnectionKeys) -> Self {
        KeysView {
            active: keys.enabled_keys,
            disabled: keys.disabled_keys,
            hidden: keys.hidden_keys,
        }
    }
}

fn refused(message: &str) -> ServiceError {
    ServiceError::rejected("subscription.keys", message)
}

fn gone() -> ServiceError {
    refused(
        "Пользователя этой подписки в Remnawave больше нет. Обновите карточку: в ней можно связать подписку с другим пользователем",
    )
}

fn unanswered(err: RemnaError) -> ServiceError {
    match err {
        RemnaError::Unauthorized(_) => refused(
            "Remnawave не приняла токен. Создайте новый в Remnawave и укажите его в «Настройки → Remnawave»",
        ),
        err if err.is_retryable() => {
            refused("Remnawave не отвечает. Попробуйте ещё раз через минуту")
        }
        err => err.into(),
    }
}

impl SubscriptionOps<'_> {
    pub async fn connection_keys(
        &self,
        id: SubscriptionId,
        actor: Actor,
    ) -> ServiceResult<KeysView> {
        let subscription = self.owned(id, actor).await?;
        staff_only(actor)?;
        let link = subscription.remna.as_ref().ok_or_else(|| {
            refused("Подписка не связана с Remnawave, поэтому ключей у неё нет. Сначала свяжите её с пользователем Remnawave")
        })?;
        let remna = self.services.remna()?;
        match remna.get_user(link.user_id).await {
            Ok(user) if same_user(link, &user) => {}
            Ok(_) => {
                self.mark_missing(id).await?;
                return Err(gone());
            }
            Err(err) if err.is_not_found() => {
                self.mark_missing(id).await?;
                return Err(gone());
            }
            Err(err) => return Err(unanswered(err)),
        }
        match remna.connection_keys(link.user_id).await {
            Ok(keys) => Ok(keys.into()),
            Err(RemnaError::Unauthorized(_)) => Err(refused(
                "У токена Remnawave нет права на ключи. Добавьте токену в Remnawave право connection-keys на чтение или создайте новый и укажите его в «Настройки → Remnawave»",
            )),
            Err(err) if err.is_not_found() => Err(refused(
                "Remnawave не отдала ключи. Проверьте версию: ключи отдаёт Remnawave 3.0.0 и новее",
            )),
            Err(err) => Err(unanswered(err)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{ADMIN, env};
    use super::*;
    use sn_domain::ids::RemnaUserId;
    use sn_remnawave::fake::{Fault, sample_user};

    const ONE: &str = "vless://11111111-1111-4111-8111-111111111111@node.example.com:443#One";

    fn keys() -> ConnectionKeys {
        ConnectionKeys {
            enabled_keys: vec![
                Secret::new(ONE),
                Secret::new("trojan://pass@node.example.com:443#%E0%A4%A"),
            ],
            disabled_keys: vec![Secret::new("vless://x@node.example.com:443#Off")],
            hidden_keys: vec![Secret::new("vless://x@node.example.com:443#Hidden")],
        }
    }

    #[tokio::test]
    async fn ключи_отдаются_по_группам_и_только_сотруднику() {
        let Some(env) = env().await else { return };
        let client = env.client().await;
        let subscription = env.linked(client.id, sample_user(41, "sn_keys")).await;
        let ops = env.services.subscriptions();
        let empty = ops.connection_keys(subscription.id, ADMIN).await.unwrap();
        assert!(empty.active.is_empty() && empty.disabled.is_empty() && empty.hidden.is_empty());

        env.fake.set_connection_keys(RemnaUserId(41), keys());
        let view = ops.connection_keys(subscription.id, ADMIN).await.unwrap();
        assert_eq!(
            (view.active.len(), view.disabled.len(), view.hidden.len()),
            (2, 1, 1)
        );
        assert_eq!(view.active[0].expose(), ONE);
        assert!(!format!("{view:?}").contains("vless"));
        let body = serde_json::to_value(&view).unwrap();
        assert_eq!(
            body["active"][1],
            "trojan://pass@node.example.com:443#%E0%A4%A"
        );

        let err = ops
            .connection_keys(subscription.id, Actor::Client(client.id))
            .await
            .unwrap_err();
        assert_eq!(err.code(), "auth.forbidden");
        let stored: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit_log WHERE details::text LIKE '%vless%' OR action LIKE '%key%'",
        )
        .fetch_one(env.db.store.pool())
        .await
        .unwrap();
        assert_eq!(stored, 0);
        env.finish().await;
    }

    #[tokio::test]
    async fn почему_ключей_нет_сказано_словами() {
        let Some(env) = env().await else { return };
        let client = env.client().await;
        let subscription = env.linked(client.id, sample_user(42, "sn_keys_off")).await;
        env.fake.set_connection_keys(RemnaUserId(42), keys());
        let ops = env.services.subscriptions();
        for (method, fault, part) in [
            ("get_user", Fault::Unauthorized, "не приняла токен"),
            ("get_user", Fault::Timeout, "не отвечает"),
            (
                "connection_keys",
                Fault::Unauthorized,
                "право connection-keys",
            ),
            ("connection_keys", Fault::ServerError, "не отвечает"),
            ("connection_keys", Fault::RateLimited, "не отвечает"),
        ] {
            env.fake.fail_on(method, fault);
            let err = ops
                .connection_keys(subscription.id, ADMIN)
                .await
                .unwrap_err();
            assert!(err.to_string().contains(part), "{method} {fault:?}: {err}");
            assert_eq!(err.code(), "subscription.keys");
        }

        let mut other = sample_user(42, "sn_someone_else");
        other.short_uuid = "another".into();
        env.fake.insert_user(other);
        let err = ops
            .connection_keys(subscription.id, ADMIN)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("больше нет"), "{err}");
        assert!(
            ops.missing_since(subscription.id).await.unwrap().is_some(),
            "чужой пользователь под тем же номером — связь потеряна"
        );
        env.finish().await;
    }
}
