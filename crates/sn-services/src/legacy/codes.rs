use super::model::LAccessCode;
use crate::Services;
use crate::error::ServiceResult;
use sn_store::{Db, Tx};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Debug, Default)]
pub struct Placement {
    pub found: Vec<(usize, i64)>,
    pub known: u64,
    pub missing: Vec<usize>,
    pub conflicts: Vec<usize>,
}

pub fn who(code: &LAccessCode) -> Option<String> {
    if let Some(username) = &code.username {
        return Some(username.clone());
    }
    if let Some(id) = code.telegram_id {
        return Some(format!("Telegram {id}"));
    }
    code.email.clone()
}

async fn owners(
    db: &mut impl Db,
    sql: &str,
    values: Vec<String>,
) -> ServiceResult<HashMap<String, BTreeSet<i64>>> {
    let mut out: HashMap<String, BTreeSet<i64>> = HashMap::new();
    if values.is_empty() {
        return Ok(out);
    }
    for chunk in values.chunks(5000) {
        let rows: Vec<(String, i64)> = sqlx::query_as(sql).bind(chunk).fetch_all(db.conn()).await?;
        for (value, client) in rows {
            out.entry(value).or_default().insert(client);
        }
    }
    Ok(out)
}

fn unique(values: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    values.filter(|v| seen.insert(v.clone())).collect()
}

pub async fn place(
    services: &Services,
    codes: &[LAccessCode],
    in_run: &HashMap<String, i64>,
) -> ServiceResult<Placement> {
    let mut placement = Placement::default();
    if codes.is_empty() {
        return Ok(placement);
    }
    let mut conn = services.store().conn().await?;
    let mut known: HashSet<Vec<u8>> = HashSet::new();
    let hashes: Vec<Vec<u8>> = codes.iter().map(|c| c.hash.clone()).collect();
    for chunk in hashes.chunks(5000) {
        let rows: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT code_hash FROM client_access_codes WHERE code_hash = ANY($1)",
        )
        .bind(chunk)
        .fetch_all(conn.conn())
        .await?;
        known.extend(rows);
    }
    let alive =
        " AND EXISTS (SELECT 1 FROM clients c WHERE c.id = i.client_id AND c.deleted_at IS NULL)";
    let by_tg = owners(
        &mut conn,
        &format!(
            "SELECT i.value, i.client_id FROM client_identities i WHERE i.kind = 'telegram' AND i.value = ANY($1){alive}"
        ),
        unique(codes.iter().filter_map(|c| c.telegram_id).map(|id| id.to_string())),
    )
    .await?;
    let by_email = owners(
        &mut conn,
        &format!(
            "SELECT i.value, i.client_id FROM client_identities i WHERE i.kind = 'email' AND i.value = ANY($1){alive}"
        ),
        unique(codes.iter().filter_map(|c| c.email.clone())),
    )
    .await?;
    let subs =
        " FROM subscriptions s JOIN clients c ON c.id = s.client_id AND c.deleted_at IS NULL";
    let by_link = owners(
        &mut conn,
        &format!("SELECT s.short_uuid, s.client_id{subs} WHERE s.short_uuid = ANY($1)"),
        unique(codes.iter().filter_map(|c| c.short_link.clone())),
    )
    .await?;
    let by_name = owners(
        &mut conn,
        &format!("SELECT s.remna_username, s.client_id{subs} WHERE s.remna_username = ANY($1)"),
        unique(codes.iter().filter_map(|c| c.username.clone())),
    )
    .await?;
    for (at, code) in codes.iter().enumerate() {
        if known.contains(&code.hash) {
            placement.known += 1;
            continue;
        }
        if let Some(id) = in_run.get(&code.client_old_id) {
            placement.found.push((at, *id));
            continue;
        }
        let mut found: BTreeSet<i64> = BTreeSet::new();
        let keys = [
            code.telegram_id.map(|id| (&by_tg, id.to_string())),
            code.email.clone().map(|e| (&by_email, e)),
            code.short_link.clone().map(|l| (&by_link, l)),
            code.username.clone().map(|n| (&by_name, n)),
        ];
        for (map, value) in keys.into_iter().flatten() {
            if let Some(ids) = map.get(&value) {
                found.extend(ids.iter().copied());
            }
        }
        match found.len() {
            0 => placement.missing.push(at),
            1 => placement
                .found
                .push((at, *found.iter().next().unwrap_or(&0))),
            _ => placement.conflicts.push(at),
        }
    }
    Ok(placement)
}

pub async fn attach(
    tx: &mut Tx,
    codes: &[LAccessCode],
    found: &[(usize, i64)],
    source: &str,
    run_id: i64,
) -> ServiceResult<u64> {
    let mut added = 0u64;
    for chunk in found.chunks(2000) {
        let hashes: Vec<Vec<u8>> = chunk
            .iter()
            .map(|(at, _)| codes[*at].hash.clone())
            .collect();
        let clients: Vec<i64> = chunk.iter().map(|(_, id)| *id).collect();
        let done = sqlx::query(
            "INSERT INTO client_access_codes (code_hash, client_id, source, run_id) \
             SELECT h, c, $3, $4 FROM unnest($1::bytea[], $2::bigint[]) AS t(h, c) \
             ON CONFLICT (code_hash) DO NOTHING",
        )
        .bind(&hashes)
        .bind(&clients)
        .bind(source)
        .bind(run_id)
        .execute(tx.conn())
        .await?;
        added += done.rows_affected();
    }
    Ok(added)
}
