use super::{Checkout, trial_snapshot};
use crate::error::{ServiceError, ServiceResult};
use chrono::{DateTime, Utc};
use sn_domain::client::{IdentityKind, proven_identities};
use sn_domain::ids::{ClientId, OrderId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_domain::money::Money;
use sn_domain::order::{NewOrder, OrderKind, OrderStatus, PurchaseIntent};
use sn_domain::pricing::Quote;
use sn_domain::settings::{TRIAL_NAME, TrialSettings, TrialVariant};
use sn_domain::subscription::{Subscription, SubscriptionKind, SubscriptionStatus};
use sn_store::{Db, TrialRecords, Tx};
use std::collections::HashMap;

enum Room {
    Preparing,
    Running,
    Subscribed,
    Closed,
    Free(Option<SubscriptionId>),
}

impl Room {
    fn refusal(&self) -> Option<ServiceError> {
        Some(match self {
            Room::Free(_) => return None,
            Room::Preparing => ServiceError::rejected(
                "trial.preparing",
                "Предыдущий заказ ещё оформляется. Попробуйте через минуту",
            ),
            Room::Running => ServiceError::rejected(
                "trial.running",
                "Следующий пробный период можно включить, когда закончится нынешний",
            ),
            Room::Subscribed => ServiceError::rejected(
                "trial.subscribed",
                "Пробный период можно включить, когда закончится подписка",
            ),
            Room::Closed => {
                ServiceError::rejected("trial.disabled", "Пробный период сейчас недоступен")
            }
        })
    }
}

fn running(subscription: &Subscription, now: DateTime<Utc>) -> bool {
    subscription.ended_at.is_none()
        && subscription
            .mirror
            .expire_at
            .is_none_or(|expire_at| expire_at > now)
}

struct Used {
    all: bool,
    variants: Vec<u32>,
}

impl Used {
    fn of(trial: &TrialSettings, records: TrialRecords) -> Used {
        let mut used = Used {
            all: records.all,
            variants: records.variants,
        };
        for name in records.earlier {
            let found = name.map_or_else(Vec::new, |name| trial.numbers_named(&name));
            used.all |= found.is_empty();
            used.variants.extend(found);
        }
        let namesakes: Vec<u32> = trial
            .variants
            .iter()
            .filter(|v| {
                trial
                    .numbers_of(v)
                    .iter()
                    .any(|id| used.variants.contains(id))
            })
            .map(|v| v.id)
            .collect();
        used.variants.extend(namesakes);
        used.variants.sort_unstable();
        used.variants.dedup();
        used
    }

    fn has(&self, variant: u32) -> bool {
        self.all || self.variants.contains(&variant)
    }
}

fn used_error() -> ServiceError {
    ServiceError::rejected("trial.used", "Пробный период уже был использован")
}

fn picked<'v>(
    offered: &[&'v TrialVariant],
    used: &Used,
    wanted: Option<u32>,
) -> ServiceResult<&'v TrialVariant> {
    let left: Vec<&TrialVariant> = offered
        .iter()
        .copied()
        .filter(|v| !used.has(v.id))
        .collect();
    match (wanted, left.as_slice()) {
        (_, []) => Err(used_error()),
        (Some(id), _) => left.iter().copied().find(|v| v.id == id).ok_or_else(|| {
            match offered.iter().any(|v| v.id == id) {
                true => ServiceError::rejected(
                    "trial.variant_used",
                    "Этот вариант пробного периода уже был использован",
                ),
                false => ServiceError::rejected(
                    "trial.variant_unavailable",
                    "Этот вариант пробного периода сейчас недоступен, выберите другой",
                ),
            }
        }),
        (None, [only]) => Ok(*only),
        (None, _) => Err(ServiceError::rejected(
            "trial.variant_required",
            "Выберите вариант пробного периода",
        )),
    }
}

impl Checkout<'_> {
    async fn trial_room(&self, db: &mut impl Db, client_id: ClientId) -> ServiceResult<Room> {
        let settings = self.services.settings();
        let now = self.services.now();
        if db.orders().delivery_underway(client_id).await? {
            return Ok(Room::Preparing);
        }
        let open: Vec<Subscription> = db
            .subscriptions()
            .by_client(client_id)
            .await?
            .into_iter()
            .filter(|s| s.ended_at.is_none())
            .collect();
        if open
            .iter()
            .any(|s| s.mirror.status == Some(SubscriptionStatus::Disabled))
        {
            return Ok(Room::Closed);
        }
        let trial = |s: &&Subscription| s.kind == SubscriptionKind::Trial;
        let multi = settings.multi_subscriptions;
        let beside = settings.trial.beside_subscription(multi);
        if !beside && open.iter().filter(trial).any(|s| running(s, now)) {
            return Ok(Room::Running);
        }
        if !beside && open.iter().any(|s| running(s, now)) {
            return Ok(Room::Subscribed);
        }
        let ended = open.iter().filter(trial).filter(|s| !running(s, now));
        let target = match ended.map(|s| s.id).max() {
            Some(id) => Some(id),
            None if multi => None,
            None => open.iter().map(|s| s.id).max(),
        };
        if let Some(id) = target
            && crate::renewals::live_link(db, id).await?.is_some()
        {
            return Ok(Room::Subscribed);
        }
        Ok(Room::Free(target))
    }

    pub(super) fn trial_to_replace(
        &self,
        subscriptions: Vec<Subscription>,
    ) -> Option<Subscription> {
        let mut trials = subscriptions
            .into_iter()
            .filter(|s| s.kind == SubscriptionKind::Trial && s.ended_at.is_none());
        if self.services.settings().trial.each_variant {
            trials.min_by_key(|s| (s.mirror.expire_at.is_none(), s.mirror.expire_at, s.id))
        } else {
            trials.next()
        }
    }

    pub async fn trial_names(
        &self,
        db: &mut impl Db,
        subscriptions: &[Subscription],
    ) -> ServiceResult<HashMap<SubscriptionId, String>> {
        if !self.services.settings().trial.each_variant {
            return Ok(HashMap::new());
        }
        let trials: Vec<SubscriptionId> = subscriptions
            .iter()
            .filter(|s| s.kind == SubscriptionKind::Trial)
            .map(|s| s.id)
            .collect();
        if trials.is_empty() {
            return Ok(HashMap::new());
        }
        Ok(db
            .trials()
            .names_of(&trials)
            .await?
            .into_iter()
            .filter(|(_, name)| name != TRIAL_NAME)
            .collect())
    }

    pub(super) async fn variants_left(
        &self,
        db: &mut impl Db,
        client_id: ClientId,
    ) -> ServiceResult<Vec<TrialVariant>> {
        let settings = self.services.settings();
        let offered = settings.trial.offered();
        if offered.is_empty() || db.clients().get(client_id).await?.is_blocked() {
            return Ok(Vec::new());
        }
        let identities = proven_identities(db.clients().identities(client_id).await?);
        if identities.is_empty() {
            return Ok(Vec::new());
        }
        let used = Used::of(
            &settings.trial,
            db.trials().used(client_id, &identities).await?,
        );
        let left: Vec<TrialVariant> = offered
            .into_iter()
            .filter(|v| !used.has(v.id))
            .cloned()
            .collect();
        if left.is_empty() || self.trial_room(db, client_id).await?.refusal().is_some() {
            return Ok(Vec::new());
        }
        Ok(left)
    }

    pub async fn trial_variants(&self, client_id: ClientId) -> ServiceResult<Vec<TrialVariant>> {
        if !self.services.settings().trial.each_variant {
            let open = self.trial_open(client_id).await?;
            let settings = self.services.settings();
            return Ok(match open {
                true => settings.trial.offered().into_iter().cloned().collect(),
                false => Vec::new(),
            });
        }
        let mut conn = self.services.store().conn().await?;
        self.variants_left(&mut conn, client_id).await
    }

    pub(super) async fn claim_one(
        &self,
        tx: &mut Tx,
        client_id: ClientId,
        identities: &[(IdentityKind, String)],
        offered: &[&TrialVariant],
        wanted: Option<u32>,
    ) -> ServiceResult<(TrialVariant, Option<SubscriptionId>)> {
        let room = self.trial_room(tx, client_id).await?;
        if let Some(refusal) = room.refusal() {
            return Err(refusal);
        }
        let used = Used::of(
            &self.services.settings().trial,
            tx.trials().used(client_id, identities).await?,
        );
        let variant = picked(offered, &used, wanted)?.clone();
        let target = match room {
            Room::Free(Some(id)) => {
                let subscription = tx.subscriptions().lock(id).await?;
                if running(&subscription, self.services.now()) {
                    return Err(Room::Subscribed.refusal().unwrap_or_else(used_error));
                }
                subscription.ended_at.is_none().then_some(id)
            }
            _ => None,
        };
        if !tx
            .trials()
            .claim_variant(client_id, identities, variant.id, &used.variants)
            .await?
        {
            return Err(used_error());
        }
        Ok((variant, target))
    }

    pub(super) async fn order_trial(
        &self,
        mut tx: Tx,
        client_id: ClientId,
        variant: &TrialVariant,
        target: Option<SubscriptionId>,
    ) -> ServiceResult<OrderId> {
        let currency = self.services.settings().currency;
        let order = tx
            .orders()
            .create(&NewOrder {
                client_id,
                subscription_id: target,
                kind: OrderKind::Trial,
                intent: PurchaseIntent::Trial,
                quote: Quote {
                    currency,
                    lines: Vec::new(),
                    subtotal: Money::zero(currency),
                    discount: Money::zero(currency),
                    total: Money::zero(currency),
                    stars: None,
                    days: variant.days,
                    extra_devices: 0,
                },
                snapshot: Some(trial_snapshot(variant)),
            })
            .await?;
        tx.orders().transition(order.id, OrderStatus::Paid).await?;
        tx.jobs()
            .enqueue(&JobPayload::FulfillOrder { order_id: order.id }, None)
            .await?;
        tx.commit().await?;
        Ok(order.id)
    }
}
