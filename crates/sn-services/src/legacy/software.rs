use super::model::{LAccessCode, Legacy, Source};
use super::table::Dump;
use crate::access_code::stored_hash;
use sn_domain::money::Currency;
use std::collections::HashMap;

pub const TABLES: &[&str] = &["cabinet_credentials", "client_identities"];

pub fn looks_like(dump: &Dump) -> bool {
    dump.table("cabinet_credentials")
        .is_some_and(|t| t.has("client_id") && t.has("code_hash"))
        && dump
            .table("clients")
            .is_some_and(|t| t.has("short_id") && t.has("vpn_uuid"))
}

pub struct ReadCodes {
    pub codes: Vec<(String, Vec<u8>)>,
    pub broken: u64,
}

pub fn read_codes(dump: &Dump) -> ReadCodes {
    let mut codes = Vec::new();
    let mut broken = 0u64;
    for row in dump.rows("cabinet_credentials") {
        let client = row.string("client_id");
        let raw = row.text("code_hash");
        if client.is_none() && raw.is_none() {
            continue;
        }
        match (client, raw.and_then(stored_hash)) {
            (Some(client), Some(hash)) => codes.push((client, hash)),
            _ => broken += 1,
        }
    }
    ReadCodes { codes, broken }
}

pub fn skip_broken(legacy: &mut Legacy, broken: u64) {
    legacy.skip(
        "access_code_broken",
        broken,
        [
            "код доступа в копии повреждён или без клиента",
            "кода доступа в копии повреждены или без клиента",
            "кодов доступа в копии повреждены или без клиента",
        ],
        " — перенести нельзя.",
    );
}

struct Owner {
    deleted: bool,
    short_link: Option<String>,
    username: Option<String>,
}

pub fn map(dump: &Dump) -> Legacy {
    let mut legacy = Legacy::new(Source::StealthnetSoftware, Currency::Rub);
    legacy.dumped_at = dump.dumped_at;
    let owners: HashMap<String, Owner> = dump
        .rows("clients")
        .filter_map(|row| {
            Some((
                row.string("id")?,
                Owner {
                    deleted: row.text("deleted_at").is_some(),
                    short_link: row.string("short_id"),
                    username: row.string("username"),
                },
            ))
        })
        .collect();
    let mut telegram: HashMap<String, i64> = HashMap::new();
    let mut email: HashMap<String, String> = HashMap::new();
    for row in dump.rows("client_identities") {
        let (Some(client), Some(kind), Some(value)) =
            (row.string("client_id"), row.text("kind"), row.text("value"))
        else {
            continue;
        };
        match kind {
            "telegram" => {
                if let Some(id) = value.parse::<i64>().ok().filter(|id| *id > 0) {
                    telegram.insert(client, id);
                }
            }
            "email" if value.contains('@') => {
                email.insert(client, value.to_lowercase());
            }
            _ => {}
        }
    }
    let read = read_codes(dump);
    let mut deleted = 0u64;
    let mut orphans = 0u64;
    for (client, hash) in read.codes {
        match owners.get(&client) {
            None => orphans += 1,
            Some(owner) if owner.deleted => deleted += 1,
            Some(owner) => legacy.access_codes.push(LAccessCode {
                telegram_id: telegram.get(&client).copied(),
                email: email.get(&client).cloned(),
                short_link: owner.short_link.clone(),
                username: owner.username.clone(),
                client_old_id: client,
                hash,
            }),
        }
    }
    skip_broken(&mut legacy, read.broken + orphans);
    legacy.skip(
        "access_code_deleted",
        deleted,
        [
            "код доступа у клиентов",
            "кода доступа у клиентов",
            "кодов доступа у клиентов",
        ],
        ", удалённых в старой панели, — такие не переносим.",
    );
    legacy
}

pub fn attach_to_clients(dump: &Dump, legacy: &mut Legacy) {
    if dump.table("cabinet_credentials").is_none() {
        return;
    }
    let read = read_codes(dump);
    let known: std::collections::HashSet<&str> =
        legacy.clients.iter().map(|c| c.old_id.as_str()).collect();
    let mut orphans = 0u64;
    let mut codes = Vec::with_capacity(read.codes.len());
    for (client, hash) in read.codes {
        if known.contains(client.as_str()) {
            codes.push(LAccessCode {
                client_old_id: client,
                hash,
                telegram_id: None,
                email: None,
                short_link: None,
                username: None,
            });
        } else {
            orphans += 1;
        }
    }
    legacy.access_codes = codes;
    skip_broken(legacy, read.broken + orphans);
}
