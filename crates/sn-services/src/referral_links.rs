use crate::Actor;
use crate::clients::{OrderBrief, PaymentBrief, order_brief, payment_brief};
use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::events::DomainEvent;
use sn_domain::format;
use sn_domain::ids::{AdminId, ClientId, OrderId, PaymentId, TariffId};
use sn_domain::jobs::JobPayload;
use sn_domain::ledger::{LedgerKind, NewLedgerEntry, Wallet};
use sn_domain::module::ModuleId;
use sn_domain::money::Money;
use sn_domain::paging::{Page, PageRequest};
use sn_modules::catalog::referral::rewards::{self, Reward, RewardCounts};
use sn_modules::catalog::referral::{
    self, FriendView, Model, PersonalPercent, friend_discount, terms,
};
use sn_modules::catalog::start_param;
use sn_store::{
    ClientFilter, ClientPerson, Db, InvitedClient, LockSpace, ReferralLink, StoreError,
    audit_entity, referral_audit,
};
use std::collections::HashMap;
use uuid::Uuid;

#[cfg(test)]
mod tests;

pub const SELF: &str = "referral.self";
pub const CYCLE: &str = "referral.cycle";
pub const UNKNOWN: &str = "referral.unknown";
pub const NOT_INVITED: &str = "referral.not_invited";
pub const DISABLED: &str = "referral.disabled";
pub const CURRENCY: &str = "balance.currency";
pub const AMOUNT: &str = "referral.balance_amount";
pub const REASON: &str = "referral.balance_reason";
pub const NOT_ENOUGH: &str = "referral.balance_not_enough";
pub const MAIN_NOT_ENOUGH: &str = "referral.main_not_enough";
pub const FIRST_PAGE: u32 = 5;
pub const CANDIDATES: u32 = 8;
pub const ADJUST_MAX_MINOR: i64 = 100_000_000;
pub const REASON_MAX: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Bonus {
    pub at: DateTime<Utc>,
    pub level: i32,
    pub amount: Money,
    pub granted: Money,
    pub reversed: Money,
    pub source: Option<BonusPayment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BonusPayment {
    pub percent: i32,
    pub payment: PaymentBrief,
    pub order: Option<OrderBrief>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManualLink {
    pub at: DateTime<Utc>,
    pub by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Inviter {
    pub client: ClientPerson,
    pub blocked: bool,
    pub deleted: bool,
    pub linked_at: DateTime<Utc>,
    pub source: Option<String>,
    pub code: Option<String>,
    pub manual: Option<ManualLink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Invited {
    pub client: ClientPerson,
    pub joined_at: DateTime<Utc>,
    pub manual_at: Option<DateTime<Utc>>,
    pub blocked: bool,
    pub deleted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paid: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bonus: Option<Money>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gift: Option<Reward>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ReferralMoney {
    pub invited_paid: i64,
    pub earned: Money,
    pub imported: Money,
    pub withdrawn: Money,
    pub transferred: Money,
    pub pending: Money,
    pub manual: Money,
    pub from_main: Money,
    pub balance: Money,
    pub free: Money,
    pub main_balance: Money,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ReferralWallet {
    pub balance: Money,
    pub free: Money,
    pub main_balance: Money,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SectionSees {
    pub money: bool,
    pub wallet: bool,
}

impl SectionSees {
    pub const ALL: SectionSees = SectionSees {
        money: true,
        wallet: true,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ReferralGifts {
    pub on: bool,
    #[serde(flatten)]
    pub counts: RewardCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReferralSection {
    pub module_enabled: bool,
    pub inviter: Option<Inviter>,
    pub invited_count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub money: Option<ReferralMoney>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wallet: Option<ReferralWallet>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gifts: Option<ReferralGifts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<PersonalPercent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub friend: Option<FriendView>,
    pub invited: Page<Invited>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    Itself,
    Cycle,
    Current,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Candidate {
    pub client: ClientPerson,
    pub joined_at: DateTime<Utc>,
    pub blocked: bool,
    pub refusal: Option<Refusal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ReferrerChange {
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BalanceAdjust {
    pub delta: Money,
    pub reason: String,
    pub request_id: Uuid,
    #[serde(default)]
    pub notify: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct BalanceAdjusted {
    pub balance: Money,
    pub repeated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FromMain {
    pub amount: Money,
    pub reason: String,
    pub request_id: Uuid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FromMainDone {
    pub balance: Money,
    pub referral_balance: Money,
    pub repeated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReferralLinks {
    pub code: String,
    pub bot_link: Option<String>,
    pub site_url: Option<String>,
    pub brand: String,
}

pub fn site_url(public_url: Option<&str>) -> Option<String> {
    let base = public_url?.trim().trim_end_matches('/');
    let host = base
        .strip_prefix("https://")
        .or_else(|| base.strip_prefix("http://"))?;
    (!host.is_empty() && !host.contains(['/', '?', '#', ' '])).then(|| base.to_string())
}

pub fn person_label(person: Option<&ClientPerson>, id: ClientId) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(person) = person {
        if let Some(name) = person
            .name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
        {
            parts.push(name.to_string());
        }
        if let Some(user) = person
            .telegram_username
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        {
            parts.push(format!("@{user}"));
        } else if let Some(email) = person.email.as_deref().filter(|e| !e.trim().is_empty()) {
            parts.push(email.trim().to_string());
        }
    }
    if parts.is_empty()
        && let Some(telegram) = person
            .and_then(|p| p.telegram_id.as_deref())
            .map(str::trim)
            .filter(|t| !t.is_empty())
    {
        parts.push(format!("id {telegram}"));
    }
    parts.push(format!("№{}", id.0));
    parts.join(" · ")
}

fn admin_of(actor: Actor) -> Option<sn_domain::ids::AdminId> {
    match actor {
        Actor::Admin(id) => Some(id),
        Actor::Client(_) | Actor::System => None,
    }
}

fn someone(id: ClientId) -> ClientPerson {
    ClientPerson {
        client_id: id,
        name: None,
        telegram_username: None,
        telegram_id: None,
        email: None,
    }
}

pub(crate) async fn finish_joining(services: &Services, client: ClientId) {
    if !services.modules().is_enabled(ModuleId::Referral) {
        return;
    }
    if let Err(err) = friend_discount::finish_joining(&services.module_context(), client).await {
        tracing::warn!(client = %client, error = %err, "скидка по приглашению не проверена перед показом цен");
    }
}

pub struct ReferralLinkOps<'a> {
    services: &'a Services,
}

impl<'a> ReferralLinkOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        ReferralLinkOps { services }
    }

    pub async fn section(
        &self,
        client: ClientId,
        sees: SectionSees,
        limit: Option<u32>,
    ) -> ServiceResult<ReferralSection> {
        let currency = self.services.settings().currency;
        let mut conn = self.services.store().conn().await?;
        conn.clients().get(client).await?;
        let inviter = match conn.referrals().link(client).await? {
            Some(link) => Some(inviter_of(&mut conn, client, link).await?),
            None => None,
        };
        let totals = conn.referrals().totals(client, currency).await?;
        let page = conn
            .referrals()
            .invited(
                client,
                currency,
                PageRequest::new(Some(limit.unwrap_or(FIRST_PAGE)), None),
            )
            .await?;
        let invited = invited_page(&mut conn, client, page, sees.money).await?;
        let gifts = if sees.money {
            gifts_of(&mut conn, client).await?
        } else {
            None
        };
        let module_enabled = self.services.modules().is_enabled(ModuleId::Referral);
        let percent = if sees.money && module_enabled {
            referral::percent_of(&mut conn, client).await?
        } else {
            None
        };
        let friend = if sees.money && module_enabled {
            friend_discount::friend_discount(&mut conn, client)
                .await?
                .map(|terms| {
                    terms.view(self.services.settings().remna_offset(), self.services.now())
                })
        } else {
            None
        };
        let wallet = if sees.money || sees.wallet {
            let balance = conn
                .ledger()
                .balance(client, Wallet::Referral, currency)
                .await?;
            let unheld = referral::unheld(&mut conn, client, currency).await?;
            let main_balance = conn
                .ledger()
                .balance(client, Wallet::Main, currency)
                .await?;
            Some(ReferralWallet {
                balance,
                free: Money::new((balance.minor - unheld.minor).max(0), currency),
                main_balance,
            })
        } else {
            None
        };
        let money = wallet.filter(|_| sees.money).map(|wallet| ReferralMoney {
            invited_paid: totals.invited_paid,
            earned: totals.earned,
            imported: totals.imported,
            withdrawn: totals.withdrawn,
            transferred: totals.transferred,
            pending: totals.pending,
            manual: totals.manual,
            from_main: totals.from_main,
            balance: wallet.balance,
            free: wallet.free,
            main_balance: wallet.main_balance,
        });
        Ok(ReferralSection {
            module_enabled,
            inviter,
            invited_count: totals.invited,
            money,
            wallet: wallet.filter(|_| sees.wallet),
            gifts,
            percent,
            friend,
            invited,
        })
    }

    pub async fn links(&self, client: ClientId) -> ServiceResult<ReferralLinks> {
        let settings = self.services.settings();
        let mut conn = self.services.store().conn().await?;
        conn.clients().get(client).await?;
        let code = referral::ensure_code(&mut conn, client).await?;
        let bot_link = referral::bot_invite(&mut conn, &code).await?;
        Ok(ReferralLinks {
            code,
            bot_link,
            site_url: site_url(settings.public_url.as_deref()),
            brand: settings.brand_name.clone(),
        })
    }

    pub async fn invited(
        &self,
        client: ClientId,
        page: PageRequest,
        money: bool,
    ) -> ServiceResult<Page<Invited>> {
        let currency = self.services.settings().currency;
        let mut conn = self.services.store().conn().await?;
        conn.clients().get(client).await?;
        let found = conn.referrals().invited(client, currency, page).await?;
        invited_page(&mut conn, client, found, money).await
    }

    pub async fn bonuses(
        &self,
        client: ClientId,
        invitee: ClientId,
        page: PageRequest,
    ) -> ServiceResult<Page<Bonus>> {
        let currency = self.services.settings().currency;
        let mut conn = self.services.store().conn().await?;
        conn.clients().get(client).await?;
        let found = conn
            .referrals()
            .bonuses(client, invitee, currency, page)
            .await?;
        let ids: Vec<PaymentId> = found
            .items
            .iter()
            .filter_map(|bonus| bonus.source.map(|source| source.payment_id))
            .collect();
        let payments = conn.payments().by_ids(&ids).await?;
        let ids: Vec<OrderId> = payments.iter().map(|payment| payment.order_id).collect();
        let orders = conn.orders().by_ids(&ids).await?;
        let tariffs: HashMap<TariffId, String> = if orders.is_empty() {
            HashMap::new()
        } else {
            conn.tariffs()
                .list(true)
                .await?
                .into_iter()
                .map(|tariff| (tariff.id, tariff.name))
                .collect()
        };
        let orders: HashMap<OrderId, OrderBrief> = orders
            .iter()
            .map(|order| (order.id, order_brief(order, &tariffs)))
            .collect();
        let payments: HashMap<PaymentId, _> = payments
            .into_iter()
            .map(|payment| (payment.id, payment))
            .collect();
        let items = found
            .items
            .into_iter()
            .map(|bonus| Bonus {
                at: bonus.at,
                level: bonus.level,
                amount: Money::new(bonus.granted.minor - bonus.reversed.minor, currency),
                granted: bonus.granted,
                reversed: bonus.reversed,
                source: bonus.source.and_then(|source| {
                    let payment = payments.get(&source.payment_id)?;
                    Some(BonusPayment {
                        percent: source.percent,
                        order: orders.get(&payment.order_id).cloned(),
                        payment: payment_brief(payment.clone()),
                    })
                }),
            })
            .collect();
        Ok(Page {
            items,
            next: found.next,
        })
    }

    pub async fn candidates(&self, client: ClientId, query: &str) -> ServiceResult<Vec<Candidate>> {
        let query: String = query.trim().chars().take(200).collect();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        {
            let mut conn = self.services.store().conn().await?;
            conn.clients().get(client).await?;
        }
        let filter = ClientFilter {
            query: Some(query),
            ..ClientFilter::default()
        };
        let found = self
            .services
            .clients()
            .search(&filter, PageRequest::new(Some(CANDIDATES), None))
            .await?;
        let ids: Vec<ClientId> = found.items.iter().map(|item| item.client.id).collect();
        let mut conn = self.services.store().conn().await?;
        let current = conn.referrals().link(client).await?.map(|l| l.referrer_id);
        let below = conn.referrals().reaching(client, &ids).await?;
        Ok(found
            .items
            .into_iter()
            .map(|item| {
                let id = item.client.id;
                let refusal = if id == client {
                    Some(Refusal::Itself)
                } else if below.contains(&id) {
                    Some(Refusal::Cycle)
                } else if current == Some(id) {
                    Some(Refusal::Current)
                } else {
                    None
                };
                Candidate {
                    client: ClientPerson {
                        client_id: id,
                        name: item.name,
                        telegram_username: item.telegram_username,
                        telegram_id: item.telegram_id,
                        email: item.email,
                    },
                    joined_at: item.client.created_at,
                    blocked: item.client.is_blocked(),
                    refusal,
                }
            })
            .collect())
    }

    pub async fn set_referrer(
        &self,
        client: ClientId,
        referrer: ClientId,
        actor: Actor,
    ) -> ServiceResult<ReferrerChange> {
        if client == referrer {
            return Err(ServiceError::rejected(
                SELF,
                "Нельзя назначить пригласившим самого клиента",
            ));
        }
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::Referrals, 0).await?;
        tx.clients().get(client).await?;
        match tx.clients().get(referrer).await {
            Ok(_) => {}
            Err(StoreError::NotFound(_)) => {
                return Err(ServiceError::rejected(
                    UNKNOWN,
                    "Клиент не найден или удалён: выберите другого клиента",
                ));
            }
            Err(err) => return Err(err.into()),
        }
        if !tx
            .referrals()
            .reaching(client, &[referrer])
            .await?
            .is_empty()
        {
            return Err(ServiceError::rejected(
                CYCLE,
                "Так получится круг: выбранный клиент уже в цепочке приглашённых этого клиента",
            ));
        }
        let previous = tx.referrals().lock_referrer(client).await?;
        if previous == Some(referrer) {
            tx.commit().await?;
            return Ok(ReferrerChange { changed: false });
        }
        tx.referrals()
            .set(client, referrer, admin_of(actor))
            .await?;
        let partner = self
            .services
            .modules()
            .is_enabled(ModuleId::Referral)
            .then_some(referrer);
        friend_discount::reassigned(&mut tx, client, partner, admin_of(actor)).await?;
        let mut ids = vec![client, referrer];
        ids.extend(previous);
        let people = tx.clients().people(&ids).await?;
        tx.audit()
            .record(&actor.audit(
                referral_audit::REFERRER_SET,
                audit_entity::CLIENT,
                Some(client.0),
                serde_json::json!({
                    "from": { "referrer": previous.map(|id| person_label(people.get(&id), id)) },
                    "to": { "referrer": person_label(people.get(&referrer), referrer) },
                    "invitee": person_label(people.get(&client), client),
                    "referrer_id": referrer.0,
                    "previous_referrer_id": previous.map(|id| id.0),
                }),
            ))
            .await?;
        tx.commit().await?;
        Ok(ReferrerChange { changed: true })
    }

    pub async fn remove_referrer(
        &self,
        client: ClientId,
        expected: Option<ClientId>,
        actor: Actor,
    ) -> ServiceResult<ReferrerChange> {
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::Referrals, 0).await?;
        let Some(previous) = tx.referrals().lock_referrer(client).await? else {
            if expected.is_none() {
                tx.clients().get(client).await?;
            }
            tx.commit().await?;
            return Ok(ReferrerChange { changed: false });
        };
        if expected.is_some_and(|referrer| referrer != previous) {
            return Err(ServiceError::rejected(
                NOT_INVITED,
                "Этого клиента уже нет среди приглашённых: список обновлён",
            ));
        }
        tx.referrals().remove(client).await?;
        friend_discount::reassigned(&mut tx, client, None, admin_of(actor)).await?;
        let people = tx.clients().people(&[client, previous]).await?;
        tx.audit()
            .record(&actor.audit(
                referral_audit::REFERRER_REMOVED,
                audit_entity::CLIENT,
                Some(client.0),
                serde_json::json!({
                    "from": { "referrer": person_label(people.get(&previous), previous) },
                    "to": { "referrer": serde_json::Value::Null },
                    "invitee": person_label(people.get(&client), client),
                    "previous_referrer_id": previous.0,
                }),
            ))
            .await?;
        tx.commit().await?;
        Ok(ReferrerChange { changed: true })
    }

    pub async fn adjust_balance(
        &self,
        client: ClientId,
        change: &BalanceAdjust,
        admin: AdminId,
    ) -> ServiceResult<BalanceAdjusted> {
        if !self.services.modules().is_enabled(ModuleId::Referral) {
            return Err(ServiceError::rejected(
                DISABLED,
                "Модуль «Рефералы» выключен: реферальный баланс сейчас не меняется",
            ));
        }
        let currency = self.services.settings().currency;
        let delta = change.delta;
        if delta.currency != currency {
            return Err(ServiceError::rejected(
                CURRENCY,
                format!("баланс ведётся в {currency}"),
            ));
        }
        if delta.minor == 0 || delta.minor.abs() > ADJUST_MAX_MINOR {
            return Err(ServiceError::rejected(
                AMOUNT,
                format!(
                    "Сумма должна быть больше нуля и не больше {}",
                    format::money(Money::new(ADJUST_MAX_MINOR, currency))
                ),
            ));
        }
        let reason = change.reason.trim();
        if reason.is_empty() || reason.chars().count() > REASON_MAX {
            return Err(ServiceError::rejected(
                REASON,
                format!("Укажите причину, до {REASON_MAX} символов"),
            ));
        }
        let mut tx = self.services.store().begin().await?;
        tx.clients().get(client).await?;
        let free = referral::lock_free(&mut tx, client, currency).await?;
        let key = format!("referral_adjust:{}:{}", client.0, change.request_id);
        if tx.ledger().credited_by_key(&key).await?.is_some() {
            let balance = tx
                .ledger()
                .balance(client, Wallet::Referral, currency)
                .await?;
            tx.commit().await?;
            return Ok(BalanceAdjusted {
                balance,
                repeated: true,
            });
        }
        let not_enough = || {
            ServiceError::rejected(
                NOT_ENOUGH,
                format!(
                    "Списать можно не больше {}",
                    format::money(Money::new(free.minor.max(0), currency))
                ),
            )
        };
        if delta.minor < 0 && -delta.minor > free.minor {
            return Err(not_enough());
        }
        let appended = match tx
            .ledger()
            .append(&NewLedgerEntry {
                client_id: client,
                wallet: Wallet::Referral,
                amount: delta,
                kind: LedgerKind::AdminAdjust,
                order_id: None,
                payment_id: None,
                admin_id: Some(admin),
                comment: Some(reason.to_string()),
                idempotency_key: Some(key),
            })
            .await
        {
            Ok(appended) => appended,
            Err(StoreError::InsufficientFunds) => return Err(not_enough()),
            Err(err) => return Err(err.into()),
        };
        if !appended.duplicate {
            let credit = delta.minor > 0;
            let notify = credit && change.notify;
            tx.events()
                .push(&DomainEvent::BalanceChanged {
                    client_id: client,
                    wallet: Wallet::Referral,
                    kind: LedgerKind::AdminAdjust,
                    delta,
                })
                .await?;
            let mut details = serde_json::json!({
                "amount": Money::new(delta.minor.abs(), currency),
                "reason": reason,
                "balance": appended.balance_after,
            });
            if credit {
                details["notified"] = serde_json::Value::Bool(notify);
            }
            tx.audit()
                .record(&Actor::Admin(admin).audit(
                    if credit {
                        referral_audit::BALANCE_CREDITED
                    } else {
                        referral_audit::BALANCE_DEBITED
                    },
                    audit_entity::CLIENT,
                    Some(client.0),
                    details,
                ))
                .await?;
            if notify {
                tx.jobs()
                    .enqueue(
                        &JobPayload::Notify {
                            client_id: client,
                            template: referral::TEMPLATE_ADMIN_CREDIT.into(),
                            params: serde_json::json!({ "amount": delta }),
                        },
                        None,
                    )
                    .await?;
            }
        }
        tx.commit().await?;
        Ok(BalanceAdjusted {
            balance: appended.balance_after,
            repeated: appended.duplicate,
        })
    }

    pub async fn transfer_from_main(
        &self,
        client: ClientId,
        change: &FromMain,
        admin: AdminId,
    ) -> ServiceResult<FromMainDone> {
        if !self.services.modules().is_enabled(ModuleId::Referral) {
            return Err(ServiceError::rejected(
                DISABLED,
                "Модуль «Рефералы» выключен: реферальный баланс сейчас не меняется",
            ));
        }
        let currency = self.services.settings().currency;
        let amount = change.amount;
        if amount.currency != currency {
            return Err(ServiceError::rejected(
                CURRENCY,
                format!("баланс ведётся в {currency}"),
            ));
        }
        if amount.minor <= 0 || amount.minor > ADJUST_MAX_MINOR {
            return Err(ServiceError::rejected(
                AMOUNT,
                format!(
                    "Сумма должна быть больше нуля и не больше {}",
                    format::money(Money::new(ADJUST_MAX_MINOR, currency))
                ),
            ));
        }
        let reason = change.reason.trim();
        if reason.is_empty() || reason.chars().count() > REASON_MAX {
            return Err(ServiceError::rejected(
                REASON,
                format!("Укажите причину, до {REASON_MAX} символов"),
            ));
        }
        let mut tx = self.services.store().begin().await?;
        tx.clients().get(client).await?;
        tx.lock(LockSpace::Client, client.0).await?;
        let key = format!("referral_from_main:{}:{}", client.0, change.request_id);
        let out_key = format!("{key}:out");
        let in_key = format!("{key}:in");
        if tx.ledger().credited_by_key(&out_key).await?.is_some() {
            let (balance, referral_balance) = wallets(&mut tx, client, currency).await?;
            tx.commit().await?;
            return Ok(FromMainDone {
                balance,
                referral_balance,
                repeated: true,
            });
        }
        let main = tx.ledger().balance(client, Wallet::Main, currency).await?;
        let not_enough = |main: Money| {
            ServiceError::rejected(
                MAIN_NOT_ENOUGH,
                if main.minor > 0 {
                    format!(
                        "На основном балансе только {}",
                        format::money(Money::new(main.minor, currency))
                    )
                } else {
                    "На основном балансе нет денег".to_string()
                },
            )
        };
        if amount.minor > main.minor {
            return Err(not_enough(main));
        }
        let taken = match tx
            .ledger()
            .append(&NewLedgerEntry {
                client_id: client,
                wallet: Wallet::Main,
                amount: Money::new(-amount.minor, currency),
                kind: LedgerKind::MainToReferralOut,
                order_id: None,
                payment_id: None,
                admin_id: Some(admin),
                comment: Some(reason.to_string()),
                idempotency_key: Some(out_key),
            })
            .await
        {
            Ok(taken) => taken,
            Err(StoreError::InsufficientFunds) => return Err(not_enough(main)),
            Err(err) => return Err(err.into()),
        };
        if taken.duplicate {
            let (balance, referral_balance) = wallets(&mut tx, client, currency).await?;
            tx.commit().await?;
            return Ok(FromMainDone {
                balance,
                referral_balance,
                repeated: true,
            });
        }
        let given = tx
            .ledger()
            .append(&NewLedgerEntry {
                client_id: client,
                wallet: Wallet::Referral,
                amount,
                kind: LedgerKind::MainToReferralIn,
                order_id: None,
                payment_id: None,
                admin_id: Some(admin),
                comment: Some(reason.to_string()),
                idempotency_key: Some(in_key),
            })
            .await?;
        for (wallet, kind, delta) in [
            (
                Wallet::Main,
                LedgerKind::MainToReferralOut,
                Money::new(-amount.minor, currency),
            ),
            (Wallet::Referral, LedgerKind::MainToReferralIn, amount),
        ] {
            tx.events()
                .push(&DomainEvent::BalanceChanged {
                    client_id: client,
                    wallet,
                    kind,
                    delta,
                })
                .await?;
        }
        let before = |after: Money, change: i64| Money::new(after.minor + change, currency);
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                referral_audit::FROM_MAIN,
                audit_entity::CLIENT,
                Some(client.0),
                serde_json::json!({
                    "amount": amount,
                    "reason": reason,
                    "from": {
                        "main": before(taken.balance_after, amount.minor),
                        "referral": before(given.balance_after, -amount.minor),
                    },
                    "to": {
                        "main": taken.balance_after,
                        "referral": given.balance_after,
                    },
                }),
            ))
            .await?;
        tx.commit().await?;
        Ok(FromMainDone {
            balance: taken.balance_after,
            referral_balance: given.balance_after,
            repeated: false,
        })
    }
}

async fn wallets(
    db: &mut impl Db,
    client: ClientId,
    currency: sn_domain::money::Currency,
) -> ServiceResult<(Money, Money)> {
    let main = db.ledger().balance(client, Wallet::Main, currency).await?;
    let referral = db
        .ledger()
        .balance(client, Wallet::Referral, currency)
        .await?;
    Ok((main, referral))
}

async fn inviter_of(
    conn: &mut impl Db,
    client: ClientId,
    link: ReferralLink,
) -> ServiceResult<Inviter> {
    let people = conn.clients().people(&[link.referrer_id]).await?;
    let person = people
        .get(&link.referrer_id)
        .cloned()
        .unwrap_or_else(|| someone(link.referrer_id));
    let manual = link.set_at.map(|at| ManualLink {
        at,
        by: link.set_by_email.clone(),
    });
    let (source, code) = if manual.is_some() {
        (None, None)
    } else {
        let origin = conn.referrals().origin(client).await?;
        let source = match origin.source {
            Some(source) => Some(source),
            None => Some(
                conn.clients()
                    .get(client)
                    .await?
                    .registration_source
                    .as_str()
                    .to_string(),
            ),
        };
        (
            source,
            origin
                .start_param
                .as_deref()
                .and_then(start_param::referral_code),
        )
    };
    Ok(Inviter {
        client: person,
        blocked: link.referrer_blocked,
        deleted: link.referrer_deleted,
        linked_at: link.linked_at,
        source,
        code,
        manual,
    })
}

async fn gifts_of(conn: &mut impl Db, client: ClientId) -> ServiceResult<Option<ReferralGifts>> {
    let on = terms::current(conn).await?.model == Model::Gift;
    let counts = rewards::counts(conn, Some(client)).await?;
    Ok((on || counts.any()).then_some(ReferralGifts { on, counts }))
}

async fn invited_page(
    conn: &mut impl Db,
    client: ClientId,
    page: Page<InvitedClient>,
    money: bool,
) -> ServiceResult<Page<Invited>> {
    let ids: Vec<ClientId> = page.items.iter().map(|row| row.client_id).collect();
    let mut people: HashMap<ClientId, ClientPerson> = conn.clients().people(&ids).await?;
    let mut gifts = if money {
        rewards::for_friends(conn, client, &ids).await?
    } else {
        HashMap::new()
    };
    let items = page
        .items
        .into_iter()
        .map(|row| Invited {
            client: people
                .remove(&row.client_id)
                .unwrap_or_else(|| someone(row.client_id)),
            joined_at: row.joined_at,
            manual_at: row.set_at,
            blocked: row.blocked,
            deleted: row.deleted,
            paid: money.then_some(row.paid),
            bonus: money.then_some(row.bonus),
            gift: gifts.remove(&row.client_id),
        })
        .collect();
    Ok(Page {
        items,
        next: page.next,
    })
}
