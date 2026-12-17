use crate::Actor;
use crate::clients::ClientOps;
use crate::error::{ServiceError, ServiceResult};
use crate::oauth::account_title;
use crate::services::Services;
use crate::telegram_link::{close_empty, is_empty};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::client::{Client, Identity, IdentityKind, NewIdentity};
use sn_domain::events::DomainEvent;
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_domain::ledger::Wallet;
use sn_domain::money::Money;
use sn_domain::subscription::{AdminStatus, SubscriptionKind, admin_status};
use sn_store::{Db, LockSpace, Tx};
use std::collections::HashMap;

pub const TEMPLATE_TELEGRAM_SET: &str = "telegram_set";
pub const TEMPLATE_TELEGRAM_REMOVED: &str = "telegram_removed";
pub const TELEGRAM_SET_AUDIT: &str = "client.telegram_set";
pub const TELEGRAM_REMOVED_AUDIT: &str = "client.telegram_removed";
pub const TELEGRAM_MOVED_AUDIT: &str = "client.telegram_moved";
pub const EMAIL_MOVED_AUDIT: &str = "client.email_moved";
pub const TELEGRAM_INVALID: &str = "client.telegram_invalid";
pub const TELEGRAM_TAKEN: &str = "client.telegram_taken";
pub const TELEGRAM_SAME: &str = "client.telegram_same";
pub const TELEGRAM_MISSING: &str = "client.no_telegram";
pub const TELEGRAM_ONLY_LOGIN: &str = "client.telegram_only_login";
pub const LOGIN_MOVED_MEANWHILE: &str = "client.login_moved_meanwhile";

const TELEGRAM_ID_LIMIT: i64 = 1 << 52;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OwnerSubscription {
    pub id: SubscriptionId,
    pub tariff_name: Option<String>,
    pub kind: SubscriptionKind,
    pub status: AdminStatus,
    pub expire_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LoginOwner {
    pub client_id: ClientId,
    pub name: Option<String>,
    pub telegram_id: Option<String>,
    pub telegram_username: Option<String>,
    pub email: Option<String>,
    pub created_at: DateTime<Utc>,
    pub blocked: bool,
    pub subscriptions: Vec<OwnerSubscription>,
    pub balance: Money,
    pub paid_total: Money,
    pub payments_count: i64,
    pub other_logins: Vec<IdentityKind>,
    pub closes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum TelegramSet {
    Saved {
        telegram_id: String,
        previous: Option<String>,
        from_client: Option<ClientId>,
        closed_client: Option<ClientId>,
        revoked_sessions: u64,
    },
    Taken {
        owner: Box<LoginOwner>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TelegramRemoved {
    pub telegram_id: String,
    pub revoked_sessions: u64,
}

pub fn telegram_id(raw: &str) -> ServiceResult<i64> {
    let value = raw.trim();
    (!value.is_empty() && value.len() <= 16 && value.bytes().all(|b| b.is_ascii_digit()))
        .then(|| value.parse::<i64>().ok())
        .flatten()
        .filter(|id| (1..TELEGRAM_ID_LIMIT).contains(id))
        .ok_or_else(|| {
            ServiceError::rejected(
                TELEGRAM_INVALID,
                "Telegram ID — это число из профиля Telegram, например 5093118422",
            )
        })
}

fn meta_text(identity: &Identity, key: &str) -> Option<String> {
    identity
        .meta
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

fn person_name(identities: &[Identity]) -> Option<String> {
    let telegram = identities
        .iter()
        .find(|i| i.kind == IdentityKind::Telegram)
        .and_then(|i| {
            let parts: Vec<String> = ["first_name", "last_name"]
                .into_iter()
                .filter_map(|key| meta_text(i, key))
                .collect();
            (!parts.is_empty()).then(|| parts.join(" "))
        });
    telegram.or_else(|| {
        identities
            .iter()
            .filter(|i| {
                matches!(
                    i.kind,
                    IdentityKind::Google | IdentityKind::Apple | IdentityKind::Clerk
                )
            })
            .find_map(|i| meta_text(i, "name"))
    })
}

pub(crate) async fn login_owner(
    services: &Services,
    owner: ClientId,
    moved: IdentityKind,
) -> ServiceResult<LoginOwner> {
    let currency = services.settings().currency;
    let now = services.now();
    let mut conn = services.store().conn().await?;
    let client = conn.clients().get(owner).await?;
    let identities = conn.clients().identities(owner).await?;
    let name = match person_name(&identities) {
        Some(name) => Some(name),
        None => conn.clients().login_name(owner).await?,
    };
    let tariffs: HashMap<_, _> = conn
        .tariffs()
        .list(true)
        .await?
        .into_iter()
        .map(|t| (t.id, t.name))
        .collect();
    let subscriptions = conn
        .subscriptions()
        .by_client(owner)
        .await?
        .into_iter()
        .filter(|s| s.ended_at.is_none())
        .map(|s| OwnerSubscription {
            id: s.id,
            tariff_name: s.tariff_id.and_then(|t| tariffs.get(&t).cloned()),
            kind: s.kind,
            status: admin_status(Some(&s), false, now),
            expire_at: s.mirror.expire_at,
        })
        .collect();
    let balance = conn.ledger().balance(owner, Wallet::Main, currency).await?;
    let stats = conn.clients().card_stats(owner, currency).await?;
    let closes = is_empty(&mut conn, &client, moved).await?;
    let telegram = identities.iter().find(|i| i.kind == IdentityKind::Telegram);
    let mut other_logins: Vec<IdentityKind> = Vec::new();
    for kind in identities.iter().map(|i| i.kind) {
        if kind != moved && !other_logins.contains(&kind) {
            other_logins.push(kind);
        }
    }
    Ok(LoginOwner {
        client_id: owner,
        name,
        telegram_id: telegram.map(|i| i.value.clone()),
        telegram_username: telegram.and_then(|i| meta_text(i, "username")),
        email: identities
            .iter()
            .find(|i| i.kind == IdentityKind::Email)
            .map(|i| i.value.clone()),
        created_at: client.created_at,
        blocked: client.is_blocked(),
        subscriptions,
        balance,
        paid_total: Money::new(stats.paid_total_minor, currency),
        payments_count: stats.payments_count,
        other_logins,
        closes,
    })
}

pub(crate) async fn lock_pair(
    tx: &mut Tx,
    target: ClientId,
    other: Option<ClientId>,
) -> ServiceResult<Option<Client>> {
    let mut ids = vec![target];
    ids.extend(other);
    ids.sort_by_key(|id| id.0);
    let mut source = None;
    for id in ids {
        let locked = tx.clients().lock(id).await?;
        if id != target {
            source = Some(locked);
        }
    }
    Ok(source)
}

pub(crate) fn moved_meanwhile() -> ServiceError {
    ServiceError::rejected(
        LOGIN_MOVED_MEANWHILE,
        "Пока окно было открыто, вход перешёл к другому клиенту. Проверьте ещё раз.",
    )
}

async fn hand_over_bots(
    tx: &mut Tx,
    target: ClientId,
    source: Option<ClientId>,
) -> ServiceResult<()> {
    sqlx::query("DELETE FROM client_bots WHERE client_id = $1")
        .bind(target.0)
        .execute(tx.conn())
        .await?;
    if let Some(source) = source {
        sqlx::query("UPDATE client_bots SET client_id = $1 WHERE client_id = $2")
            .bind(target.0)
            .bind(source.0)
            .execute(tx.conn())
            .await?;
    }
    Ok(())
}

async fn forget_chats(tx: &mut Tx, chats: &[i64]) -> ServiceResult<()> {
    for chat in chats {
        tx.bot_state().clear_dialog(*chat).await?;
    }
    sqlx::query("DELETE FROM multi_bot_dialogs WHERE chat_id = ANY($1)")
        .bind(chats)
        .execute(tx.conn())
        .await?;
    Ok(())
}

async fn forget_photos(tx: &mut Tx, clients: &[ClientId]) -> ServiceResult<()> {
    let ids: Vec<i64> = clients.iter().map(|c| c.0).collect();
    sqlx::query("DELETE FROM client_photos WHERE client_id = ANY($1)")
        .bind(&ids)
        .execute(tx.conn())
        .await?;
    Ok(())
}

fn telegram_title(identity: Option<&Identity>, value: &str) -> String {
    identity.map_or_else(|| format!("Telegram {value}"), account_title)
}

async fn notify(
    tx: &mut Tx,
    client_id: ClientId,
    template: &str,
    params: serde_json::Value,
) -> ServiceResult<()> {
    tx.jobs()
        .enqueue(
            &JobPayload::Notify {
                client_id,
                template: template.into(),
                params,
            },
            None,
        )
        .await?;
    Ok(())
}

impl<'a> ClientOps<'a> {
    pub async fn login_owner(
        &self,
        owner: ClientId,
        moved: IdentityKind,
    ) -> ServiceResult<LoginOwner> {
        login_owner(self.services, owner, moved).await
    }

    pub async fn set_telegram(
        &self,
        id: ClientId,
        raw: &str,
        from: Option<ClientId>,
        actor: Actor,
    ) -> ServiceResult<TelegramSet> {
        let telegram = telegram_id(raw)?;
        let value = telegram.to_string();
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::Telegram, telegram).await?;
        let found = tx
            .clients()
            .find_by_identity(IdentityKind::Telegram, &value)
            .await?
            .map(|c| c.id);
        let other = found.filter(|owner| *owner != id);
        let source = lock_pair(&mut tx, id, other).await?;
        let now_owner = tx
            .clients()
            .find_by_identity(IdentityKind::Telegram, &value)
            .await?
            .map(|c| c.id);
        if now_owner != found {
            return Err(moved_meanwhile());
        }
        if found == Some(id) {
            return Err(ServiceError::rejected(
                TELEGRAM_SAME,
                "У клиента уже этот Telegram",
            ));
        }
        if let Some(owner) = &source
            && from != Some(owner.id)
        {
            tx.rollback().await?;
            let owner = login_owner(self.services, owner.id, IdentityKind::Telegram).await?;
            return Ok(TelegramSet::Taken {
                owner: Box::new(owner),
            });
        }
        let closes = match &source {
            Some(owner) => is_empty(&mut tx, owner, IdentityKind::Telegram).await?,
            None => false,
        };
        let current = tx.clients().identities(id).await?;
        let previous = current
            .iter()
            .find(|i| i.kind == IdentityKind::Telegram)
            .map(|i| i.value.clone());
        sqlx::query("DELETE FROM client_identities WHERE client_id = $1 AND kind = 'telegram'")
            .bind(id.0)
            .execute(tx.conn())
            .await?;
        match &source {
            Some(owner) => {
                sqlx::query(
                    "UPDATE client_identities SET client_id = $1 \
                     WHERE kind = 'telegram' AND value = $2 AND client_id = $3",
                )
                .bind(id.0)
                .bind(&value)
                .bind(owner.id.0)
                .execute(tx.conn())
                .await?;
            }
            None => {
                let identity = NewIdentity::new(IdentityKind::Telegram, &value, true)?;
                if !tx.clients().add_identity_if_free(id, &identity).await? {
                    return Err(moved_meanwhile());
                }
            }
        }
        let identity = tx
            .clients()
            .identities(id)
            .await?
            .into_iter()
            .find(|i| i.kind == IdentityKind::Telegram);
        let account = telegram_title(identity.as_ref(), &value);
        let username = identity.as_ref().and_then(|i| meta_text(i, "username"));
        match &source {
            Some(owner) => tx.clients().copy_bot_unreachable(id, owner.id).await?,
            None => tx.clients().clear_bot_unreachable(id).await?,
        }
        hand_over_bots(&mut tx, id, source.as_ref().map(|o| o.id)).await?;
        let mut chats = vec![telegram];
        chats.extend(previous.as_deref().and_then(|p| p.parse::<i64>().ok()));
        forget_chats(&mut tx, &chats).await?;
        let mut photos = vec![id];
        photos.extend(source.as_ref().map(|o| o.id));
        forget_photos(&mut tx, &photos).await?;
        tx.client_photos()
            .request_if_stale(id, std::time::Duration::ZERO)
            .await?;
        let revoked = tx.sessions().revoke_all_client(id).await?;
        let mut closed = None;
        if let Some(owner) = &source {
            let revoked_there = tx.sessions().revoke_all_client(owner.id).await?;
            if closes {
                close_empty(&mut tx, owner.id, id, actor).await?;
                closed = Some(owner.id);
            } else {
                tx.clients().clear_bot_unreachable(owner.id).await?;
                tx.audit()
                    .record(&actor.audit(
                        TELEGRAM_MOVED_AUDIT,
                        "client",
                        Some(owner.id.0),
                        serde_json::json!({
                            "telegram_id": value,
                            "username": username,
                            "to_client": id.0,
                            "revoked_sessions": revoked_there,
                        }),
                    ))
                    .await?;
                notify(
                    &mut tx,
                    owner.id,
                    TEMPLATE_TELEGRAM_REMOVED,
                    serde_json::json!({ "provider": "Telegram", "account": account }),
                )
                .await?;
            }
        }
        tx.audit()
            .record(&actor.audit(
                TELEGRAM_SET_AUDIT,
                "client",
                Some(id.0),
                serde_json::json!({
                    "telegram_id": value,
                    "username": username,
                    "telegram_id_before": previous,
                    "from_client": source.as_ref().map(|o| o.id.0),
                    "closed_client": closed.map(|c| c.0),
                    "revoked_sessions": revoked,
                }),
            ))
            .await?;
        tx.events()
            .push(&DomainEvent::ClientTelegramLinked {
                client_id: id,
                telegram_id: telegram,
            })
            .await?;
        notify(
            &mut tx,
            id,
            TEMPLATE_TELEGRAM_SET,
            serde_json::json!({ "provider": "Telegram", "account": account, "also_mail": true }),
        )
        .await?;
        crate::remna_contacts::queue(&mut tx, id).await?;
        tx.commit().await?;
        Ok(TelegramSet::Saved {
            telegram_id: value,
            previous,
            from_client: source.map(|o| o.id),
            closed_client: closed,
            revoked_sessions: revoked,
        })
    }

    pub async fn remove_telegram(
        &self,
        id: ClientId,
        actor: Actor,
    ) -> ServiceResult<TelegramRemoved> {
        let seen = {
            let mut conn = self.services.store().conn().await?;
            conn.clients()
                .identities(id)
                .await?
                .into_iter()
                .find(|i| i.kind == IdentityKind::Telegram)
                .and_then(|i| i.value.parse::<i64>().ok())
        };
        let mut tx = self.services.store().begin().await?;
        if let Some(telegram) = seen {
            tx.lock(LockSpace::Telegram, telegram).await?;
        }
        tx.clients().lock(id).await?;
        let identities = tx.clients().identities(id).await?;
        let Some(identity) = identities
            .iter()
            .find(|i| i.kind == IdentityKind::Telegram)
            .cloned()
        else {
            return Err(ServiceError::rejected(
                TELEGRAM_MISSING,
                "У клиента нет Telegram",
            ));
        };
        if identity.value.parse::<i64>().ok() != seen {
            return Err(moved_meanwhile());
        }
        if identities.iter().all(|i| i.kind == IdentityKind::Telegram) {
            return Err(ServiceError::rejected(
                TELEGRAM_ONLY_LOGIN,
                "Клиент входит только через Telegram: без него доступ к аккаунту пропадёт. Укажите другой Telegram или почту.",
            ));
        }
        sqlx::query("DELETE FROM client_identities WHERE client_id = $1 AND kind = 'telegram'")
            .bind(id.0)
            .execute(tx.conn())
            .await?;
        tx.clients().clear_bot_unreachable(id).await?;
        hand_over_bots(&mut tx, id, None).await?;
        forget_chats(&mut tx, &seen.into_iter().collect::<Vec<_>>()).await?;
        forget_photos(&mut tx, &[id]).await?;
        let revoked = tx.sessions().revoke_all_client(id).await?;
        tx.audit()
            .record(&actor.audit(
                TELEGRAM_REMOVED_AUDIT,
                "client",
                Some(id.0),
                serde_json::json!({
                    "telegram_id": identity.value,
                    "username": meta_text(&identity, "username"),
                    "revoked_sessions": revoked,
                }),
            ))
            .await?;
        notify(
            &mut tx,
            id,
            TEMPLATE_TELEGRAM_REMOVED,
            serde_json::json!({ "provider": "Telegram", "account": account_title(&identity) }),
        )
        .await?;
        tx.commit().await?;
        Ok(TelegramRemoved {
            telegram_id: identity.value,
            revoked_sessions: revoked,
        })
    }
}
