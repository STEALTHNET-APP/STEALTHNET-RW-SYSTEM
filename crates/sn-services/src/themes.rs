use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::ext_modules::package::read_all;
use crate::own_css::{StyleFile, short_hash};
use crate::own_site::{Entry, ListIssue, listed, shown, single_top};
use crate::services::Services;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sn_domain::css::{ArchiveCss, check_archive};
use sn_domain::ids::AdminId;
use sn_domain::own_site::{self, SkipReason};
use sn_domain::settings::keys;
use sn_domain::theme::{
    self, ARCHIVE_MAX_BYTES, AppliedTheme, COMMON_STYLE, FILES, FILES_MAX, FileRole, MANIFEST,
    MANIFEST_MAX_BYTES, PROBLEMS_SHOWN, Problem, STYLE_MAX_BYTES, Scope, Screen, StoredFile,
    StoredTheme, TAG_LEN, Themes, UNPACKED_MAX_BYTES,
};
use sn_store::{Db, ThemeFile, Tx};
use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Write};
use std::sync::Arc;
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

const MEGABYTE: u64 = 1024 * 1024;
const JSON_TYPE: &str = "application/json";
const FONT_TYPE: &str = "font/woff2";
const CSS_TYPE: &str = "text/css; charset=utf-8";
const SAMPLE: [(&str, &[u8]); 2] = [
    (MANIFEST, include_bytes!("theme_sample/theme.json")),
    ("README.txt", include_bytes!("theme_sample/README.txt")),
];

pub const CHANGED: &str = "theme.changed";
pub const NO_THEME: &str = "theme.not_found";
pub const INVALID: &str = "theme.invalid";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThemeView {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub archive: String,
    pub uploaded_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo_url: Option<String>,
    pub styled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppliedView {
    #[serde(flatten)]
    pub theme: ThemeView,
    pub scope: Scope,
    pub since: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Limits {
    pub archive_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThemesView {
    pub draft: Option<ThemeView>,
    pub current: Option<AppliedView>,
    pub previous: Option<AppliedView>,
    pub limits: Limits,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    pub archive: String,
    pub problems: Vec<Problem>,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Uploaded {
    Ready(Box<ThemesView>),
    Rejected(Rejected),
}

#[derive(Debug)]
struct Unpacked {
    spec: theme::ThemeSpec,
    files: Vec<ThemeFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeArchive {
    pub bytes: Vec<u8>,
}

impl From<&StoredTheme> for ThemeView {
    fn from(theme: &StoredTheme) -> ThemeView {
        ThemeView {
            id: theme.id.clone(),
            name: theme.spec.name.clone(),
            version: theme.spec.version.clone(),
            archive: theme.archive.clone(),
            uploaded_at: theme.uploaded_at,
            logo_url: theme.logo_url(),
            styled: theme.styled(),
        }
    }
}

impl From<&AppliedTheme> for AppliedView {
    fn from(applied: &AppliedTheme) -> AppliedView {
        AppliedView {
            theme: ThemeView::from(&applied.theme),
            scope: applied.scope,
            since: applied.since,
        }
    }
}

fn whole(text: impl Into<String>) -> Vec<Problem> {
    vec![Problem::file("", text)]
}

fn list_problem(issue: ListIssue) -> Vec<Problem> {
    match issue {
        ListIssue::Entries => whole("в архиве слишком много записей"),
        ListIssue::Broken | ListIssue::Name => whole("архив повреждён, соберите его заново"),
        ListIssue::Link(name) => vec![Problem::file(
            name,
            "это ссылка на другой файл, положите в архив сам файл",
        )],
        ListIssue::Path(name, issue) => vec![Problem::file(name, issue.to_string())],
        ListIssue::Encrypted => whole("архив с паролем не подходит, соберите его без пароля"),
        ListIssue::Compression(name) => vec![Problem::file(
            name,
            "файл сжат неизвестным способом, соберите обычный ZIP",
        )],
    }
}

fn tidy(mut entries: Vec<Entry>) -> Vec<Entry> {
    entries.retain(|entry| {
        !matches!(
            own_site::skip_reason(&entry.path),
            Some(SkipReason::System | SkipReason::Hidden)
        )
    });
    if !entries.iter().any(|entry| entry.path == MANIFEST)
        && let Some(top) = single_top(&entries)
    {
        let prefix = format!("{top}/");
        for entry in &mut entries {
            entry.path = entry.path[prefix.len()..].to_string();
        }
    }
    entries
}

fn read_entry(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    entry: &Entry,
    left: &mut u64,
) -> Result<Vec<u8>, Problem> {
    if entry.size > *left {
        return Err(Problem::file(&entry.path, "файл слишком большой"));
    }
    let broken = || Problem::file(&entry.path, "файл в архиве повреждён");
    let reader = zip.by_index(entry.index).map_err(|_| broken())?;
    let bytes = read_all(reader, entry.size).map_err(|_| broken())?;
    *left -= bytes.len() as u64;
    Ok(bytes)
}

fn stored(path: &str, content_type: &str, bytes: Vec<u8>) -> ThemeFile {
    ThemeFile {
        path: path.to_string(),
        content_type: content_type.to_string(),
        sha256: hex::encode(Sha256::digest(&bytes)),
        bytes,
    }
}

fn unpack(archive: &[u8]) -> Result<Unpacked, Vec<Problem>> {
    if archive.is_empty() {
        return Err(whole("файл пустой"));
    }
    if archive.len() as u64 > ARCHIVE_MAX_BYTES {
        return Err(whole(format!(
            "архив больше {} МБ",
            ARCHIVE_MAX_BYTES / MEGABYTE
        )));
    }
    let mut zip = ZipArchive::new(Cursor::new(archive))
        .map_err(|_| whole("это не ZIP-архив или он повреждён"))?;
    let entries = tidy(listed(&mut zip).map_err(list_problem)?);
    if entries.len() > FILES_MAX {
        return Err(whole(format!(
            "в архиве {} файлов, а можно не больше {FILES_MAX}",
            entries.len()
        )));
    }
    let declared = entries
        .iter()
        .fold(0u64, |sum, entry| sum.saturating_add(entry.size));
    if declared > UNPACKED_MAX_BYTES {
        return Err(whole(format!(
            "распакованная тема больше {} МБ",
            UNPACKED_MAX_BYTES / MEGABYTE
        )));
    }
    let mut seen = HashSet::new();
    let mut problems = Vec::new();
    for entry in &entries {
        if !seen.insert(entry.path.as_str()) {
            problems.push(Problem::file(shown(&entry.path), "файл повторяется"));
        } else if theme::role(&entry.path) == FileRole::Foreign {
            problems.push(Problem::file(
                shown(&entry.path),
                theme::refusal(&entry.path),
            ));
        }
    }
    let Some(manifest) = entries.iter().find(|entry| entry.path == MANIFEST) else {
        problems.push(Problem::file(MANIFEST, "нет в корне архива"));
        return Err(problems);
    };
    let mut left = MANIFEST_MAX_BYTES;
    let raw = match read_entry(&mut zip, manifest, &mut left) {
        Ok(raw) => raw,
        Err(problem) => {
            problems.push(problem);
            return Err(problems);
        }
    };
    let mut left = UNPACKED_MAX_BYTES;
    let sheets = read_styles(&mut zip, &entries, &mut left, &mut problems);
    let styled = !sheets.is_empty() || !problems.is_empty();
    let spec = match theme::parse(&raw, styled) {
        Ok(spec) => Some(spec),
        Err(found) => {
            problems.extend(found);
            None
        }
    };
    let mut files = vec![stored(MANIFEST, JSON_TYPE, raw)];
    let logo = spec.as_ref().and_then(|spec| spec.logo.as_deref());
    let mut wanted: BTreeMap<&str, (&str, Option<u32>)> = BTreeMap::new();
    for path in spec.iter().flat_map(theme::ThemeSpec::files) {
        wanted.insert(path, (MANIFEST, None));
    }
    for (name, sheet) in &sheets {
        for (path, line) in sheet.css.files() {
            if entries.iter().all(|entry| entry.path != path) {
                problems.push(lost(name, Some(line), path));
            } else {
                wanted.entry(path).or_insert((*name, Some(line)));
            }
        }
    }
    for (path, (from, line)) in wanted {
        let Some(entry) = entries.iter().find(|entry| entry.path == path) else {
            problems.push(lost(from, line, path));
            continue;
        };
        let bytes = match read_entry(&mut zip, entry, &mut left) {
            Ok(bytes) => bytes,
            Err(problem) => {
                problems.push(problem);
                continue;
            }
        };
        match checked(path, bytes, logo == Some(path)) {
            Ok(file) => files.push(file),
            Err(text) => problems.push(Problem::file(shown(path), text)),
        }
    }
    match spec {
        Some(spec) if problems.is_empty() => {
            let built = built(&sheets, &files);
            files.extend(
                sheets
                    .into_iter()
                    .map(|(name, sheet)| stored(name, CSS_TYPE, sheet.raw)),
            );
            files.extend(built);
            Ok(Unpacked { spec, files })
        }
        _ => Err(problems),
    }
}

struct Sheet {
    raw: Vec<u8>,
    css: ArchiveCss,
}

type Sheets = BTreeMap<&'static str, Sheet>;

fn lost(file: &str, line: Option<u32>, path: &str) -> Problem {
    Problem {
        file: file.to_string(),
        place: line.map(|line| format!("строка {line}")),
        text: format!("в архиве нет файла {}", shown(path)),
    }
}

fn read_styles(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    entries: &[Entry],
    left: &mut u64,
    problems: &mut Vec<Problem>,
) -> Sheets {
    let mut sheets = Sheets::new();
    let names = std::iter::once(COMMON_STYLE).chain(Screen::ALL.map(Screen::style));
    for name in names {
        let Some(entry) = entries.iter().find(|entry| entry.path == name) else {
            continue;
        };
        if entry.size > STYLE_MAX_BYTES {
            problems.push(Problem::file(
                name,
                format!("стиль больше {} КБ", STYLE_MAX_BYTES / 1024),
            ));
            continue;
        }
        let raw = match read_entry(zip, entry, left) {
            Ok(raw) => raw,
            Err(problem) => {
                problems.push(problem);
                continue;
            }
        };
        let Ok(text) = std::str::from_utf8(&raw) else {
            problems.push(Problem::file(name, "сохраните файл в кодировке UTF-8"));
            continue;
        };
        match check_archive(text) {
            Ok(css) if css.is_empty() => {}
            Ok(css) => {
                sheets.insert(name, Sheet { raw, css });
            }
            Err(errors) => problems.extend(errors.into_iter().map(|error| Problem {
                file: name.to_string(),
                place: error.line.map(|line| format!("строка {line}")),
                text: error.reason,
            })),
        }
    }
    sheets
}

fn checked(path: &str, bytes: Vec<u8>, logo: bool) -> Result<ThemeFile, String> {
    match theme::role(path) {
        FileRole::Font => {
            theme::check_font(&bytes)?;
            Ok(stored(path, FONT_TYPE, bytes))
        }
        FileRole::Image if logo => {
            let kind = theme::check_logo(&bytes)?;
            Ok(stored(path, kind.content_type(), bytes))
        }
        FileRole::Image => {
            let (kind, safe) = theme::check_image(&bytes)?;
            Ok(stored(path, kind.content_type(), safe.into_owned()))
        }
        _ => Err("в стилях можно указать только картинку или шрифт WOFF2".to_string()),
    }
}

fn built(sheets: &Sheets, files: &[ThemeFile]) -> Vec<ThemeFile> {
    let url = |path: &str| {
        let file = files.iter().find(|file| file.path == path)?;
        public(file).map(|file| file.url())
    };
    Screen::ALL
        .into_iter()
        .filter_map(|screen| {
            let text: String = [COMMON_STYLE, screen.style()]
                .iter()
                .filter_map(|name| sheets.get(name))
                .map(|sheet| sheet.css.linked(url))
                .collect();
            (!text.is_empty()).then(|| stored(&screen.built(), CSS_TYPE, text.into_bytes()))
        })
        .collect()
}

fn public(file: &ThemeFile) -> Option<StoredFile> {
    let extension = match file.content_type.as_str() {
        CSS_TYPE if theme::is_built(&file.path) => "css",
        kind => public_extension(kind)?,
    };
    Some(StoredFile {
        path: file.path.clone(),
        tag: file.sha256[..TAG_LEN].to_string(),
        extension: extension.to_string(),
    })
}

fn theme_id(files: &[ThemeFile]) -> String {
    let mut listed: Vec<String> = files
        .iter()
        .map(|file| format!("{}\0{}\n", file.path, file.sha256))
        .collect();
    listed.sort_unstable();
    short_hash(listed.concat().as_bytes())
}

fn public_extension(content_type: &str) -> Option<&'static str> {
    match content_type {
        FONT_TYPE => Some("woff2"),
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/webp" => Some("webp"),
        "image/svg+xml" => Some("svg"),
        _ => None,
    }
}

pub(crate) fn zipped<'f>(
    files: impl Iterator<Item = (&'f str, &'f [u8])>,
) -> ServiceResult<Vec<u8>> {
    let failed = |err: String| ServiceError::Internal(format!("архив темы не собран: {err}"));
    let mut out = Cursor::new(Vec::new());
    let mut writer = zip::ZipWriter::new(&mut out);
    for (path, bytes) in files {
        writer
            .start_file(path, SimpleFileOptions::default())
            .map_err(|err| failed(err.to_string()))?;
        writer
            .write_all(bytes)
            .map_err(|err| failed(err.to_string()))?;
    }
    writer.finish().map_err(|err| failed(err.to_string()))?;
    Ok(out.into_inner())
}

fn changed() -> ServiceError {
    ServiceError::rejected(CHANGED, "Темы уже изменились. Обновите страницу")
}

pub struct ThemeOps<'a> {
    services: &'a Services,
}

impl<'a> ThemeOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        ThemeOps { services }
    }

    pub(crate) fn services(&self) -> &'a Services {
        self.services
    }

    pub fn view(&self) -> ThemesView {
        let settings = self.services.settings();
        let themes = &settings.themes;
        ThemesView {
            draft: themes.draft.as_ref().map(ThemeView::from),
            current: themes.current.as_ref().map(AppliedView::from),
            previous: themes.previous.first().map(AppliedView::from),
            limits: Limits {
                archive_bytes: ARCHIVE_MAX_BYTES,
            },
        }
    }

    async fn change(
        &self,
        admin: AdminId,
        edit: impl FnOnce(&mut Themes) -> ServiceResult<Value>,
        files: Option<(&str, &[ThemeFile])>,
    ) -> ServiceResult<ThemesView> {
        let mut tx: Tx = self.services.store().begin().await?;
        tx.themes().lock().await?;
        let mut themes: Themes = tx
            .settings()
            .get_as(keys::THEMES)
            .await?
            .unwrap_or_default();
        let details = edit(&mut themes)?;
        if let Some((id, files)) = files {
            tx.themes().put(id, files).await?;
        }
        tx.themes().keep(&themes.ids()).await?;
        if themes == Themes::default() {
            tx.settings().delete(keys::THEMES).await?;
        } else {
            tx.settings()
                .set_as(keys::THEMES, &themes, Some(admin))
                .await?;
        }
        tx.audit()
            .record(&Actor::Admin(admin).audit("settings.theme", "settings", None, details))
            .await?;
        tx.commit().await?;
        self.services.reload().await?;
        self.services.notify_settings_changed().await?;
        Ok(self.view())
    }

    pub async fn upload(
        &self,
        name: &str,
        archive: Bytes,
        admin: AdminId,
    ) -> ServiceResult<Uploaded> {
        let archive_name = own_site::archive_name(name);
        let unpacked = tokio::task::spawn_blocking(move || unpack(&archive))
            .await
            .map_err(|err| ServiceError::Internal(format!("архив не распакован: {err}")))?;
        let Unpacked { spec, files } = match unpacked {
            Ok(unpacked) => unpacked,
            Err(mut problems) => {
                let total = problems.len();
                problems.truncate(PROBLEMS_SHOWN);
                return Ok(Uploaded::Rejected(Rejected {
                    archive: archive_name,
                    problems,
                    total,
                }));
            }
        };
        let id = theme_id(&files);
        let draft = StoredTheme {
            id: id.clone(),
            files: files.iter().filter_map(public).collect(),
            spec,
            archive: archive_name,
            uploaded_at: self.services.now(),
        };
        let details = json!({
            "action": "uploaded",
            "name": draft.spec.name,
            "archive": draft.archive,
            "theme": id,
        });
        let view = self
            .change(
                admin,
                |themes| {
                    themes.draft = Some(draft);
                    Ok(details)
                },
                Some((&id, &files)),
            )
            .await?;
        Ok(Uploaded::Ready(Box::new(view)))
    }

    pub async fn apply(&self, id: &str, scope: Scope, admin: AdminId) -> ServiceResult<ThemesView> {
        let now = self.services.now();
        self.change(
            admin,
            |themes| {
                let draft = themes.draft.as_ref().filter(|draft| draft.id == id);
                let name = draft.ok_or_else(changed)?.spec.name.clone();
                themes.apply(scope, now);
                Ok(json!({ "action": "applied", "name": name, "theme_for": scope, "theme": id }))
            },
            None,
        )
        .await
    }

    pub async fn discard(&self, id: &str, admin: AdminId) -> ServiceResult<ThemesView> {
        self.change(
            admin,
            |themes| {
                let draft = themes.draft.take().filter(|draft| draft.id == id);
                let name = draft.ok_or_else(changed)?.spec.name;
                Ok(json!({ "action": "discarded", "name": name, "theme": id }))
            },
            None,
        )
        .await
    }

    pub async fn set_scope(
        &self,
        id: &str,
        scope: Scope,
        admin: AdminId,
    ) -> ServiceResult<ThemesView> {
        self.change(
            admin,
            |themes| {
                let current = themes
                    .current
                    .as_mut()
                    .filter(|current| current.theme.id == id)
                    .ok_or_else(changed)?;
                current.scope = scope;
                Ok(json!({
                    "action": "scope",
                    "name": current.theme.spec.name,
                    "theme_for": scope,
                    "theme": id,
                }))
            },
            None,
        )
        .await
    }

    pub async fn restore(&self, id: &str, admin: AdminId) -> ServiceResult<ThemesView> {
        let now = self.services.now();
        self.change(
            admin,
            |themes| {
                if !themes.restore(id, now) {
                    return Err(changed());
                }
                let current = themes.current.as_ref();
                Ok(json!({
                    "action": "restored",
                    "name": current.map(|current| &current.theme.spec.name),
                    "theme_for": current.map(|current| current.scope),
                    "theme": id,
                }))
            },
            None,
        )
        .await
    }

    pub async fn reset(&self, admin: AdminId) -> ServiceResult<ThemesView> {
        if self.services.settings().themes.current.is_none() {
            return Ok(self.view());
        }
        self.change(
            admin,
            |themes| {
                let name = themes
                    .current
                    .as_ref()
                    .map(|current| current.theme.spec.name.clone());
                if !themes.reset() {
                    return Err(changed());
                }
                Ok(json!({ "action": "reset", "name": name }))
            },
            None,
        )
        .await
    }

    pub fn style(&self) -> Option<Arc<StyleFile>> {
        let settings = self.services.settings();
        let current = settings.themes.current.as_ref()?;
        StyleFile::plain(theme::style(&current.theme, current.scope), FILES)
    }

    pub fn preview_style(&self, id: &str) -> Option<Arc<StyleFile>> {
        let settings = self.services.settings();
        let found = settings.themes.find(id)?;
        StyleFile::plain(theme::style(found, Scope::All), FILES)
    }

    pub fn style_of(&self, version: &str) -> Option<Arc<StyleFile>> {
        let current = self.style();
        if current
            .as_ref()
            .is_some_and(|style| style.version == version)
        {
            return current;
        }
        let settings = self.services.settings();
        settings
            .themes
            .stored()
            .filter_map(|theme| self.preview_style(&theme.id))
            .find(|style| style.version == version)
            .or(current)
    }

    pub async fn public_file(
        &self,
        tag: &str,
        extension: &str,
    ) -> ServiceResult<Option<ThemeFile>> {
        let settings = self.services.settings();
        let Some((id, file)) = settings.themes.file(tag, extension) else {
            return Ok(None);
        };
        Ok(self
            .services
            .store()
            .conn()
            .await?
            .themes()
            .get(id, &file.path)
            .await?)
    }

    pub async fn archive(&self, id: &str) -> ServiceResult<ThemeArchive> {
        let settings = self.services.settings();
        let missing = || ServiceError::rejected(NO_THEME, "Такой темы уже нет. Обновите страницу");
        settings.themes.find(id).ok_or_else(missing)?;
        let files = self.services.store().conn().await?.themes().all(id).await?;
        if files.is_empty() {
            return Err(missing());
        }
        Ok(ThemeArchive {
            bytes: zipped(
                files
                    .iter()
                    .filter(|file| !theme::is_built(&file.path))
                    .map(|file| (file.path.as_str(), file.bytes.as_slice())),
            )?,
        })
    }

    pub fn sample(&self) -> ServiceResult<ThemeArchive> {
        Ok(ThemeArchive {
            bytes: zipped(SAMPLE.into_iter())?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problems(files: &[(&str, &[u8])]) -> Vec<Problem> {
        unpack(&zipped(files.iter().copied()).unwrap()).unwrap_err()
    }

    const PLAIN: &[u8] = br##"{"format":1,"name":"A","colors":{"light":{"button":"#0B7A53"}}}"##;

    #[test]
    fn образец_загружается() {
        let archive = zipped(SAMPLE.into_iter()).unwrap();
        let unpacked = unpack(&archive).unwrap();
        assert_eq!(unpacked.spec.name, "Мята");
        assert!(unpacked.spec.light.base.is_some() && unpacked.spec.dark.base.is_some());
        assert_eq!(unpacked.files.len(), 1);
    }

    #[test]
    fn архив_из_папки_и_мусор_архиватора_подходят() {
        let archive = zipped(
            [
                ("тема/theme.json", PLAIN),
                ("тема/.DS_Store", b"x".as_slice()),
                ("тема/readme.md", b"x".as_slice()),
                ("__MACOSX/тема/._theme.json", b"x".as_slice()),
            ]
            .into_iter(),
        )
        .unwrap();
        assert_eq!(unpack(&archive).unwrap().spec.name, "A");
    }

    #[test]
    fn скрипты_страницы_и_чужие_стили_не_принимаются() {
        let found = problems(&[
            (MANIFEST, PLAIN),
            ("a.js", b"x"),
            ("index.html", b"x"),
            ("pay.css", b"x"),
            ("css/mini.css", b"x"),
        ]);
        let files: Vec<&str> = found.iter().map(|problem| problem.file.as_str()).collect();
        assert_eq!(files, ["a.js", "index.html", "pay.css", "css/mini.css"]);
    }

    #[test]
    fn подмена_содержимого_и_пропажи_видны() {
        let spec: &[u8] =
            br#"{"format":1,"name":"A","logo":"logo.png","font":[{"file":"a.woff2"}]}"#;
        let found = problems(&[(MANIFEST, spec), ("logo.png", b"<svg onload=alert(1)>")]);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].text.contains("a.woff2"));
        assert_eq!(found[1].file, "logo.png");
        assert_eq!(
            problems(&[("a.txt", b"x"), ("b.txt", b"x")])[0].file,
            MANIFEST
        );
    }

    #[test]
    fn выход_из_папки_бомба_и_не_архив_отклоняются() {
        assert!(!problems(&[(MANIFEST, PLAIN), ("../a.png", b"x")]).is_empty());
        let zeros = vec![b' '; UNPACKED_MAX_BYTES as usize + 1];
        let found = problems(&[(MANIFEST, PLAIN), ("a.png", &zeros)]);
        assert!(found[0].text.contains("больше 20 МБ"), "{found:?}");
        let found = problems(&[(MANIFEST, &zeros[..MANIFEST_MAX_BYTES as usize + 1])]);
        assert_eq!(found[0].text, "файл слишком большой");
        assert!(unpack(b"").is_err() && unpack(b"PK nope").is_err());
        let many: Vec<String> = (0..FILES_MAX).map(|n| format!("{n}.txt")).collect();
        let mut files: Vec<(&str, &[u8])> = many.iter().map(|n| (n.as_str(), PLAIN)).collect();
        files.push((MANIFEST, PLAIN));
        assert!(problems(&files)[0].text.contains("не больше 200"));
    }

    #[test]
    fn скачанный_архив_даёт_ту_же_тему() {
        let first = unpack(&zipped([(MANIFEST, PLAIN)].into_iter()).unwrap()).unwrap();
        let again = zipped(
            first
                .files
                .iter()
                .map(|file| (file.path.as_str(), file.bytes.as_slice())),
        )
        .unwrap();
        assert_eq!(
            theme_id(&unpack(&again).unwrap().files),
            theme_id(&first.files)
        );
    }

    const ICON: &[u8] =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 2 2"><path d="M0 0h1v1z"/></svg>"#;

    #[test]
    fn стили_собираются_по_экранам_с_адресами_файлов() {
        let only: &[u8] = br#"{"format":1,"name":"A"}"#;
        let archive = zipped(
            [
                (MANIFEST, only),
                ("style.css", b"a{background:url(icons/a.svg)}".as_slice()),
                ("mini.css", b".mn{background:url(icons/a.svg)}".as_slice()),
                ("icons/a.svg", ICON),
                ("icons/spare.png", b"x".as_slice()),
            ]
            .into_iter(),
        )
        .unwrap();
        let first = unpack(&archive).unwrap();
        let text = |files: &[ThemeFile], path: &str| {
            let file = files.iter().find(|file| file.path == path).unwrap();
            String::from_utf8(file.bytes.clone()).unwrap()
        };
        let mini = text(&first.files, "@mini.css");
        assert!(mini.contains(".mn{") && mini.starts_with("a{"), "{mini}");
        assert_eq!(mini.matches("url(\"/api/public/theme/").count(), 2);
        let landing = text(&first.files, "@landing.css");
        assert!(!landing.contains(".mn"), "{landing}");
        assert!(
            first
                .files
                .iter()
                .all(|file| file.path != "icons/spare.png")
        );
        let again = zipped(
            first
                .files
                .iter()
                .filter(|file| !theme::is_built(&file.path))
                .map(|file| (file.path.as_str(), file.bytes.as_slice())),
        )
        .unwrap();
        assert_eq!(
            theme_id(&unpack(&again).unwrap().files),
            theme_id(&first.files)
        );
    }

    #[test]
    fn ошибки_стилей_называют_файл_и_строку() {
        let big = vec![b' '; STYLE_MAX_BYTES as usize + 1];
        let found = problems(&[
            (MANIFEST, br#"{"format":1,"name":"A"}"#),
            (
                "mini.css",
                b"a{color:red}\nb{background:url(images/fon.webp)}",
            ),
            (
                "landing.css",
                b"a{background:url(https://example.com/a.png)}\nb::after{content:\"1\"}",
            ),
            ("cabinet.css", b"a{background:url(a.svg)}"),
            ("a.svg", b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1 1\"><script>alert(1)</script></svg>"),
            ("style.css", &big),
            ("connect.css", b"\xff\xfe"),
        ]);
        let shown: Vec<(&str, Option<&str>)> = found
            .iter()
            .map(|problem| (problem.file.as_str(), problem.place.as_deref()))
            .collect();
        assert_eq!(
            shown,
            [
                ("style.css", None),
                ("landing.css", Some("строка 1")),
                ("landing.css", Some("строка 2")),
                ("connect.css", None),
                ("mini.css", Some("строка 2")),
                ("a.svg", None),
            ],
            "{found:?}"
        );
    }
}
