use crate::error::{ServiceError, ServiceResult};
use crate::remna_shared::OwnSquads;
use crate::remna_sync::same_user;
use crate::services::Services;
use crate::subscriptions::with_subscription_lock;
use sn_domain::client::{Identity, IdentityKind, deliverable_email};
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_remnawave::{RemnaUser, RemnawaveApi, UpdateUserRequest};
use sn_store::{Db, StoreError, Tx};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Contacts {
    pub telegram_id: Option<i64>,
    pub email: Option<String>,
}

impl Contacts {
    pub fn of(identities: &[Identity]) -> Self {
        Contacts {
            telegram_id: identities
                .iter()
                .find(|i| i.kind == IdentityKind::Telegram)
                .and_then(|i| i.value.parse().ok()),
            email: identities
                .iter()
                .find(|i| i.kind == IdentityKind::Email && i.verified)
                .map(|i| i.value.clone())
                .filter(|email| deliverable_email(email)),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.telegram_id.is_none() && self.email.is_none()
    }

    pub fn patch(&self, user: &RemnaUser) -> Option<UpdateUserRequest> {
        let mut patch = UpdateUserRequest::new(user.id);
        if let Some(telegram_id) = self.telegram_id
            && user.telegram_id != Some(telegram_id)
        {
            patch.telegram_id = Some(Some(telegram_id));
        }
        if let Some(email) = &self.email
            && user.email.as_deref() != Some(email.as_str())
        {
            patch.email = Some(Some(email.clone()));
        }
        (patch.telegram_id.is_some() || patch.email.is_some()).then_some(patch)
    }
}

pub(crate) async fn queue(tx: &mut Tx, client_id: ClientId) -> ServiceResult<()> {
    let linked: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM subscriptions \
         WHERE client_id = $1 AND ended_at IS NULL AND remna_user_id IS NOT NULL)",
    )
    .bind(client_id.0)
    .fetch_one(tx.conn())
    .await?;
    if linked {
        tx.jobs()
            .enqueue(&JobPayload::RemnaContacts { client_id }, None)
            .await?;
    }
    Ok(())
}

pub struct RemnaContacts<'a> {
    services: &'a Services,
}

impl<'a> RemnaContacts<'a> {
    pub const fn new(services: &'a Services) -> Self {
        RemnaContacts { services }
    }

    pub async fn sync(&self, client_id: ClientId) -> ServiceResult<u32> {
        let remna = match self.services.remna() {
            Ok(remna) => remna,
            Err(ServiceError::RemnaNotConfigured(_)) => return Ok(0),
            Err(err) => return Err(err),
        };
        let (contacts, subscriptions) = {
            let mut conn = self.services.store().conn().await?;
            let identities = match conn.clients().identities(client_id).await {
                Ok(identities) => identities,
                Err(StoreError::NotFound(_)) => return Ok(0),
                Err(err) => return Err(err.into()),
            };
            let subscriptions = conn.subscriptions().by_client(client_id).await?;
            (Contacts::of(&identities), subscriptions)
        };
        if contacts.is_empty() {
            return Ok(0);
        }
        let own = OwnSquads::load(self.services).await?;
        let mut updated = 0;
        for subscription in subscriptions
            .into_iter()
            .filter(|s| s.ended_at.is_none() && s.remna.is_some())
        {
            if self
                .apply(remna.as_ref(), own.as_ref(), subscription.id, &contacts)
                .await?
            {
                updated += 1;
            }
        }
        Ok(updated)
    }

    async fn apply(
        &self,
        remna: &dyn RemnawaveApi,
        own: Option<&OwnSquads>,
        id: SubscriptionId,
        contacts: &Contacts,
    ) -> ServiceResult<bool> {
        with_subscription_lock(self.services, id, async {
            let current = {
                let mut conn = self.services.store().conn().await?;
                conn.subscriptions().get(id).await?
            };
            let Some(link) = current.remna.filter(|_| current.ended_at.is_none()) else {
                return Ok(false);
            };
            let user = match remna.get_user(link.user_id).await {
                Ok(user) => user,
                Err(err) if err.is_not_found() => return Ok(false),
                Err(err) => return Err(err.into()),
            };
            if !same_user(&link, &user) || own.is_some_and(|own| own.foreign(&user)) {
                tracing::warn!(
                    subscription = id.0,
                    remna_user = user.id.0,
                    "пользователь Remnawave не наш, Telegram и почту не записываем"
                );
                return Ok(false);
            }
            let Some(patch) = contacts.patch(&user) else {
                return Ok(false);
            };
            remna.update_user(&patch).await?;
            tracing::info!(
                subscription = id.0,
                remna_user = user.id.0,
                telegram = patch.telegram_id.is_some(),
                email = patch.email.is_some(),
                "в Remnawave записаны Telegram и почта клиента"
            );
            Ok(true)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subscriptions::tests::{Env, env};
    use chrono::Utc;
    use sn_domain::client::NewIdentity;
    use sn_domain::ids::{RemnaUserId, SquadId};
    use sn_remnawave::fake::sample_user;
    use uuid::Uuid;

    fn found(kind: IdentityKind, value: &str, verified: bool) -> Identity {
        Identity {
            kind,
            value: value.into(),
            verified,
            meta: serde_json::json!({}),
            created_at: Utc::now(),
        }
    }

    async fn identity(
        env: &Env,
        client: ClientId,
        kind: IdentityKind,
        value: &str,
        verified: bool,
    ) {
        let mut conn = env.db.store.conn().await.unwrap();
        conn.clients()
            .add_identity(client, &NewIdentity::new(kind, value, verified).unwrap())
            .await
            .unwrap();
    }

    async fn queued(env: &Env, client: ClientId) -> i64 {
        let mut conn = env.db.store.conn().await.unwrap();
        sqlx::query_scalar(
            "SELECT count(*) FROM jobs WHERE kind = 'remna_contacts' \
             AND payload ->> 'client_id' = $1::text",
        )
        .bind(client.0)
        .fetch_one(conn.conn())
        .await
        .unwrap()
    }

    #[test]
    fn берётся_telegram_и_только_подтверждённая_настоящая_почта() {
        let telegram = found(IdentityKind::Telegram, "5093118400", true);
        let unconfirmed = found(IdentityKind::Email, "anna@mail.ru", false);
        assert_eq!(
            Contacts::of(&[telegram.clone(), unconfirmed]),
            Contacts {
                telegram_id: Some(5_093_118_400),
                email: None
            }
        );
        let confirmed = found(IdentityKind::Email, "anna@mail.ru", true);
        assert_eq!(
            Contacts::of(&[confirmed]).email.as_deref(),
            Some("anna@mail.ru")
        );
        let service = found(IdentityKind::Email, "tg_5093118400@telegram.local", true);
        assert!(Contacts::of(&[service]).is_empty());
        assert!(Contacts::of(&[]).is_empty());
    }

    #[test]
    fn в_запросе_только_изменившиеся_поля_и_ничего_не_стирается() {
        let contacts = Contacts {
            telegram_id: Some(5),
            email: Some("anna@mail.ru".into()),
        };
        let mut user = sample_user(1, "anna");
        let patch = contacts.patch(&user).unwrap();
        assert_eq!(patch.telegram_id, Some(Some(5)));
        assert_eq!(patch.email, Some(Some("anna@mail.ru".into())));
        assert_eq!(
            UpdateUserRequest {
                telegram_id: None,
                email: None,
                ..patch
            },
            UpdateUserRequest::new(user.id)
        );
        user.telegram_id = Some(5);
        let patch = contacts.patch(&user).unwrap();
        assert_eq!(patch.telegram_id, None);
        user.email = Some("anna@mail.ru".into());
        assert!(contacts.patch(&user).is_none());
        user.telegram_id = Some(7);
        user.email = Some("old@mail.ru".into());
        assert!(Contacts::default().patch(&user).is_none());
        let only_telegram = Contacts {
            telegram_id: Some(5),
            email: None,
        }
        .patch(&user)
        .unwrap();
        assert_eq!(only_telegram.telegram_id, Some(Some(5)));
        assert_eq!(only_telegram.email, None);
    }

    #[tokio::test]
    async fn контакты_пишутся_только_своим_пользователям_этого_клиента() {
        let Some(env) = env().await else { return };
        let anna = env.client().await;
        let boris = env.client().await;
        identity(&env, anna.id, IdentityKind::Telegram, "5093118400", true).await;
        identity(&env, anna.id, IdentityKind::Email, "anna@mail.ru", true).await;
        identity(&env, boris.id, IdentityKind::Telegram, "5093118401", true).await;
        env.linked(anna.id, sample_user(901, "anna")).await;
        env.linked(anna.id, sample_user(902, "anna_2")).await;
        env.fake.insert_user(RemnaUser {
            short_uuid: "other902".into(),
            ..sample_user(902, "someone_else")
        });
        env.linked(boris.id, sample_user(903, "boris")).await;

        assert_eq!(
            env.services.remna_contacts().sync(anna.id).await.unwrap(),
            1
        );
        let user = env.fake.user(RemnaUserId(901)).unwrap();
        assert_eq!(user.telegram_id, Some(5_093_118_400));
        assert_eq!(user.email.as_deref(), Some("anna@mail.ru"));
        let stranger = env.fake.user(RemnaUserId(902)).unwrap();
        assert_eq!((stranger.telegram_id, stranger.email), (None, None));
        let neighbour = env.fake.user(RemnaUserId(903)).unwrap();
        assert_eq!((neighbour.telegram_id, neighbour.email), (None, None));
        let calls = env.fake.calls_of("update_user").len();
        assert_eq!(calls, 1);

        assert_eq!(
            env.services.remna_contacts().sync(anna.id).await.unwrap(),
            0
        );
        assert_eq!(env.fake.calls_of("update_user").len(), calls);
        env.finish().await;
    }

    #[tokio::test]
    async fn пользователь_чужой_панели_в_общем_remnawave_не_меняется() {
        let Some(env) = env().await else { return };
        let ours = Uuid::from_u128(0xe000_0000_0000_4000_8000_0000_0000_0001);
        let theirs = Uuid::from_u128(0xe000_0000_0000_4000_8000_0000_0000_0002);
        let mut settings = (*env.services.settings()).clone();
        settings.shared_remna.external_squad = Some(SquadId(ours));
        env.services.replace_settings(settings);
        let anna = env.client().await;
        identity(&env, anna.id, IdentityKind::Telegram, "5093118400", true).await;
        env.linked(
            anna.id,
            RemnaUser {
                external_squad_uuid: Some(theirs),
                ..sample_user(911, "anna")
            },
        )
        .await;
        env.linked(
            anna.id,
            RemnaUser {
                external_squad_uuid: Some(ours),
                ..sample_user(912, "anna_2")
            },
        )
        .await;

        assert_eq!(
            env.services.remna_contacts().sync(anna.id).await.unwrap(),
            1
        );
        assert_eq!(env.fake.user(RemnaUserId(911)).unwrap().telegram_id, None);
        assert_eq!(
            env.fake.user(RemnaUserId(912)).unwrap().telegram_id,
            Some(5_093_118_400)
        );
        env.finish().await;
    }

    #[tokio::test]
    async fn без_подтверждённых_контактов_и_без_remnawave_ничего_не_происходит() {
        let Some(env) = env().await else { return };
        let anna = env.client().await;
        identity(&env, anna.id, IdentityKind::Email, "anna@mail.ru", false).await;
        env.linked(
            anna.id,
            RemnaUser {
                telegram_id: Some(77),
                email: Some("old@mail.ru".into()),
                ..sample_user(921, "anna")
            },
        )
        .await;
        assert_eq!(
            env.services.remna_contacts().sync(anna.id).await.unwrap(),
            0
        );
        let user = env.fake.user(RemnaUserId(921)).unwrap();
        assert_eq!(user.telegram_id, Some(77));
        assert_eq!(user.email.as_deref(), Some("old@mail.ru"));
        assert!(env.fake.calls_of("update_user").is_empty());

        env.services.set_remna(None);
        identity(&env, anna.id, IdentityKind::Telegram, "5093118400", true).await;
        assert_eq!(
            env.services.remna_contacts().sync(anna.id).await.unwrap(),
            0
        );
        assert_eq!(
            env.services
                .remna_contacts()
                .sync(ClientId(i64::MAX))
                .await
                .unwrap(),
            0
        );
        env.finish().await;
    }

    #[tokio::test]
    async fn задача_ставится_только_клиенту_с_пользователем_remnawave() {
        let Some(env) = env().await else { return };
        let anna = env.client().await;
        let boris = env.client().await;
        env.linked(anna.id, sample_user(931, "anna")).await;
        let mut tx = env.db.store.begin().await.unwrap();
        queue(&mut tx, anna.id).await.unwrap();
        queue(&mut tx, anna.id).await.unwrap();
        queue(&mut tx, boris.id).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(queued(&env, anna.id).await, 2);
        assert_eq!(queued(&env, boris.id).await, 0);
        env.finish().await;
    }
}
