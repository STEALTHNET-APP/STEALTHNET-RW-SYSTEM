use crate::error::ServiceResult;
use crate::services::Services;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::ids::ClientId;
use sn_domain::money::Money;
use sn_store::{ClientPerson, Db, NetworkState};
use std::collections::{HashMap, HashSet};

pub const DEPTH: usize = 3;
pub const CHILDREN: i64 = 12;
pub const CHILDREN_MIN: i64 = 2;
pub const NODES_MAX: i64 = 100;
pub const BRANCH_MAX: i64 = 10_000;
pub const MORE: i64 = 50;
pub const ACTIVE: i64 = 12;
pub const ABOVE: i32 = 12;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NetworkNode {
    #[serde(flatten)]
    pub client: ClientPerson,
    pub parent: Option<ClientId>,
    pub invited: i64,
    pub joined_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paid: Option<bool>,
    pub state: NetworkState,
    pub deleted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub earned: Option<Money>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Network {
    pub root: ClientId,
    pub above: Vec<NetworkNode>,
    pub above_more: bool,
    pub looped: bool,
    pub nodes: Vec<NetworkNode>,
    pub loaded: HashMap<ClientId, i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NetworkPage {
    pub nodes: Vec<NetworkNode>,
    pub next: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Branch {
    pub people: i64,
    pub more: bool,
}

pub struct ReferralNetwork<'a> {
    services: &'a Services,
}

impl<'a> ReferralNetwork<'a> {
    pub fn new(services: &'a Services) -> Self {
        ReferralNetwork { services }
    }

    async fn nodes(
        &self,
        db: &mut impl Db,
        placed: &[(ClientId, Option<ClientId>)],
        money: bool,
    ) -> ServiceResult<Vec<NetworkNode>> {
        let ids: Vec<ClientId> = placed.iter().map(|(id, _)| *id).collect();
        let facts = db.referral_network().facts(&ids).await?;
        let mut people = db.clients().people(&ids).await?;
        let currency = self.services.settings().currency;
        let earned = if money {
            Some(db.referral_network().earned(&ids, currency).await?)
        } else {
            None
        };
        Ok(placed
            .iter()
            .filter_map(|(id, parent)| {
                let fact = facts.get(id)?;
                let client = people.remove(id)?;
                Some(NetworkNode {
                    client,
                    parent: *parent,
                    invited: fact.invited,
                    joined_at: fact.joined_at,
                    paid: money.then_some(fact.paid),
                    state: fact.state,
                    deleted: fact.deleted,
                    earned: earned
                        .as_ref()
                        .map(|earned| Money::new(earned.get(id).copied().unwrap_or(0), currency)),
                })
            })
            .collect())
    }

    pub async fn most_active(&self, after: i64, money: bool) -> ServiceResult<NetworkPage> {
        let mut conn = self.services.store().conn().await?;
        let mut ids = conn
            .referral_network()
            .most_active(after, ACTIVE + 1)
            .await?;
        let more = ids.len() > ACTIVE as usize;
        ids.truncate(ACTIVE as usize);
        let placed: Vec<_> = ids.into_iter().map(|id| (id, None)).collect();
        Ok(NetworkPage {
            nodes: self.nodes(&mut conn, &placed, money).await?,
            next: more.then_some(after.max(0) + ACTIVE),
        })
    }

    pub async fn around(&self, root: ClientId, money: bool) -> ServiceResult<Network> {
        let mut conn = self.services.store().conn().await?;
        conn.clients().get(root).await?;
        let above = conn.referral_network().above(root, ABOVE).await?;
        let mut placed: Vec<(ClientId, Option<ClientId>)> = vec![(root, None)];
        let mut seen: HashSet<ClientId> = HashSet::from([root]);
        let mut loaded = HashMap::new();
        let mut level = vec![root];
        for _ in 0..DEPTH {
            let facts = conn.referral_network().facts(&level).await?;
            level.retain(|id| facts.get(id).is_some_and(|fact| fact.invited > 0));
            let parents = i64::try_from(level.len()).unwrap_or(i64::MAX);
            let room = NODES_MAX - i64::try_from(placed.len()).unwrap_or(i64::MAX);
            let limit = CHILDREN.min(room / parents.max(1));
            if level.is_empty() || limit < CHILDREN_MIN {
                break;
            }
            let found = conn.referral_network().children(&level, 0, limit).await?;
            let mut next = Vec::new();
            for child in found {
                *loaded.entry(child.parent).or_insert(0) += 1;
                if seen.insert(child.client) {
                    placed.push((child.client, Some(child.parent)));
                    next.push(child.client);
                }
            }
            level = next;
        }
        let nodes = self.nodes(&mut conn, &placed, money).await?;
        let chain: Vec<_> = above
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, index.checked_sub(1).map(|up| above[up])))
            .collect();
        let top = above.first().copied().unwrap_or(root);
        let over_top = conn
            .referral_network()
            .facts(&[top])
            .await?
            .get(&top)
            .and_then(|facts| facts.referrer);
        let looped = over_top.is_some_and(|up| up == root || above.contains(&up));
        Ok(Network {
            root,
            above: self.nodes(&mut conn, &chain, money).await?,
            above_more: over_top.is_some() && !looped,
            looped,
            nodes,
            loaded,
        })
    }

    pub async fn branch(&self, client: ClientId) -> ServiceResult<Branch> {
        let mut conn = self.services.store().conn().await?;
        let people = conn
            .referral_network()
            .branch(client, BRANCH_MAX + 1)
            .await?;
        Ok(Branch {
            people: people.min(BRANCH_MAX),
            more: people > BRANCH_MAX,
        })
    }

    pub async fn children(
        &self,
        parent: ClientId,
        after: i64,
        money: bool,
    ) -> ServiceResult<NetworkPage> {
        let mut conn = self.services.store().conn().await?;
        let mut found = conn
            .referral_network()
            .children(&[parent], after, MORE + 1)
            .await?;
        let more = found.len() > MORE as usize;
        found.truncate(MORE as usize);
        let placed: Vec<_> = found
            .into_iter()
            .map(|child| (child.client, Some(child.parent)))
            .collect();
        Ok(NetworkPage {
            nodes: self.nodes(&mut conn, &placed, money).await?,
            next: more.then_some(after.max(0) + MORE),
        })
    }
}
