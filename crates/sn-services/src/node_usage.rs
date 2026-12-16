use crate::error::ServiceResult;
use chrono::{Duration, NaiveDate};
use sn_domain::ids::RemnaUserId;
use sn_remnawave::{DateRange, RemnawaveApi};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub(crate) const KEPT_DAYS: i64 = 13;

pub(crate) fn days(from: NaiveDate, today: NaiveDate) -> Vec<NaiveDate> {
    let first = from.max(today - Duration::days(KEPT_DAYS - 1)).min(today);
    first.iter_days().take_while(|day| *day <= today).collect()
}

pub(crate) async fn by_node(
    remna: &dyn RemnawaveApi,
    nodes: &[Uuid],
    day: NaiveDate,
    wanted: &HashSet<RemnaUserId>,
) -> ServiceResult<HashMap<RemnaUserId, HashMap<Uuid, u64>>> {
    let mut found: HashMap<RemnaUserId, HashMap<Uuid, u64>> = HashMap::new();
    if nodes.is_empty() || wanted.is_empty() {
        return Ok(found);
    }
    let usage = remna
        .node_users_usage(
            nodes,
            DateRange {
                start: day,
                end: day,
            },
        )
        .await?;
    for node in usage.nodes {
        for user in node.users.iter().filter(|user| wanted.contains(&user.id)) {
            let bytes = u64::try_from(user.total_bytes).unwrap_or(0);
            *found
                .entry(user.id)
                .or_default()
                .entry(node.uuid)
                .or_default() += bytes;
        }
    }
    Ok(found)
}
