use super::links::UtmLink;
use crate::catalog::analytics::campaigns::CampaignRow;
use crate::catalog::analytics::sources::SourceStat;
use crate::catalog::start_param::Utm;
use serde::Serialize;
use sn_domain::access::same_source;
use sn_store::{Db, StoreResult};

const LIMIT: i64 = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope<'a> {
    All,
    Links(&'a [i64]),
    Sources(&'a [String]),
}

fn listed(sources: &[String], source: &str) -> bool {
    sources.iter().any(|own| same_source(own, source))
}

impl Scope<'_> {
    pub fn link(&self, link: &UtmLink) -> bool {
        match self {
            Scope::All => true,
            Scope::Links(ids) => ids.contains(&link.id),
            Scope::Sources(sources) => listed(sources, &link.source),
        }
    }

    pub fn stray(&self, stat: &SourceStat) -> bool {
        match self {
            Scope::All => true,
            Scope::Links(_) => false,
            Scope::Sources(sources) => listed(sources, &stat.source_key),
        }
    }

    pub fn tags(&self, utm: &Utm) -> bool {
        match self {
            Scope::All | Scope::Links(_) => true,
            Scope::Sources(sources) => utm
                .source
                .as_deref()
                .is_some_and(|source| listed(sources, source)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct KnownSource {
    pub name: String,
    pub links: i64,
}

pub async fn known(db: &mut impl Db) -> StoreResult<Vec<KnownSource>> {
    Ok(sqlx::query_as(
        "WITH found AS ( \
           SELECT source AS name, count(*) FILTER (WHERE archived_at IS NULL) AS links, 0::bigint AS people \
           FROM utm_links GROUP BY 1 \
           UNION ALL \
           SELECT source, 0, count(*) FROM client_utm WHERE source <> '' GROUP BY 1 \
           UNION ALL \
           SELECT source, 0, 0 FROM utm_clicks WHERE source <> '' GROUP BY 1) \
         SELECT (array_agg(name ORDER BY links DESC, people DESC, name))[1] AS name, \
           sum(links)::bigint AS links \
         FROM found GROUP BY lower(name) \
         ORDER BY sum(links) DESC, sum(people) DESC, 1 LIMIT $1",
    )
    .bind(LIMIT)
    .fetch_all(db.conn())
    .await?)
}

pub async fn spellings(db: &mut impl Db, sources: &[String]) -> StoreResult<Vec<String>> {
    let lowered: Vec<String> = sources.iter().map(|s| s.trim().to_lowercase()).collect();
    let mut found: Vec<String> = sqlx::query_scalar(
        "SELECT source FROM utm_links WHERE lower(source) = ANY ($1) \
         UNION SELECT source FROM client_utm WHERE lower(source) = ANY ($1) \
         UNION SELECT source FROM utm_clicks WHERE lower(source) = ANY ($1) \
         UNION SELECT source_key FROM analytics_clients \
           WHERE source_type = 'utm' AND lower(source_key) = ANY ($1) \
         ORDER BY 1",
    )
    .bind(&lowered)
    .fetch_all(db.conn())
    .await?;
    for source in sources {
        if !found.iter().any(|name| same_source(name, source)) {
            found.push(source.trim().to_string());
        }
    }
    Ok(found)
}

pub fn drop_twins(rows: &mut Vec<CampaignRow>) {
    let empty = |row: &CampaignRow| {
        row.campaign.is_empty() && row.arrived + row.tried + row.connected + row.paid == 0
    };
    let mut kept: Vec<CampaignRow> = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let twin = rows.iter().enumerate().any(|(at, other)| {
            at != index && same_source(&row.source, &other.source) && (!empty(other) || at < index)
        });
        if !(empty(row) && twin) {
            kept.push(row.clone());
        }
    }
    *rows = kept;
}
