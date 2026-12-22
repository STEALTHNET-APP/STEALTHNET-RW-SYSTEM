use super::*;
use crate::checkout::single_subscription;
use sn_domain::access::ClientPrincipal;
use sn_domain::subscription::Subscription;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinWay {
    Subscription,
    Days,
    Support,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JoinOffer {
    pub id: Uuid,
    pub number: i64,
    pub tariff: Option<String>,
    pub expire_at: Option<DateTime<Utc>>,
    pub days: u32,
    pub way: JoinWay,
}

struct Plan {
    way: JoinWay,
    order: Order,
    guest: Subscription,
    target: Option<SubscriptionId>,
    days: u32,
}

fn days_left(expire_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> u32 {
    let seconds = expire_at.map_or(0, |at| (at - now).num_seconds().max(0));
    u32::try_from((seconds + 86_399) / 86_400).unwrap_or(0)
}

fn unavailable() -> ServiceError {
    rejected(
        "guest_buy.join",
        "Эту покупку уже нельзя добавить: обновите страницу",
    )
}

impl GuestBuy<'_> {
    async fn verified_emails(&self, client_id: ClientId) -> ServiceResult<Vec<String>> {
        let mut conn = self.services.store().conn().await?;
        Ok(conn
            .clients()
            .identities(client_id)
            .await?
            .into_iter()
            .filter(|identity| identity.kind == IdentityKind::Email && identity.verified)
            .map(|identity| identity.value)
            .collect())
    }

    async fn waiting(&self, client_id: ClientId) -> ServiceResult<Vec<GuestPurchase>> {
        let mut found = Vec::new();
        for email in self.verified_emails(client_id).await? {
            let mut conn = self.services.store().conn().await?;
            found.extend(
                conn.guest_purchases()
                    .open_by_email(&email)
                    .await?
                    .into_iter()
                    .filter(|purchase| {
                        purchase.client_id != client_id
                            && purchase.delivered_at.is_some()
                            && purchase.owner_id.is_none_or(|owner| owner == client_id)
                    }),
            );
        }
        Ok(found)
    }

    async fn plan(&self, owner: ClientId, purchase: &GuestPurchase) -> ServiceResult<Option<Plan>> {
        let now = self.services.now();
        let mut conn = self.services.store().conn().await?;
        let Some(order_id) = purchase.order_id else {
            return Ok(None);
        };
        let order = conn.orders().get(order_id).await?;
        let Some(subscription_id) = order.subscription_id else {
            return Ok(None);
        };
        let guest = conn.subscriptions().get(subscription_id).await?;
        let resumed = purchase.owner_id.is_some();
        if guest.ended_at.is_some() && !resumed {
            return Ok(None);
        }
        let days = purchase
            .joined_days
            .unwrap_or_else(|| days_left(guest.mirror.expire_at, now));
        let current = match order.snapshot.as_ref() {
            Some(snapshot) if !self.services.settings().multi_subscriptions || resumed => {
                single_subscription(&mut conn, owner, snapshot.category_id)
                    .await?
                    .map(|(current, _)| current)
                    .filter(|current| resumed || current.mirror.expire_at.is_none_or(|at| at > now))
            }
            _ => None,
        };
        let (way, target) = match current {
            None => (JoinWay::Subscription, None),
            Some(current) if current.tariff_id == guest.tariff_id && days > 0 => {
                (JoinWay::Days, Some(current.id))
            }
            Some(_) => (JoinWay::Support, None),
        };
        Ok(Some(Plan {
            way,
            order,
            guest,
            target,
            days,
        }))
    }

    pub async fn offers(&self, client: &ClientPrincipal) -> ServiceResult<Vec<JoinOffer>> {
        let mut offers = Vec::new();
        for purchase in self.waiting(client.client_id).await? {
            let Some(plan) = self.plan(client.client_id, &purchase).await? else {
                continue;
            };
            offers.push(JoinOffer {
                id: purchase.public_id,
                number: plan.order.id.0,
                tariff: plan.order.snapshot.as_ref().map(|s| s.name.clone()),
                expire_at: plan.guest.mirror.expire_at,
                days: plan.days,
                way: plan.way,
            });
        }
        Ok(offers)
    }

    pub async fn join(&self, client: &ClientPrincipal, id: Uuid) -> ServiceResult<JoinWay> {
        let owner = client.client_id;
        let purchase = self
            .waiting(owner)
            .await?
            .into_iter()
            .find(|purchase| purchase.public_id == id)
            .ok_or_else(unavailable)?;
        let plan = self.plan(owner, &purchase).await?.ok_or_else(unavailable)?;
        match (plan.way, plan.target) {
            (JoinWay::Support, _) => Err(rejected(
                "guest_buy.join_support",
                "Куплен другой тариф, поэтому сложить дни нельзя. Подписка работает отдельно по своему ключу, а поддержка поможет её перенести",
            )),
            (JoinWay::Days, Some(target)) => {
                self.join_days(owner, &purchase, &plan, target).await?;
                Ok(JoinWay::Days)
            }
            _ => {
                self.join_subscription(owner, &purchase, &plan).await?;
                Ok(JoinWay::Subscription)
            }
        }
    }

    async fn claim(
        &self,
        tx: &mut Tx,
        owner: ClientId,
        purchase: &GuestPurchase,
        days: Option<u32>,
    ) -> ServiceResult<bool> {
        let now = self.services.now();
        let fresh = tx.guest_purchases().lock(purchase.id).await?;
        if fresh.owner_id == Some(owner) && fresh.joined_days.is_some() && days.is_some() {
            return Ok(fresh.days_added_at.is_none());
        }
        if !fresh.is_open() || fresh.email != purchase.email {
            return Err(unavailable());
        }
        tx.guest_purchases()
            .join(purchase.id, owner, days, now)
            .await?;
        tx.audit()
            .record(&Actor::Client(owner).audit(
                "guest_buy.join",
                "client",
                Some(owner.0),
                serde_json::json!({
                    "guest_client_id": purchase.client_id,
                    "order_id": purchase.order_id,
                    "days": days,
                }),
            ))
            .await?;
        Ok(true)
    }

    async fn join_subscription(
        &self,
        owner: ClientId,
        purchase: &GuestPurchase,
        plan: &Plan,
    ) -> ServiceResult<()> {
        let now = self.services.now();
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::Client, owner.0).await?;
        self.claim(&mut tx, owner, purchase, None).await?;
        let guest = tx.subscriptions().get(plan.guest.id).await?;
        if guest.ended_at.is_some() {
            return Err(unavailable());
        }
        tx.guest_purchases()
            .hand_over(purchase.client_id, owner, None, now)
            .await?;
        crate::remna_contacts::queue(&mut tx, owner).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn join_days(
        &self,
        owner: ClientId,
        purchase: &GuestPurchase,
        plan: &Plan,
        target: SubscriptionId,
    ) -> ServiceResult<()> {
        let mut guard = self.services.store().begin().await?;
        guard.lock(LockSpace::GuestPurchase, purchase.id).await?;
        let mut tx = self.services.store().begin().await?;
        let add = self
            .claim(&mut tx, owner, purchase, Some(plan.days))
            .await?;
        tx.commit().await?;
        if add {
            self.services
                .subscriptions()
                .add_days(target, plan.days, Actor::System)
                .await?;
            let mut conn = self.services.store().conn().await?;
            conn.guest_purchases()
                .days_added(purchase.id, self.services.now())
                .await?;
        }
        if plan.guest.ended_at.is_none()
            && let Err(err) = self
                .services
                .subscriptions()
                .end_by_admin(plan.guest.id, Actor::System)
                .await
        {
            tracing::warn!(subscription = %plan.guest.id, error = %err, "отдельная подписка после сложения дней не закрыта");
        }
        let mut tx = self.services.store().begin().await?;
        tx.guest_purchases()
            .hand_over(purchase.client_id, owner, Some(target), self.services.now())
            .await?;
        tx.commit().await?;
        guard.rollback().await?;
        Ok(())
    }
}
