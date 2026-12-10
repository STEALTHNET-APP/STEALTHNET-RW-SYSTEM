use super::query::{Filters, SourceFilter};
use super::sources::{SourceStat, stats};
use super::{build_in_background, ready, spans};
use crate::catalog::installation_currency;
use crate::xlsx::{Cell, Column, Sheet};
use chrono::{DateTime, Utc};
use sn_store::{Store, StoreResult};

const NO_SOURCE: &str = "без источника";
const NO_CAMPAIGN: &str = "без кампании";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CampaignRow {
    pub source: String,
    pub campaign: String,
    pub arrived: i64,
    pub tried: i64,
    pub connected: i64,
    pub paid: i64,
}

impl CampaignRow {
    fn add(&mut self, s: &SourceStat) {
        self.arrived += s.registrations;
        self.tried += s.trials;
        self.connected += s.connected;
        self.paid += s.paid;
    }

    fn cells(&self) -> Vec<Cell> {
        let or = |text: &str, empty: &str| Cell::from(if text.is_empty() { empty } else { text });
        vec![
            or(&self.source, NO_SOURCE),
            or(&self.campaign, NO_CAMPAIGN),
            self.arrived.into(),
            self.tried.into(),
            self.connected.into(),
            self.paid.into(),
        ]
    }
}

fn fold(found: &[SourceStat]) -> Vec<CampaignRow> {
    let mut out: Vec<CampaignRow> = Vec::new();
    for s in found.iter().filter(|s| s.source_type == "utm") {
        match out
            .iter_mut()
            .find(|r| r.source == s.source_key && r.campaign == s.campaign)
        {
            Some(row) => row.add(s),
            None => {
                let mut row = CampaignRow {
                    source: s.source_key.clone(),
                    campaign: s.campaign.clone(),
                    ..CampaignRow::default()
                };
                row.add(s);
                out.push(row);
            }
        }
    }
    out
}

fn sort(rows: &mut [CampaignRow]) {
    let mut totals: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for row in rows.iter() {
        *totals.entry(row.source.clone()).or_default() += row.arrived;
    }
    rows.sort_by(|a, b| {
        totals[&b.source]
            .cmp(&totals[&a.source])
            .then_with(|| a.source.cmp(&b.source))
            .then(b.arrived.cmp(&a.arrived))
            .then_with(|| a.campaign.cmp(&b.campaign))
    });
}

pub fn rows(found: &[SourceStat]) -> Vec<CampaignRow> {
    let mut out = fold(found);
    sort(&mut out);
    out
}

async fn prepared(store: &Store) -> StoreResult<bool> {
    let (currency, is_ready) = {
        let mut conn = store.conn().await?;
        let currency = installation_currency(&mut conn).await?;
        (currency, ready(&mut conn, currency).await?)
    };
    if !is_ready {
        build_in_background(store.clone(), currency);
        return Ok(false);
    }
    spans::refresh_if_stale(store, currency).await?;
    Ok(true)
}

async fn utm_rows(
    store: &Store,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    now: DateTime<Utc>,
    source: Option<&SourceFilter>,
) -> StoreResult<Vec<CampaignRow>> {
    let filters = Filters {
        source: source.cloned(),
        ..Filters::default()
    };
    Ok(fold(&stats(store, start, end, now, &filters).await?))
}

pub async fn collect(
    store: &Store,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    now: DateTime<Utc>,
    source: Option<&SourceFilter>,
) -> StoreResult<Option<Vec<CampaignRow>>> {
    if !prepared(store).await? {
        return Ok(None);
    }
    let mut rows = match source {
        None | Some(SourceFilter::Utm { .. }) => utm_rows(store, start, end, now, source).await?,
        Some(_) => Vec::new(),
    };
    sort(&mut rows);
    Ok(Some(rows))
}

pub async fn collect_sources(
    store: &Store,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    now: DateTime<Utc>,
    sources: &[String],
) -> StoreResult<Option<Vec<CampaignRow>>> {
    if !prepared(store).await? {
        return Ok(None);
    }
    let only = match sources {
        [one] => Some(SourceFilter::Utm {
            source: one.clone(),
            campaign: None,
        }),
        _ => None,
    };
    let mut rows = if sources.is_empty() {
        Vec::new()
    } else {
        utm_rows(store, start, end, now, only.as_ref()).await?
    };
    rows.retain(|r| sources.contains(&r.source));
    for source in sources {
        if !rows.iter().any(|r| &r.source == source) {
            rows.push(CampaignRow {
                source: source.clone(),
                ..CampaignRow::default()
            });
        }
    }
    sort(&mut rows);
    Ok(Some(rows))
}

pub fn workbook(rows: &[CampaignRow]) -> std::io::Result<Vec<u8>> {
    let total = (rows.len() > 1).then(|| {
        let sum = |pick: fn(&CampaignRow) -> i64| Cell::Number(rows.iter().map(pick).sum());
        vec![
            super::metric::TOTAL.into(),
            "".into(),
            sum(|r| r.arrived),
            sum(|r| r.tried),
            sum(|r| r.connected),
            sum(|r| r.paid),
        ]
    });
    Sheet {
        name: "Источники".into(),
        columns: vec![
            Column::new("Источник", 24),
            Column::new("Кампания", 28),
            Column::new("Пришли", 12),
            Column::new("Попробовали", 14),
            Column::new("Подключились", 15),
            Column::new("Оплатили", 12),
        ],
        rows: rows.iter().map(CampaignRow::cells).collect(),
        total,
    }
    .bytes()
}
