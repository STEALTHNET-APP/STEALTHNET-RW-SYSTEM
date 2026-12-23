use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::ext_modules::package::read_all;
use crate::own_site_fields::forget;
use crate::services::Services;
use crate::themes::Rejected;
use bytes::Bytes;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use sn_domain::ids::AdminId;
use sn_domain::module::ModuleId;
use sn_domain::own_site::{
    self, ARCHIVE_MAX_BYTES, FILES_MAX, INDEX, OwnSite, OwnSiteArchive, OwnSiteFields, PathIssue,
    SITE_MAX_BYTES, SKIPPED_SHOWN, SkipReason, Skipped,
};
use sn_domain::settings::keys;
use sn_domain::site_template::{self, Look, Template};
use sn_domain::theme::{PROBLEMS_SHOWN, Problem};
use sn_store::{Db, OwnSiteFile};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Cursor;
use std::sync::{Arc, RwLock};
use zip::{CompressionMethod, ZipArchive};

const MEGABYTE: u64 = 1024 * 1024;
const SHOWN_NAME_MAX: usize = 120;
const VERSION_LEN: usize = 16;
const ETAG_LEN: usize = 20;
pub const INVALID: &str = "own_site.invalid";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Limits {
    pub archive_bytes: u64,
    pub site_bytes: u64,
    pub files: usize,
}

pub const LIMITS: Limits = Limits {
    archive_bytes: ARCHIVE_MAX_BYTES,
    site_bytes: SITE_MAX_BYTES,
    files: FILES_MAX,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkippedView {
    pub path: String,
    pub reason: SkipReason,
    pub label: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ArchiveView {
    pub version: String,
    pub name: String,
    pub files: u32,
    pub bytes: u64,
    pub uploaded_at: chrono::DateTime<chrono::Utc>,
    pub skipped: Vec<SkippedView>,
    pub skipped_total: u32,
    pub template: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Uploaded {
    Ready(Box<OwnSiteView>),
    Rejected(Rejected),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OwnSiteView {
    pub enabled: bool,
    pub showing: bool,
    pub landing_enabled: bool,
    pub archive: Option<ArchiveView>,
    pub limits: Limits,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpacked {
    pub files: Vec<OwnSiteFile>,
    pub bytes: u64,
    pub skipped: Vec<Skipped>,
    pub skipped_total: u32,
}

#[derive(Debug)]
pub struct SiteFile {
    pub content_type: String,
    pub bytes: Bytes,
    pub etag: String,
    pub draft: Option<Bytes>,
    pub cards: bool,
}

#[derive(Debug)]
pub struct SiteFiles {
    pub version: String,
    pub template: Option<Template>,
    pub look: Look,
    mark: String,
    files: HashMap<String, Arc<SiteFile>>,
}

fn mark_of(fields: &OwnSiteFields, brand: Option<&str>) -> String {
    format!("{}|{}", fields.rev, brand.unwrap_or_default())
}

impl SiteFiles {
    fn of(
        mut files: Vec<OwnSiteFile>,
        template: bool,
        fields: &OwnSiteFields,
        brand: Option<&str>,
    ) -> SiteFiles {
        let version = version_of(&files);
        let template = template
            .then(|| read_template(&files).map(|read| read.template))
            .flatten();
        if template.is_some() {
            fill(&mut files, &fields.values);
        }
        let files = files
            .into_iter()
            .map(|mut file| {
                let mut draft = None;
                let mut cards = false;
                if let Some(template) = &template
                    && own_site::is_page(&file.content_type)
                    && let Ok(source) = std::str::from_utf8(&file.bytes)
                {
                    cards = site_template::has_cards(source);
                    let look = &fields.look;
                    if let Some(next) = site_template::restyle(
                        &file.path,
                        source,
                        look,
                        &template.appearance,
                        brand,
                    ) {
                        file.sha256 = hex::encode(Sha256::digest(next.as_bytes()));
                        let before = std::mem::replace(&mut file.bytes, next.into_bytes());
                        draft = Some(Bytes::from(before));
                    }
                }
                let etag = format!("\"{}\"", &file.sha256[..file.sha256.len().min(ETAG_LEN)]);
                (
                    file.path,
                    Arc::new(SiteFile {
                        content_type: file.content_type,
                        bytes: Bytes::from(file.bytes),
                        etag,
                        draft,
                        cards,
                    }),
                )
            })
            .collect();
        SiteFiles {
            version,
            template,
            look: fields.look.clone(),
            mark: mark_of(fields, brand),
            files,
        }
    }

    pub fn get(&self, path: &str) -> Option<Arc<SiteFile>> {
        self.files.get(path).cloned()
    }

    pub fn has(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }
}

#[derive(Default)]
pub struct SiteCache {
    current: RwLock<Option<Arc<SiteFiles>>>,
    loading: tokio::sync::Mutex<()>,
}

impl SiteCache {
    fn matching(&self, version: &str, mark: &str) -> Option<Arc<SiteFiles>> {
        let current = match self.current.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        current.filter(|files| files.version == version && files.mark == mark)
    }

    fn put(&self, files: Option<Arc<SiteFiles>>) {
        match self.current.write() {
            Ok(mut guard) => *guard = files,
            Err(poisoned) => *poisoned.into_inner() = files,
        }
    }
}

fn read_template(files: &[OwnSiteFile]) -> Option<site_template::Read> {
    site_template::read(
        files
            .iter()
            .map(|file| (file.path.as_str(), file.bytes.as_slice())),
    )
}

fn fill(files: &mut [OwnSiteFile], values: &BTreeMap<String, String>) {
    for file in files {
        let next = std::str::from_utf8(&file.bytes)
            .ok()
            .and_then(|source| site_template::render(&file.path, source, values));
        if let Some(next) = next {
            file.bytes = next.into_bytes();
            file.sha256 = hex::encode(Sha256::digest(&file.bytes));
        }
    }
}

fn template_of(files: &[OwnSiteFile]) -> Result<bool, Vec<Problem>> {
    let Some(read) = read_template(files) else {
        return Ok(false);
    };
    let mut problems = read.problems;
    for file in files {
        problems.extend(site_template::unsafe_places(&file.path, &file.bytes));
    }
    if problems.is_empty() {
        Ok(true)
    } else {
        Err(problems)
    }
}

pub fn version_of(files: &[OwnSiteFile]) -> String {
    let mut listed: Vec<(&str, &str)> = files
        .iter()
        .map(|file| (file.path.as_str(), file.sha256.as_str()))
        .collect();
    listed.sort_unstable();
    let mut hasher = Sha256::new();
    for (path, sha256) in listed {
        hasher.update(path.as_bytes());
        hasher.update([0]);
        hasher.update(sha256.as_bytes());
        hasher.update([b'\n']);
    }
    hex::encode(hasher.finalize())[..VERSION_LEN].to_string()
}

pub(crate) fn shown(name: &str) -> String {
    let clean: String = name.chars().filter(|c| !c.is_control()).collect();
    if clean.chars().count() > SHOWN_NAME_MAX {
        let cut: String = clean.chars().take(SHOWN_NAME_MAX).collect();
        format!("{cut}…")
    } else {
        clean
    }
}

fn rejected(code: &'static str, message: impl Into<String>) -> ServiceError {
    ServiceError::rejected(code, message)
}

fn megabytes(bytes: u64) -> u64 {
    bytes / MEGABYTE
}

pub(crate) struct Entry {
    pub index: usize,
    pub path: String,
    pub size: u64,
}

pub(crate) enum ListIssue {
    Entries,
    Broken,
    Name,
    Link(String),
    Path(String, PathIssue),
    Encrypted,
    Compression(String),
}

impl From<ListIssue> for ServiceError {
    fn from(issue: ListIssue) -> ServiceError {
        match issue {
            ListIssue::Entries => rejected(
                "own_site.entries",
                format!(
                    "В архиве больше {} записей. Положите в архив только файлы сайта",
                    own_site::ENTRIES_MAX
                ),
            ),
            ListIssue::Broken => {
                rejected("own_site.broken", "Архив повреждён, соберите его заново")
            }
            ListIssue::Name => rejected(
                "own_site.name",
                "Имя файла в архиве не прочитано. Соберите архив заново",
            ),
            ListIssue::Link(name) => rejected(
                "own_site.link",
                format!(
                    "{name}: в архиве ссылка на другой файл. Ссылки не поддерживаются, положите в архив сам файл"
                ),
            ),
            ListIssue::Path(name, issue) => rejected("own_site.path", format!("{name}: {issue}")),
            ListIssue::Encrypted => rejected(
                "own_site.encrypted",
                "Архив с паролем не подходит, соберите архив без пароля",
            ),
            ListIssue::Compression(name) => rejected(
                "own_site.compression",
                format!("{name}: файл сжат неизвестным способом. Соберите обычный zip-архив"),
            ),
        }
    }
}

pub(crate) fn single_top(entries: &[Entry]) -> Option<String> {
    let mut top: Option<&str> = None;
    for entry in entries {
        let (first, _) = entry.path.split_once('/')?;
        match top {
            None => top = Some(first),
            Some(seen) if seen == first => {}
            Some(_) => return None,
        }
    }
    top.map(str::to_string)
}

pub(crate) fn listed(zip: &mut ZipArchive<Cursor<&[u8]>>) -> Result<Vec<Entry>, ListIssue> {
    if zip.len() > own_site::ENTRIES_MAX {
        return Err(ListIssue::Entries);
    }
    let mut entries = Vec::new();
    for index in 0..zip.len() {
        let raw = zip.by_index_raw(index).map_err(|_| ListIssue::Broken)?;
        let Ok(name) = raw.name().map(|n| n.to_string()) else {
            return Err(ListIssue::Name);
        };
        if raw.is_symlink() {
            return Err(ListIssue::Link(shown(&name)));
        }
        if raw.is_dir() {
            continue;
        }
        let path = match own_site::entry_path(&name) {
            Ok(Some(path)) => path,
            Ok(None) => continue,
            Err(issue) => return Err(ListIssue::Path(shown(&name), issue)),
        };
        if raw.encrypted() {
            return Err(ListIssue::Encrypted);
        }
        if !matches!(
            raw.compression(),
            CompressionMethod::Stored | CompressionMethod::Deflated
        ) {
            return Err(ListIssue::Compression(shown(&name)));
        }
        entries.push(Entry {
            index,
            path,
            size: raw.size(),
        });
    }
    Ok(entries)
}

pub fn unpack(archive: &[u8]) -> ServiceResult<Unpacked> {
    if archive.is_empty() {
        return Err(rejected("own_site.empty_file", "Файл пустой"));
    }
    if archive.len() as u64 > ARCHIVE_MAX_BYTES {
        return Err(rejected(
            "own_site.too_big",
            format!(
                "Архив больше {} МБ. Уменьшите картинки и видео или вынесите их на другой хостинг",
                megabytes(ARCHIVE_MAX_BYTES)
            ),
        ));
    }
    let mut zip = ZipArchive::new(Cursor::new(archive))
        .map_err(|_| rejected("own_site.not_zip", "Это не zip-архив или он повреждён"))?;
    let mut entries = listed(&mut zip)?;
    let mut skipped = Vec::new();
    entries.retain(|entry| {
        if own_site::skip_reason(&entry.path) == Some(SkipReason::System) {
            skipped.push(Skipped {
                path: entry.path.clone(),
                reason: SkipReason::System,
            });
            return false;
        }
        true
    });
    if !entries.iter().any(|entry| entry.path == INDEX)
        && let Some(top) = single_top(&entries)
    {
        let prefix = format!("{top}/");
        for entry in &mut entries {
            entry.path = entry.path[prefix.len()..].to_string();
        }
    }
    entries.retain(|entry| match own_site::skip_reason(&entry.path) {
        Some(reason) => {
            skipped.push(Skipped {
                path: entry.path.clone(),
                reason,
            });
            false
        }
        None => true,
    });
    let mut seen = HashSet::new();
    for entry in &entries {
        if !seen.insert(entry.path.as_str()) {
            return Err(rejected(
                "own_site.duplicate",
                format!("{}: файл в архиве повторяется", shown(&entry.path)),
            ));
        }
    }
    if entries.is_empty() {
        return Err(rejected("own_site.no_files", "В архиве нет файлов сайта"));
    }
    if !seen.contains(INDEX) {
        return Err(rejected(
            "own_site.no_index",
            "В корне архива нет index.html — с него открывается главная. Переименуйте главную страницу в index.html",
        ));
    }
    if entries.len() > FILES_MAX {
        return Err(rejected(
            "own_site.files",
            format!(
                "В архиве {} файлов, а можно не больше {FILES_MAX}",
                entries.len()
            ),
        ));
    }
    let too_big = || {
        rejected(
            "own_site.site_too_big",
            format!(
                "Распакованный сайт больше {} МБ. Уменьшите картинки и видео или вынесите их на другой хостинг",
                megabytes(SITE_MAX_BYTES)
            ),
        )
    };
    let declared = entries
        .iter()
        .fold(0u64, |sum, entry| sum.saturating_add(entry.size));
    if declared > SITE_MAX_BYTES {
        return Err(too_big());
    }
    let mut files = Vec::with_capacity(entries.len());
    let mut total = 0u64;
    for entry in entries {
        let broken = || {
            rejected(
                "own_site.broken",
                format!(
                    "{}: файл в архиве повреждён, соберите архив заново",
                    shown(&entry.path)
                ),
            )
        };
        let reader = zip.by_index(entry.index).map_err(|_| broken())?;
        let bytes = read_all(reader, entry.size).map_err(|_| broken())?;
        total = total.saturating_add(bytes.len() as u64);
        if total > SITE_MAX_BYTES {
            return Err(too_big());
        }
        let sha256 = hex::encode(Sha256::digest(&bytes));
        files.push(OwnSiteFile {
            content_type: own_site::stored_type(&entry.path, &bytes),
            path: entry.path,
            bytes,
            sha256,
        });
    }
    let skipped_total = u32::try_from(skipped.len()).unwrap_or(u32::MAX);
    skipped.truncate(SKIPPED_SHOWN);
    Ok(Unpacked {
        files,
        bytes: total,
        skipped,
        skipped_total,
    })
}

fn archive_view(archive: &OwnSiteArchive) -> ArchiveView {
    ArchiveView {
        version: archive.version.clone(),
        name: archive.name.clone(),
        files: archive.files,
        bytes: archive.bytes,
        uploaded_at: archive.uploaded_at,
        skipped: archive
            .skipped
            .iter()
            .map(|item| SkippedView {
                path: item.path.clone(),
                reason: item.reason,
                label: item.reason.label(),
            })
            .collect(),
        skipped_total: archive.skipped_total,
        template: archive.template,
    }
}

pub struct OwnSiteOps<'a> {
    services: &'a Services,
}

impl<'a> OwnSiteOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        OwnSiteOps { services }
    }

    pub(crate) fn services(&self) -> &'a Services {
        self.services
    }

    pub(crate) async fn saved(&self) -> ServiceResult<()> {
        self.services.reload().await?;
        self.services.notify_settings_changed().await
    }

    fn landing_enabled(&self) -> bool {
        self.services.modules().is_enabled(ModuleId::Landing)
    }

    pub fn showing(&self) -> bool {
        self.services.settings().own_site.ready() && !self.landing_enabled()
    }

    pub fn view(&self) -> OwnSiteView {
        let site = self.services.settings().own_site.clone();
        let landing_enabled = self.landing_enabled();
        OwnSiteView {
            enabled: site.enabled,
            showing: site.ready() && !landing_enabled,
            landing_enabled,
            archive: site.archive.as_ref().map(archive_view),
            limits: LIMITS,
        }
    }

    pub async fn upload(
        &self,
        name: &str,
        archive: Bytes,
        admin: AdminId,
    ) -> ServiceResult<Uploaded> {
        let (unpacked, template) = tokio::task::spawn_blocking(move || {
            unpack(&archive).map(|unpacked| {
                let template = template_of(&unpacked.files);
                (unpacked, template)
            })
        })
        .await
        .map_err(|err| ServiceError::Internal(format!("архив не распакован: {err}")))??;
        let template = match template {
            Ok(template) => template,
            Err(mut problems) => {
                let total = problems.len();
                problems.truncate(PROBLEMS_SHOWN);
                return Ok(Uploaded::Rejected(Rejected {
                    archive: own_site::archive_name(name),
                    problems,
                    total,
                }));
            }
        };
        let version = version_of(&unpacked.files);
        let archive = OwnSiteArchive {
            version: version.clone(),
            name: own_site::archive_name(name),
            files: u32::try_from(unpacked.files.len()).unwrap_or(u32::MAX),
            bytes: unpacked.bytes,
            uploaded_at: self.services.now(),
            skipped: unpacked.skipped,
            skipped_total: unpacked.skipped_total,
            template,
        };
        let next = OwnSite {
            enabled: self.services.settings().own_site.enabled,
            archive: Some(archive.clone()),
        };
        let mut tx = self.services.store().begin().await?;
        tx.own_site().replace(&unpacked.files).await?;
        tx.settings()
            .set_as(keys::OWN_SITE, &next, Some(admin))
            .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "settings.own_site",
                "settings",
                None,
                json!({
                    "action": "uploaded",
                    "name": archive.name,
                    "version": version,
                    "files": archive.files,
                    "bytes": archive.bytes,
                    "skipped": archive.skipped_total,
                }),
            ))
            .await?;
        tx.commit().await?;
        self.services.own_site_cache().put(None);
        self.saved().await?;
        Ok(Uploaded::Ready(Box::new(self.view())))
    }

    pub async fn set_enabled(&self, enabled: bool, admin: AdminId) -> ServiceResult<OwnSiteView> {
        let current = self.services.settings().own_site.clone();
        if enabled && current.archive.is_none() {
            return Err(rejected(
                "own_site.no_archive",
                "Сначала загрузите архив сайта",
            ));
        }
        if current.enabled == enabled {
            return Ok(self.view());
        }
        let next = OwnSite {
            enabled,
            archive: current.archive,
        };
        let mut tx = self.services.store().begin().await?;
        tx.settings()
            .set_as(keys::OWN_SITE, &next, Some(admin))
            .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "settings.own_site",
                "settings",
                None,
                json!({
                    "action": if enabled { "enabled" } else { "disabled" },
                    "version": next.version(),
                }),
            ))
            .await?;
        tx.commit().await?;
        self.saved().await?;
        Ok(self.view())
    }

    pub async fn remove(&self, admin: AdminId) -> ServiceResult<OwnSiteView> {
        let current = self.services.settings().own_site.clone();
        let mut tx = self.services.store().begin().await?;
        let removed = tx.own_site().clear().await?;
        if current == OwnSite::default() && removed == 0 {
            return Ok(self.view());
        }
        tx.settings()
            .set_as(keys::OWN_SITE, &OwnSite::default(), Some(admin))
            .await?;
        forget(&mut tx).await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "settings.own_site",
                "settings",
                None,
                json!({
                    "action": "removed",
                    "name": current.archive.as_ref().map(|archive| archive.name.clone()),
                    "version": current.version(),
                }),
            ))
            .await?;
        tx.commit().await?;
        self.services.own_site_cache().put(None);
        self.saved().await?;
        Ok(self.view())
    }

    pub async fn files(&self) -> ServiceResult<Option<Arc<SiteFiles>>> {
        let settings = self.services.settings();
        let Some(version) = settings.own_site.version() else {
            return Ok(None);
        };
        let template = settings.own_site.template();
        let empty = OwnSiteFields::default();
        let fields = if template {
            &settings.own_site_fields
        } else {
            &empty
        };
        let brand = settings.logo_url();
        let mark = mark_of(fields, brand.as_deref());
        let cache = self.services.own_site_cache();
        if let Some(files) = cache.matching(version, &mark) {
            return Ok(Some(files));
        }
        let _loading = cache.loading.lock().await;
        if let Some(files) = cache.matching(version, &mark) {
            return Ok(Some(files));
        }
        let rows = self.services.store().conn().await?.own_site().all().await?;
        if rows.is_empty() {
            return Ok(None);
        }
        let files = Arc::new(SiteFiles::of(rows, template, fields, brand.as_deref()));
        if files.version != version {
            tracing::info!(
                expected = version,
                found = %files.version,
                "файлы своего сайта в базе новее настроек, настройки догонят после перезагрузки"
            );
        }
        cache.put(Some(files.clone()));
        Ok(Some(files))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut out);
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for (name, bytes) in entries {
                if name.ends_with('/') {
                    writer.add_directory(*name, options).unwrap();
                } else {
                    writer.start_file(*name, options).unwrap();
                    writer.write_all(bytes).unwrap();
                }
            }
            writer.finish().unwrap();
        }
        out.into_inner()
    }

    fn code(result: ServiceResult<Unpacked>) -> (&'static str, String) {
        match result {
            Err(ServiceError::Rejected { code, message }) => (code, message),
            other => panic!("ожидался отказ, а пришло {other:?}"),
        }
    }

    fn paths(unpacked: &Unpacked) -> Vec<&str> {
        let mut out: Vec<&str> = unpacked.files.iter().map(|f| f.path.as_str()).collect();
        out.sort_unstable();
        out
    }

    #[test]
    fn архив_сайта_распаковывается_с_типами_и_хешами() {
        let archive = zip_of(&[
            ("index.html", "<h1>Привет</h1>".as_bytes()),
            ("css/", b""),
            ("css/site.css", b"body{}"),
            ("img/logo.png", b"\x89PNG\r\n"),
            ("about/index.html", b"<p>about</p>"),
        ]);
        let unpacked = unpack(&archive).unwrap();
        assert_eq!(
            paths(&unpacked),
            [
                "about/index.html",
                "css/site.css",
                "img/logo.png",
                "index.html"
            ]
        );
        let index = unpacked
            .files
            .iter()
            .find(|f| f.path == "index.html")
            .unwrap();
        assert_eq!(index.content_type, "text/html; charset=utf-8");
        assert_eq!(
            index.sha256,
            hex::encode(Sha256::digest("<h1>Привет</h1>".as_bytes()))
        );
        let logo = unpacked
            .files
            .iter()
            .find(|f| f.path == "img/logo.png")
            .unwrap();
        assert_eq!(logo.content_type, "image/png");
        assert_eq!(
            unpacked.bytes,
            unpacked
                .files
                .iter()
                .map(|f| f.bytes.len() as u64)
                .sum::<u64>()
        );
        assert!(unpacked.skipped.is_empty());
        assert_eq!(version_of(&unpacked.files).len(), VERSION_LEN);
    }

    #[test]
    fn общая_верхняя_папка_снимается_а_мусор_пропускается() {
        let archive = zip_of(&[
            ("__MACOSX/site/._index.html", b"x"),
            ("site/index.html", b"<p>1</p>"),
            ("site/.DS_Store", b"x"),
            ("site/cabinet/index.html", b"x"),
            ("site/api/data.json", b"{}"),
            ("site/assets/app.js", b"1"),
            ("site/robots.txt", b"x"),
        ]);
        let unpacked = unpack(&archive).unwrap();
        assert_eq!(paths(&unpacked), ["assets/app.js", "index.html"]);
        let reasons: Vec<(&str, SkipReason)> = unpacked
            .skipped
            .iter()
            .map(|s| (s.path.as_str(), s.reason))
            .collect();
        assert_eq!(
            reasons,
            [
                ("__MACOSX/site/._index.html", SkipReason::System),
                (".DS_Store", SkipReason::Hidden),
                ("cabinet/index.html", SkipReason::Panel),
                ("api/data.json", SkipReason::Panel),
                ("robots.txt", SkipReason::Panel),
            ]
        );
        assert_eq!(unpacked.skipped_total, 5);
    }

    #[test]
    fn архив_с_выходом_из_папки_отклоняется_целиком() {
        for bad in [
            "../index.html",
            "site/../../etc/passwd",
            "/etc/passwd",
            "C:/x.html",
            "..\\x.html",
        ] {
            let archive = zip_of(&[("index.html", b"x"), (bad, b"x")]);
            assert_eq!(code(unpack(&archive)).0, "own_site.path", "{bad}");
        }
    }

    #[test]
    fn ссылки_в_архиве_отклоняются() {
        let mut out = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut out);
            let options = SimpleFileOptions::default();
            writer.start_file("index.html", options).unwrap();
            writer.write_all(b"x").unwrap();
            writer
                .add_symlink("passwd", "/etc/passwd", options)
                .unwrap();
            writer.finish().unwrap();
        }
        let (code, message) = code(unpack(&out.into_inner()));
        assert_eq!(code, "own_site.link");
        assert!(message.starts_with("passwd: "), "{message}");
    }

    #[test]
    fn архив_с_паролем_и_неизвестным_сжатием_отклоняется() {
        let mut out = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut out);
            let options =
                SimpleFileOptions::default().with_aes_encryption(zip::AesMode::Aes256, "secret");
            writer.start_file("index.html", options).unwrap();
            writer.write_all(b"x").unwrap();
            writer.finish().unwrap();
        }
        assert_eq!(code(unpack(&out.into_inner())).0, "own_site.encrypted");
        let mut bytes = zip_of(&[("index.html", b"<p>x</p>")]);
        let local = bytes.windows(4).position(|w| w == b"PK\x03\x04").unwrap();
        bytes[local + 8] = 14;
        let central = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        bytes[central + 10] = 14;
        assert_eq!(code(unpack(&bytes)).0, "own_site.compression");
    }

    #[test]
    fn без_главной_страницы_и_с_повторами_архив_не_принимается() {
        let archive = zip_of(&[("home.html", b"x"), ("img/a.png", b"x")]);
        assert_eq!(code(unpack(&archive)).0, "own_site.no_index");
        let archive = zip_of(&[("a/index.html", b"x"), ("b/index.html", b"x")]);
        assert_eq!(code(unpack(&archive)).0, "own_site.no_index");
        let archive = zip_of(&[
            ("index.html", b"x"),
            ("img/a.png", b"1"),
            ("./img/a.png", b"2"),
        ]);
        assert_eq!(code(unpack(&archive)).0, "own_site.duplicate");
        let archive = zip_of(&[(".DS_Store", b"x"), ("__MACOSX/a", b"x")]);
        assert_eq!(code(unpack(&archive)).0, "own_site.no_files");
        assert_eq!(code(unpack(b"")).0, "own_site.empty_file");
        assert_eq!(code(unpack(b"not a zip at all")).0, "own_site.not_zip");
    }

    #[test]
    fn пределы_по_размеру_и_числу_файлов() {
        let big = vec![b'a'; (SITE_MAX_BYTES + 1) as usize];
        let archive = zip_of(&[("index.html", b"x"), ("big.txt", &big)]);
        assert!((archive.len() as u64) < ARCHIVE_MAX_BYTES);
        assert_eq!(code(unpack(&archive)).0, "own_site.site_too_big");
        let names: Vec<String> = (0..=FILES_MAX).map(|i| format!("p/{i}.txt")).collect();
        let mut entries: Vec<(&str, &[u8])> =
            names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
        entries.push(("index.html", b"x"));
        let (code_files, message) = code(unpack(&zip_of(&entries)));
        assert_eq!(code_files, "own_site.files", "{message}");
        let oversized = vec![0u8; (ARCHIVE_MAX_BYTES + 1) as usize];
        assert_eq!(code(unpack(&oversized)).0, "own_site.too_big");
    }

    #[test]
    fn заявленный_размер_не_обманывает_распаковку() {
        let mut bytes = zip_of(&[("index.html", b"<p>long enough text</p>")]);
        let local = bytes.windows(4).position(|w| w == b"PK\x03\x04").unwrap();
        bytes[local + 22..local + 26].copy_from_slice(&3u32.to_le_bytes());
        let central = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        bytes[central + 24..central + 28].copy_from_slice(&3u32.to_le_bytes());
        assert_eq!(code(unpack(&bytes)).0, "own_site.broken");
    }

    #[test]
    fn версия_зависит_только_от_путей_и_содержимого() {
        let file = |path: &str, sha: &str| OwnSiteFile {
            path: path.into(),
            content_type: "text/plain".into(),
            bytes: Vec::new(),
            sha256: sha.into(),
        };
        let one = version_of(&[file("a", "1"), file("b", "2")]);
        let same = version_of(&[file("b", "2"), file("a", "1")]);
        let other = version_of(&[file("a", "1"), file("b", "3")]);
        assert_eq!(one, same);
        assert_ne!(one, other);
    }
}
