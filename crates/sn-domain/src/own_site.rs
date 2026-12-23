use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;

pub const INDEX: &str = "index.html";
pub const ARCHIVE_MAX_BYTES: u64 = 20 * 1024 * 1024;
pub const SITE_MAX_BYTES: u64 = 20 * 1024 * 1024;
pub const FILES_MAX: usize = 1000;
pub const ENTRIES_MAX: usize = 5000;
pub const PATH_MAX: usize = 240;
pub const DEPTH_MAX: usize = 16;
pub const SKIPPED_SHOWN: usize = 20;
pub const NAME_MAX: usize = 120;

const WELL_KNOWN: &str = ".well-known";
const SHARED_PREFIX: &str = "assets";
const KEPT_IF_UPLOADED: &str = "buy";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnSite {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<OwnSiteArchive>,
}

impl OwnSite {
    pub fn ready(&self) -> bool {
        self.enabled && self.archive.is_some()
    }

    pub fn version(&self) -> Option<&str> {
        self.archive
            .as_ref()
            .map(|archive| archive.version.as_str())
    }

    pub fn template(&self) -> bool {
        self.archive
            .as_ref()
            .is_some_and(|archive| archive.template)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnSiteFields {
    #[serde(default)]
    pub rev: String,
    #[serde(default)]
    pub values: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub look: crate::site_template::Look,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnSiteArchive {
    pub version: String,
    pub name: String,
    pub files: u32,
    pub bytes: u64,
    pub uploaded_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<Skipped>,
    #[serde(default)]
    pub skipped_total: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub template: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    pub path: String,
    pub reason: SkipReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    Hidden,
    System,
    Panel,
}

impl SkipReason {
    pub const fn label(self) -> &'static str {
        match self {
            SkipReason::Hidden => "служебный файл, такие не публикуются",
            SkipReason::System => "мусор архиватора",
            SkipReason::Panel => "адрес занят панелью",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathIssue {
    Unsafe,
    TooLong,
    TooDeep,
}

impl fmt::Display for PathIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PathIssue::Unsafe => {
                f.write_str("путь ведёт за пределы сайта или содержит запрещённые знаки")
            }
            PathIssue::TooLong => write!(f, "путь длиннее {PATH_MAX} байт"),
            PathIssue::TooDeep => write!(f, "больше {DEPTH_MAX} вложенных папок"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    File(String),
    Slash(String),
}

fn drive_letter(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn segments(path: &str) -> Result<Vec<&str>, PathIssue> {
    if path.chars().any(|c| c.is_control() || c == '\\') {
        return Err(PathIssue::Unsafe);
    }
    let mut out = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => return Err(PathIssue::Unsafe),
            segment if out.is_empty() && drive_letter(segment) => return Err(PathIssue::Unsafe),
            segment => out.push(segment),
        }
    }
    if out.len() > DEPTH_MAX + 1 {
        return Err(PathIssue::TooDeep);
    }
    let joined_len = out.iter().map(|s| s.len()).sum::<usize>() + out.len().saturating_sub(1);
    if joined_len > PATH_MAX {
        return Err(PathIssue::TooLong);
    }
    Ok(out)
}

pub fn entry_path(raw: &str) -> Result<Option<String>, PathIssue> {
    let unified = raw.replace('\\', "/");
    if unified.starts_with('/') {
        return Err(PathIssue::Unsafe);
    }
    let parts = segments(&unified)?;
    Ok((!parts.is_empty()).then(|| parts.join("/")))
}

pub fn skip_reason(path: &str) -> Option<SkipReason> {
    let parts: Vec<&str> = path.split('/').collect();
    let first = parts.first().copied().unwrap_or_default();
    let last = parts.last().copied().unwrap_or_default();
    if first.eq_ignore_ascii_case("__MACOSX")
        || last.eq_ignore_ascii_case("Thumbs.db")
        || last.eq_ignore_ascii_case("desktop.ini")
    {
        return Some(SkipReason::System);
    }
    let hidden = parts
        .iter()
        .enumerate()
        .any(|(at, part)| part.starts_with('.') && !(at == 0 && *part == WELL_KNOWN));
    if hidden {
        return Some(SkipReason::Hidden);
    }
    panel_owned(path).then_some(SkipReason::Panel)
}

fn first_of(path: &str) -> String {
    path.trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

pub fn panel_owned(path: &str) -> bool {
    let first = first_of(path);
    first != SHARED_PREFIX && first != INDEX && crate::documents::reserved_owner(&first).is_some()
}

pub fn decode_path(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = raw.get(at + 1..at + 3)?;
            let byte = u8::from_str_radix(hex, 16).ok()?;
            if matches!(byte, b'/' | b'\\') {
                return None;
            }
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn key(path: &str) -> Option<String> {
    let trimmed = path.strip_prefix('/')?;
    let parts = segments(trimmed).ok()?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

pub fn lookup(path: &str, has: impl Fn(&str) -> bool) -> Option<Found> {
    let trimmed = path.strip_prefix('/')?;
    if trimmed.is_empty() {
        return has(INDEX).then(|| Found::File(INDEX.to_string()));
    }
    if panel_owned(trimmed) && first_of(trimmed) != KEPT_IF_UPLOADED {
        return None;
    }
    let parts = segments(trimmed).ok()?;
    if parts.is_empty() {
        return None;
    }
    let key = parts.join("/");
    if trimmed.ends_with('/') {
        let index = format!("{key}/{INDEX}");
        return has(&index).then_some(Found::File(index));
    }
    if has(&key) {
        return Some(Found::File(key));
    }
    if parts.last().is_some_and(|last| last.contains('.')) {
        return None;
    }
    let page = format!("{key}.html");
    if has(&page) {
        return Some(Found::File(page));
    }
    has(&format!("{key}/{INDEX}")).then(|| Found::Slash(format!("/{key}/")))
}

pub fn content_type(path: &str) -> &'static str {
    let extension = path
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, extension)| extension.to_ascii_lowercase());
    match extension.as_deref() {
        Some("html" | "htm") => "text/html",
        Some("css") => "text/css",
        Some("js" | "mjs" | "cjs") => "text/javascript",
        Some("json" | "map") => "application/json",
        Some("webmanifest") => "application/manifest+json",
        Some("xml") => "application/xml",
        Some("txt") => "text/plain",
        Some("csv") => "text/csv",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("ico") => "image/x-icon",
        Some("bmp") => "image/bmp",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("eot") => "application/vnd.ms-fontobject",
        Some("mp4" | "m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("ogv") => "video/ogg",
        Some("mp3") => "audio/mpeg",
        Some("ogg" | "oga") => "audio/ogg",
        Some("wav") => "audio/wav",
        Some("m4a") => "audio/mp4",
        Some("pdf") => "application/pdf",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

pub fn stored_type(path: &str, bytes: &[u8]) -> String {
    let kind = content_type(path);
    let text = kind.starts_with("text/")
        || matches!(
            kind,
            "application/json" | "application/manifest+json" | "application/xml" | "image/svg+xml"
        );
    if text && std::str::from_utf8(bytes).is_ok() {
        format!("{kind}; charset=utf-8")
    } else {
        kind.to_string()
    }
}

pub fn is_page(content_type: &str) -> bool {
    content_type.starts_with("text/html")
}

pub fn archive_name(raw: &str) -> String {
    let base = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>();
    let trimmed = base.trim();
    let name: String = trimmed.chars().take(NAME_MAX).collect();
    if name.is_empty() {
        "site.zip".to_string()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn пути_из_архива_не_выходят_за_пределы_сайта() {
        assert_eq!(entry_path("index.html"), Ok(Some("index.html".into())));
        assert_eq!(entry_path("./img/a.png"), Ok(Some("img/a.png".into())));
        assert_eq!(entry_path("img//a.png"), Ok(Some("img/a.png".into())));
        assert_eq!(entry_path("img\\logo.png"), Ok(Some("img/logo.png".into())));
        assert_eq!(entry_path("site/"), Ok(Some("site".into())));
        assert_eq!(entry_path(""), Ok(None));
        for bad in [
            "../index.html",
            "img/../../etc/passwd",
            "a/..",
            "/etc/passwd",
            "\\windows\\win.ini",
            "C:/boot.ini",
            "c:\\boot.ini",
            "img/a\0.png",
            "img/\u{1b}[31m.png",
            "..\\secret",
        ] {
            assert_eq!(entry_path(bad), Err(PathIssue::Unsafe), "{bad}");
        }
        let deepest = vec!["d"; DEPTH_MAX + 1].join("/");
        assert_eq!(entry_path(&deepest), Ok(Some(deepest.clone())));
        let deep = vec!["d"; DEPTH_MAX + 2].join("/");
        assert_eq!(entry_path(&deep), Err(PathIssue::TooDeep));
        let long = format!("{}.png", "a".repeat(PATH_MAX));
        assert_eq!(entry_path(&long), Err(PathIssue::TooLong));
    }

    #[test]
    fn загруженная_раньше_страница_покупки_остаётся_своей() {
        let old = |key: &str| key == "buy/index.html";
        assert_eq!(
            lookup("/buy/", old),
            Some(Found::File("buy/index.html".into()))
        );
        assert_eq!(lookup("/buy/order/1", old), None);
        assert_eq!(lookup("/buy", |_| false), None);
        assert_eq!(lookup("/cabinet/", |_| true), None);
        assert!(panel_owned("/buy/order/1"));
    }

    #[test]
    fn служебные_и_занятые_панелью_файлы_пропускаются() {
        assert_eq!(
            skip_reason("__MACOSX/._index.html"),
            Some(SkipReason::System)
        );
        assert_eq!(skip_reason("img/Thumbs.db"), Some(SkipReason::System));
        assert_eq!(skip_reason(".DS_Store"), Some(SkipReason::Hidden));
        assert_eq!(skip_reason(".git/config"), Some(SkipReason::Hidden));
        assert_eq!(skip_reason("img/.env"), Some(SkipReason::Hidden));
        assert_eq!(skip_reason("a/.well-known/x"), Some(SkipReason::Hidden));
        assert_eq!(skip_reason(".well-known/security.txt"), None);
        for panel in [
            "buy/index.html",
            "cabinet/index.html",
            "Cabinet/index.html",
            "admin/x.js",
            "api/data.json",
            "app/index.html",
            "pay/1",
            "verify/x",
            "open-app/index.html",
            "m/x",
            "sub/x",
            "favicon.ico",
            "robots.txt",
            "sw.js",
            "service-worker.js",
        ] {
            assert_eq!(skip_reason(panel), Some(SkipReason::Panel), "{panel}");
        }
        for own in [
            "index.html",
            "assets/index-abc.js",
            "css/site.css",
            "about/index.html",
            "application/x.js",
            "payments.html",
            "sitemap.xml",
        ] {
            assert_eq!(skip_reason(own), None, "{own}");
        }
    }

    #[test]
    fn адрес_запроса_раскодируется_без_обхода_проверок() {
        assert_eq!(
            decode_path("/img/a%20b.png").as_deref(),
            Some("/img/a b.png")
        );
        assert_eq!(
            decode_path("/%D1%86%D0%B5%D0%BD%D1%8B").as_deref(),
            Some("/цены")
        );
        assert_eq!(decode_path("/a%2Fb"), None);
        assert_eq!(decode_path("/a%5Cb"), None);
        assert_eq!(decode_path("/a%zz"), None);
        assert_eq!(decode_path("/a%2"), None);
        assert_eq!(decode_path("/%FF"), None);
        assert_eq!(decode_path("/%2e%2e/x").as_deref(), Some("/../x"));
    }

    #[test]
    fn адрес_находит_файл_страницу_или_папку() {
        let files = [
            "index.html",
            "about/index.html",
            "prices.html",
            "img/a.png",
            "assets/app.js",
            ".well-known/security.txt",
        ];
        let has = |key: &str| files.contains(&key);
        let found = |path: &str| lookup(path, has);
        assert_eq!(found("/"), Some(Found::File("index.html".into())));
        assert_eq!(found("/index.html"), Some(Found::File("index.html".into())));
        assert_eq!(found("/img/a.png"), Some(Found::File("img/a.png".into())));
        assert_eq!(found("/prices"), Some(Found::File("prices.html".into())));
        assert_eq!(found("/about"), Some(Found::Slash("/about/".into())));
        assert_eq!(
            found("/about/"),
            Some(Found::File("about/index.html".into()))
        );
        assert_eq!(
            found("/assets/app.js"),
            Some(Found::File("assets/app.js".into()))
        );
        assert_eq!(
            found("/.well-known/security.txt"),
            Some(Found::File(".well-known/security.txt".into()))
        );
        for missing in [
            "/img/b.png",
            "/img",
            "/../index.html",
            "/img/../index.html",
            "/img/a.png/",
            "/a\\b",
            "/cabinet",
            "/cabinet/index.html",
            "/admin",
            "/api/x",
            "",
        ] {
            assert_eq!(found(missing), None, "{missing}");
        }
        assert_eq!(lookup("/", |_| false), None);
    }

    #[test]
    fn тип_файла_по_расширению_и_кодировка_только_для_текста() {
        assert_eq!(content_type("a/B.HTML"), "text/html");
        assert_eq!(content_type("x.mjs"), "text/javascript");
        assert_eq!(content_type("font.woff2"), "font/woff2");
        assert_eq!(content_type("noext"), "application/octet-stream");
        assert_eq!(content_type("dir.v2/noext"), "application/octet-stream");
        assert_eq!(
            stored_type("index.html", "<p>привет</p>".as_bytes()),
            "text/html; charset=utf-8"
        );
        assert_eq!(stored_type("old.html", &[0xcf, 0xf0, 0xe8]), "text/html");
        assert_eq!(stored_type("a.png", b"\x89PNG"), "image/png");
        assert_eq!(
            stored_type("i.svg", b"<svg/>"),
            "image/svg+xml; charset=utf-8"
        );
        assert!(is_page("text/html; charset=utf-8"));
        assert!(!is_page("image/svg+xml"));
    }

    #[test]
    fn имя_архива_без_папок_и_управляющих_знаков() {
        assert_eq!(archive_name("C:\\Users\\me\\site.zip"), "site.zip");
        assert_eq!(archive_name("/tmp/лендинг\u{7}.zip"), "лендинг.zip");
        assert_eq!(archive_name("  "), "site.zip");
        assert_eq!(archive_name(&"я".repeat(300)).chars().count(), NAME_MAX);
    }

    #[test]
    fn свой_сайт_по_умолчанию_выключен_и_читается_из_пустого() {
        let site: OwnSite = serde_json::from_str("{}").unwrap();
        assert_eq!(site, OwnSite::default());
        assert!(!site.ready());
        let enabled_without_archive = OwnSite {
            enabled: true,
            archive: None,
        };
        assert!(!enabled_without_archive.ready());
    }
}
