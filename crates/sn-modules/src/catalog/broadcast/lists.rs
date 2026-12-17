use super::{BroadcastError, rejected};
use crate::context::ModuleContext;
use serde::{Deserialize, Serialize};
use sn_domain::format::group_digits;
use sn_domain::ids::AdminId;
use sn_store::{Db, StoreResult};
use std::collections::{HashMap, HashSet};

pub const ROWS_MAX: usize = 50_000;
pub const BYTES_MAX: usize = 5_000_000;
pub const MISSING_MAX: usize = 5_000;
pub const GONE: &str = "Кому: список клиентов не найден, загрузите его снова";
const EMAIL_MAX: usize = 254;
const ID_DIGITS: usize = 15;
const DELIMITERS: [char; 4] = [';', ',', '\t', '|'];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Numbers {
    #[default]
    Telegram,
    Client,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Telegram,
    Email,
    Client,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    kind: Kind,
    value: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Person {
    keys: Vec<Key>,
    raw: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Found {
    pub telegram: usize,
    pub email: usize,
    pub client: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Loaded {
    pub list_id: Option<i64>,
    pub total: usize,
    pub rows: usize,
    pub by: Found,
    pub duplicates: usize,
    pub blocked: usize,
    pub missing: usize,
    pub missing_values: Vec<String>,
    pub unread: usize,
    pub numeric: bool,
}

fn bad(message: impl Into<String>) -> BroadcastError {
    rejected("broadcast.list", message)
}

fn crowded() -> BroadcastError {
    bad(format!(
        "В списке больше {} строк: разделите его на части",
        group_digits(ROWS_MAX as u64)
    ))
}

fn cyrillic(byte: u8) -> char {
    match byte {
        0x00..=0x7f => char::from(byte),
        0xa0 => ' ',
        0xa8 => 'Ё',
        0xb8 => 'ё',
        0xb9 => '№',
        0xc0..=0xff => char::from_u32(0x0410 + u32::from(byte - 0xc0)).unwrap_or('\u{fffd}'),
        _ => '\u{fffd}',
    }
}

fn wide(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| unit([pair[0], pair[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

fn decode(bytes: &[u8]) -> Result<String, BroadcastError> {
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
        return Err(bad(
            "Это книга Excel. Сохраните её как CSV и загрузите снова",
        ));
    }
    let text = if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        wide(rest, u16::from_le_bytes)
    } else if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        wide(rest, u16::from_be_bytes)
    } else {
        let rest = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        match std::str::from_utf8(rest) {
            Ok(text) => text.to_string(),
            Err(_) => rest.iter().copied().map(cyrillic).collect(),
        }
    };
    if text.contains('\0') {
        return Err(bad("Нужен текстовый файл .csv или .txt"));
    }
    Ok(text)
}

fn delimiter(text: &str) -> Option<char> {
    let mut counts = [0usize; DELIMITERS.len()];
    let mut quoted = false;
    for ch in text.chars().take(64 * 1024) {
        if ch == '"' {
            quoted = !quoted;
        } else if !quoted && let Some(at) = DELIMITERS.iter().position(|d| *d == ch) {
            counts[at] += 1;
        }
    }
    let best = counts.iter().copied().max().filter(|count| *count > 0)?;
    counts
        .iter()
        .position(|count| *count == best)
        .map(|at| DELIMITERS[at])
}

fn table(text: &str, delimiter: Option<char>) -> Result<Vec<Vec<String>>, BroadcastError> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut opened = 1usize;
    let mut line = 1usize;
    let mut chars = text.chars().peekable();
    let mut finish = |row: &mut Vec<String>, cell: &mut String| -> Result<(), BroadcastError> {
        row.push(std::mem::take(cell).trim().to_string());
        let full = std::mem::take(row);
        if full.iter().any(|cell| !cell.is_empty()) {
            if rows.len() > ROWS_MAX {
                return Err(crowded());
            }
            rows.push(full);
        }
        Ok(())
    };
    while let Some(ch) = chars.next() {
        if quoted {
            match ch {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.push('"');
                }
                '"' => quoted = false,
                '\n' => {
                    line += 1;
                    cell.push(' ');
                }
                _ => cell.push(ch),
            }
            continue;
        }
        match ch {
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
                opened = line;
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                line += 1;
                finish(&mut row, &mut cell)?;
            }
            _ if Some(ch) == delimiter => row.push(std::mem::take(&mut cell).trim().to_string()),
            _ => cell.push(ch),
        }
    }
    if quoted {
        return Err(bad(format!(
            "В строке {opened} открыта кавычка и не закрыта: исправьте файл"
        )));
    }
    finish(&mut row, &mut cell)?;
    Ok(rows)
}

fn digits(raw: &str) -> Option<String> {
    let raw = raw.strip_suffix(".0").unwrap_or(raw);
    if raw.is_empty() || raw.len() > ID_DIGITS || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<i64>()
        .ok()
        .filter(|value| *value > 0)
        .map(|value| value.to_string())
}

fn marked(raw: &str) -> Option<String> {
    digits(
        raw.strip_prefix('№')
            .or_else(|| raw.strip_prefix('#'))?
            .trim(),
    )
}

fn address(raw: &str) -> Option<String> {
    let raw = raw
        .strip_prefix("mailto:")
        .unwrap_or(raw)
        .trim_matches(['<', '>'])
        .to_lowercase();
    let (name, host) = raw.split_once('@')?;
    let good = !name.is_empty()
        && raw.len() <= EMAIL_MAX
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains('@')
        && !raw.chars().any(|c| c.is_whitespace() || c.is_control());
    good.then_some(raw)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Title {
    Telegram,
    Email,
    Client,
    Number,
}

fn title(raw: &str) -> Option<Title> {
    let name: String = raw
        .to_lowercase()
        .replace('ё', "е")
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '№')
        .collect();
    Some(match name.as_str() {
        "tgid"
        | "telegramid"
        | "idtelegram"
        | "idtg"
        | "telegramuserid"
        | "tguserid"
        | "telegram"
        | "tg"
        | "chatid"
        | "телеграм"
        | "телеграмid"
        | "idтелеграм"
        | "idвtelegram"
        | "айдителеграм" => Title::Telegram,
        "email"
        | "mail"
        | "emailaddress"
        | "почта"
        | "электроннаяпочта"
        | "адреспочты"
        | "эмейл"
        | "емейл" => Title::Email,
        "clientid" | "client" | "idклиента" | "номерклиента" | "№клиента" | "клиент" => {
            Title::Client
        }
        "id" | "userid" | "номер" | "№" | "idпользователя" | "номерпользователя" => {
            Title::Number
        }
        _ => return None,
    })
}

const fn plain(numbers: Numbers) -> Kind {
    match numbers {
        Numbers::Telegram => Kind::Telegram,
        Numbers::Client => Kind::Client,
    }
}

fn key(raw: &str, number: Kind) -> Option<Key> {
    if let Some(value) = marked(raw) {
        return Some(Key {
            kind: Kind::Client,
            value,
        });
    }
    if let Some(value) = digits(raw) {
        return Some(Key {
            kind: number,
            value,
        });
    }
    address(raw).map(|value| Key {
        kind: Kind::Email,
        value,
    })
}

type Columns = Vec<(usize, Kind)>;

fn titled(head: &[String], numbers: Numbers) -> Option<Columns> {
    let titles: Vec<(usize, Title)> = head
        .iter()
        .enumerate()
        .filter_map(|(at, cell)| title(cell).map(|title| (at, title)))
        .collect();
    if titles.is_empty() {
        return None;
    }
    let first = |wanted: Title| {
        titles
            .iter()
            .filter(move |(_, title)| *title == wanted)
            .map(|(at, _)| *at)
    };
    let exact = head.iter().enumerate().find(|(_, cell)| {
        title(cell) == Some(Title::Telegram) && cell.to_lowercase().contains("id")
    });
    let telegram = exact
        .map(|(at, _)| at)
        .or_else(|| first(Title::Telegram).next());
    let mut columns: Columns = telegram
        .map(|at| (at, Kind::Telegram))
        .into_iter()
        .collect();
    columns.extend(first(Title::Email).next().map(|at| (at, Kind::Email)));
    columns.extend(first(Title::Client).next().map(|at| (at, Kind::Client)));
    let kind = plain(numbers);
    if let Some(at) = first(Title::Number).next()
        && !columns.iter().any(|(_, known)| *known == kind)
        && (columns.is_empty() || kind == Kind::Client)
    {
        columns.push((at, kind));
    }
    Some(columns)
}

fn guessed(rows: &[Vec<String>]) -> Result<Columns, BroadcastError> {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width == 1 {
        return Ok(vec![(0, Kind::Telegram)]);
    }
    let mut numeric: Vec<usize> = Vec::new();
    let mut mail: Vec<usize> = Vec::new();
    for at in 0..width {
        let (mut filled, mut ids, mut mails) = (0usize, 0usize, 0usize);
        for cell in rows.iter().filter_map(|row| row.get(at)) {
            if cell.is_empty() {
                continue;
            }
            filled += 1;
            match key(cell, Kind::Telegram) {
                Some(key) if key.kind == Kind::Email => mails += 1,
                Some(_) => ids += 1,
                None => {}
            }
        }
        if ids * 2 > filled {
            numeric.push(at);
        } else if mails * 2 > filled {
            mail.push(at);
        }
    }
    if numeric.len() > 1 || mail.len() > 1 {
        return Err(bad(
            "В файле несколько столбцов с числами или почтой, и непонятно, какой брать. Добавьте первой строкой названия столбцов, например telegram_id или email",
        ));
    }
    Ok(numeric
        .into_iter()
        .map(|at| (at, Kind::Telegram))
        .chain(mail.into_iter().map(|at| (at, Kind::Email)))
        .collect())
}

fn spaced(rows: Vec<Vec<String>>) -> Vec<Vec<String>> {
    let apart = rows.iter().all(|row| {
        row.len() == 1
            && row[0]
                .split_whitespace()
                .all(|part| key(part, Kind::Telegram).is_some())
    });
    if !apart {
        return rows;
    }
    rows.into_iter()
        .map(|row| row[0].split_whitespace().map(str::to_string).collect())
        .collect()
}

fn flat(rows: &[Vec<String>]) -> bool {
    rows.len() == 1
        && rows[0].len() > 1
        && rows[0]
            .iter()
            .filter(|cell| !cell.is_empty())
            .all(|cell| key(cell, Kind::Telegram).is_some())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Sheet {
    people: Vec<Person>,
    unread: usize,
    numeric: bool,
}

fn read(bytes: &[u8], numbers: Numbers) -> Result<Sheet, BroadcastError> {
    if bytes.len() > BYTES_MAX {
        return Err(bad(format!(
            "Файл больше {} МБ: разделите его на части",
            BYTES_MAX / 1_000_000
        )));
    }
    let text = decode(bytes)?;
    let mut body = text.trim_start_matches(['\u{feff}', '\n', '\r', ' ']);
    let mut given = None;
    if let Some(rest) = body.strip_prefix("sep=")
        && let Some(mark) = rest.chars().next()
    {
        given = Some(mark);
        body = rest[mark.len_utf8()..].trim_start_matches(['\n', '\r', '"']);
    }
    let delimiter = given.or_else(|| delimiter(body));
    let mut rows = table(body, delimiter)?;
    if delimiter.is_none() {
        rows = spaced(rows);
    }
    if rows.is_empty() {
        return Err(bad("Список пустой: в нём нет ни одной строки"));
    }
    let number = plain(numbers);
    let mut sheet = Sheet::default();
    let flat = flat(&rows);
    let size = if flat { rows[0].len() } else { rows.len() - 1 };
    if size > ROWS_MAX {
        return Err(crowded());
    }
    if flat {
        for cell in rows[0].iter().filter(|cell| !cell.is_empty()) {
            sheet.numeric |= digits(cell).is_some();
            sheet.people.push(Person {
                keys: key(cell, number).into_iter().collect(),
                raw: cell.clone(),
            });
        }
        return Ok(sheet);
    }
    let columns = if let Some(columns) = titled(&rows[0], numbers) {
        sheet.numeric = rows[0]
            .iter()
            .any(|cell| title(cell) == Some(Title::Number));
        rows.remove(0);
        columns
    } else {
        if rows.len() > 1 && rows[0].iter().all(|cell| key(cell, number).is_none()) {
            rows.remove(0);
        }
        let columns = guessed(&rows)?;
        sheet.numeric = rows.iter().any(|row| {
            columns
                .iter()
                .any(|(at, _)| row.get(*at).is_some_and(|cell| digits(cell).is_some()))
        });
        columns
            .into_iter()
            .map(|(at, kind)| match kind {
                Kind::Telegram => (at, number),
                other => (at, other),
            })
            .collect()
    };
    if rows.len() > ROWS_MAX {
        return Err(crowded());
    }
    if rows.is_empty() {
        return Err(bad("В файле только названия столбцов, клиентов в нём нет"));
    }
    for row in &rows {
        let mut keys: Vec<Key> = Vec::new();
        let mut raw = "";
        for (at, kind) in &columns {
            let Some(cell) = row.get(*at).filter(|cell| !cell.is_empty()) else {
                continue;
            };
            let found = match kind {
                Kind::Email => address(cell).map(|value| Key {
                    kind: Kind::Email,
                    value,
                }),
                kind => key(cell, *kind),
            };
            if let Some(found) = found {
                if raw.is_empty() {
                    raw = cell;
                }
                keys.push(found);
            }
        }
        if keys.iter().any(|key| key.kind != Kind::Client) {
            keys.retain(|key| key.kind != Kind::Client);
        }
        if keys.is_empty() {
            sheet.unread += 1;
            continue;
        }
        sheet.people.push(Person {
            keys,
            raw: raw.to_string(),
        });
    }
    if sheet.people.is_empty() {
        return Err(bad(
            "В списке нет ни Telegram ID, ни почты, ни номеров клиентов",
        ));
    }
    Ok(sheet)
}

type Match = (String, i64, bool);

async fn matches(
    db: &mut impl Db,
    kind: Kind,
    values: Vec<String>,
) -> StoreResult<HashMap<String, (i64, bool)>> {
    if values.is_empty() {
        return Ok(HashMap::new());
    }
    let sql = match kind {
        Kind::Telegram => {
            "SELECT t.v, c.id, c.status <> 'active' FROM unnest($1::text[]) AS t(v) \
             JOIN client_identities i ON i.kind = 'telegram' AND i.value = t.v \
             JOIN clients c ON c.id = i.client_id AND c.deleted_at IS NULL"
        }
        Kind::Email => {
            "SELECT DISTINCT ON (t.v) t.v, c.id, c.status <> 'active' FROM unnest($1::text[]) AS t(v) \
             JOIN client_identities i ON i.kind = 'email' AND lower(i.value) = t.v \
             AND (i.verified OR NOT i.meta ? 'no_code') \
             JOIN clients c ON c.id = i.client_id AND c.deleted_at IS NULL ORDER BY t.v, c.id"
        }
        Kind::Client => {
            "SELECT t.v, c.id, c.status <> 'active' FROM unnest($1::text[]) AS t(v) \
             JOIN clients c ON c.id = t.v::bigint AND c.deleted_at IS NULL"
        }
    };
    let rows: Vec<Match> = sqlx::query_as(sql)
        .bind(&values)
        .fetch_all(db.conn())
        .await?;
    Ok(rows
        .into_iter()
        .map(|(value, id, blocked)| (value, (id, blocked)))
        .collect())
}

pub async fn insert(db: &mut impl Db, clients: &[i64], admin: Option<AdminId>) -> StoreResult<i64> {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO broadcast_lists (total, created_by) VALUES ($1, $2) RETURNING id",
    )
    .bind(i32::try_from(clients.len()).unwrap_or(i32::MAX))
    .bind(admin.map(|a| a.0))
    .fetch_one(db.conn())
    .await?;
    sqlx::query(
        "INSERT INTO broadcast_list_clients (list_id, client_id) \
         SELECT $1, t.c FROM unnest($2::bigint[]) AS t(c) ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(clients)
    .execute(db.conn())
    .await?;
    Ok(id)
}

pub async fn load(
    ctx: &ModuleContext,
    bytes: &[u8],
    numbers: Numbers,
    admin: Option<AdminId>,
) -> Result<Loaded, BroadcastError> {
    let sheet = read(bytes, numbers)?;
    let wanted = |kind: Kind| -> Vec<String> {
        sheet
            .people
            .iter()
            .flat_map(|person| &person.keys)
            .filter(|key| key.kind == kind)
            .map(|key| key.value.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect()
    };
    let mut tx = ctx.store.begin().await?;
    let telegram = matches(&mut tx, Kind::Telegram, wanted(Kind::Telegram)).await?;
    let email = matches(&mut tx, Kind::Email, wanted(Kind::Email)).await?;
    let client = matches(&mut tx, Kind::Client, wanted(Kind::Client)).await?;
    let mut loaded = Loaded {
        list_id: None,
        total: 0,
        rows: sheet.people.len() + sheet.unread,
        by: Found::default(),
        duplicates: 0,
        blocked: 0,
        missing: 0,
        missing_values: Vec::new(),
        unread: sheet.unread,
        numeric: sheet.numeric,
    };
    let mut clients: Vec<i64> = Vec::new();
    let mut seen: HashSet<i64> = HashSet::new();
    let mut strangers: HashSet<&Key> = HashSet::new();
    for person in &sheet.people {
        let hit = person.keys.iter().find_map(|key| {
            let known = match key.kind {
                Kind::Telegram => telegram.get(&key.value),
                Kind::Email => email.get(&key.value),
                Kind::Client => client.get(&key.value),
            };
            known.map(|(id, blocked)| (key.kind, *id, *blocked))
        });
        match hit {
            Some((_, id, _)) if !seen.insert(id) => loaded.duplicates += 1,
            Some((kind, id, blocked)) => {
                clients.push(id);
                match kind {
                    Kind::Telegram => loaded.by.telegram += 1,
                    Kind::Email => loaded.by.email += 1,
                    Kind::Client => loaded.by.client += 1,
                }
                if blocked {
                    loaded.blocked += 1;
                }
            }
            None if person.keys.iter().any(|key| strangers.contains(key)) => {
                loaded.duplicates += 1;
            }
            None => {
                strangers.extend(&person.keys);
                loaded.missing += 1;
                if loaded.missing_values.len() < MISSING_MAX {
                    loaded.missing_values.push(person.raw.clone());
                }
            }
        }
    }
    loaded.total = clients.len();
    if !clients.is_empty() {
        loaded.list_id = Some(insert(&mut tx, &clients, admin).await?);
    }
    tx.commit().await?;
    Ok(loaded)
}

pub async fn total(db: &mut impl Db, id: i64) -> StoreResult<Option<u32>> {
    let total: Option<i32> = sqlx::query_scalar("SELECT total FROM broadcast_lists WHERE id = $1")
        .bind(id)
        .fetch_optional(db.conn())
        .await?;
    Ok(total.map(|total| u32::try_from(total).unwrap_or(0)))
}

const UNUSED: &str = "NOT EXISTS (SELECT 1 FROM broadcasts b WHERE b.audience ->> 'kind' = 'list' \
                      AND (b.audience ->> 'list_id')::bigint = l.id)";

pub async fn forget(db: &mut impl Db, id: i64) -> StoreResult<u64> {
    Ok(sqlx::query(&format!(
        "DELETE FROM broadcast_lists l WHERE l.id = $1 AND {UNUSED}"
    ))
    .bind(id)
    .execute(db.conn())
    .await?
    .rows_affected())
}

pub async fn prune(db: &mut impl Db, older_than_hours: i64) -> StoreResult<u64> {
    Ok(sqlx::query(&format!(
        "DELETE FROM broadcast_lists l WHERE l.created_at < now() - make_interval(hours => $1::int) AND {UNUSED}"
    ))
    .bind(i32::try_from(older_than_hours).unwrap_or(i32::MAX))
    .execute(db.conn())
    .await?
    .rows_affected())
}

#[cfg(test)]
#[path = "lists_tests.rs"]
mod tests;
