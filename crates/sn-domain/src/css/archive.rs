use super::{
    CssError, CssSite, Kind, Piece, Rules, after, check_pieces, clean, closing, inline_url,
    own_image, read, shown, starts_declaration,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

const TEXT_PROPERTIES: [&str; 13] = [
    "content",
    "quotes",
    "list-style",
    "list-style-type",
    "text-overflow",
    "hyphenate-character",
    "-webkit-hyphenate-character",
    "text-emphasis",
    "text-emphasis-style",
    "-webkit-text-emphasis",
    "-webkit-text-emphasis-style",
    "-epub-text-emphasis",
    "-epub-text-emphasis-style",
];
const IMAGE_FUNCTIONS: [&str; 3] = ["url", "image-set", "-webkit-image-set"];
const COLOR_FUNCTIONS: [&str; 10] = [
    "rgb",
    "rgba",
    "hsl",
    "hsla",
    "hwb",
    "lab",
    "lch",
    "oklab",
    "oklch",
    "color-mix",
];
const PATH_MAX: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Link {
    start: usize,
    end: usize,
    line: u32,
    path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArchiveCss {
    source: String,
    links: Vec<Link>,
}

impl ArchiveCss {
    pub fn is_empty(&self) -> bool {
        self.source.trim().is_empty()
    }

    pub fn files(&self) -> BTreeMap<&str, u32> {
        let mut files = BTreeMap::new();
        for link in &self.links {
            files.entry(link.path.as_str()).or_insert(link.line);
        }
        files
    }

    pub fn linked(&self, url: impl Fn(&str) -> Option<String>) -> String {
        let mut out = String::with_capacity(self.source.len());
        let mut from = 0;
        for link in &self.links {
            out.push_str(&self.source[from..link.start]);
            out.push_str(&format!("url(\"{}\")", url(&link.path).unwrap_or_default()));
            from = link.end;
        }
        out.push_str(&self.source[from..]);
        out
    }
}

struct Fault {
    at: usize,
    error: CssError,
}

fn archive_path(url: &str) -> Result<String, String> {
    let font = url
        .rsplit_once('.')
        .is_some_and(|(_, kind)| matches!(kind, "woff" | "woff2" | "ttf" | "otf"));
    let example = if font {
        "fonts/text.woff2"
    } else {
        "images/fon.webp"
    };
    if url.starts_with("//") || super::has_scheme(url) {
        return Err(format!(
            "адрес «{}» нельзя: положите файл в архив и укажите путь, например {example}",
            shown(url)
        ));
    }
    if url.starts_with('/') {
        return Err(format!(
            "адрес «{}» нельзя: укажите путь к файлу в архиве, например {example}",
            shown(url)
        ));
    }
    let path = url.trim_start_matches("./");
    let plain = path.len() <= PATH_MAX
        && !path.contains(['\\', '?', '#', '%', '"'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."));
    if plain {
        Ok(path.to_string())
    } else {
        Err(format!(
            "путь «{}» нельзя: нужен простой путь от корня архива, например {example}",
            shown(url)
        ))
    }
}

fn text_fault(pieces: &[Piece], at: usize, property: &str) -> Option<Fault> {
    let fault = |place: usize, reason: String| {
        Some(Fault {
            at,
            error: CssError::at(pieces[place].line, reason),
        })
    };
    let mut depth = 0usize;
    let mut open: Vec<bool> = Vec::new();
    for (place, piece) in pieces.iter().enumerate().skip(at + 1) {
        if depth == 0 && matches!(piece.kind, Kind::Semicolon | Kind::Open('{')) {
            return None;
        }
        let in_url = open.last().copied().unwrap_or(false);
        match &piece.kind {
            Kind::Text(text) if !in_url && text.chars().any(char::is_alphanumeric) => {
                return fault(
                    place,
                    format!("в {property} нельзя писать буквы и цифры, только знаки вроде •"),
                );
            }
            Kind::Function(name) => {
                let name = name.to_ascii_lowercase();
                let known = IMAGE_FUNCTIONS.contains(&name.as_str())
                    || COLOR_FUNCTIONS.contains(&name.as_str())
                    || name.ends_with("gradient")
                    || (depth > 0 && matches!(name.as_str(), "type" | "calc"));
                if !known {
                    return fault(place, format!("в {property} нельзя {name}()"));
                }
            }
            _ => {}
        }
        match &piece.kind {
            Kind::Function(name) => {
                depth += 1;
                open.push(matches!(name.to_ascii_lowercase().as_str(), "url" | "type"));
            }
            Kind::Open(_) => {
                depth += 1;
                open.push(false);
            }
            Kind::Close(_) => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
                open.pop();
            }
            _ => {}
        }
    }
    None
}

fn survey(
    pieces: &[Piece],
    path_of: impl Fn(&str) -> Result<String, String>,
) -> (Vec<Link>, Vec<Fault>) {
    let mut links = Vec::new();
    let mut faults = Vec::new();
    for (at, piece) in pieces.iter().enumerate() {
        let found = match &piece.kind {
            Kind::Url(url) => Some((url, piece.end)),
            Kind::Function(name) if name.eq_ignore_ascii_case("url") => match after(pieces, at) {
                Some(Kind::Text(url)) => Some((url, pieces[closing(pieces, at)].end)),
                _ => None,
            },
            Kind::At(name) if name.eq_ignore_ascii_case("counter-style") => {
                faults.push(Fault {
                    at,
                    error: CssError::at(piece.line, "@counter-style в теме нельзя"),
                });
                None
            }
            Kind::Ident(name) if starts_declaration(pieces, at) => {
                let name = name.to_ascii_lowercase();
                if TEXT_PROPERTIES.contains(&name.as_str()) {
                    faults.extend(text_fault(pieces, at, &name));
                }
                None
            }
            _ => None,
        };
        let Some((url, end)) = found else { continue };
        match inline_url(url, piece.line) {
            Ok(true) => {}
            Ok(false) => match path_of(url.trim()) {
                Ok(path) => links.push(Link {
                    start: piece.start,
                    end,
                    line: piece.line,
                    path,
                }),
                Err(reason) => faults.push(Fault {
                    at,
                    error: CssError::at(piece.line, reason),
                }),
            },
            Err(error) => faults.push(Fault { at, error }),
        }
    }
    (links, faults)
}

fn structure(source: &str) -> Result<Vec<Piece>, CssError> {
    let pieces = read(source)?;
    check_pieces(&pieces, &|_, _| Ok(None))?;
    Rules {
        source,
        pieces: &pieces,
    }
    .sheet(0, pieces.len())?;
    Ok(pieces)
}

pub fn check_archive(raw: &str) -> Result<ArchiveCss, Vec<CssError>> {
    let text = clean(raw);
    if text.trim().is_empty() {
        return Ok(ArchiveCss::default());
    }
    let source = format!("{text}\n");
    let pieces = structure(&source).map_err(|error| vec![error])?;
    let (links, faults) = survey(&pieces, archive_path);
    if faults.is_empty() {
        Ok(ArchiveCss { source, links })
    } else {
        Err(faults.into_iter().map(|fault| fault.error).collect())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Exported {
    pub text: String,
    pub images: BTreeSet<String>,
    pub dropped: Vec<String>,
}

fn declaration(pieces: &[Piece], at: usize) -> (usize, usize) {
    let mut from = at;
    let mut depth = 0usize;
    while from > 0 {
        let kind = &pieces[from - 1].kind;
        if depth == 0 && matches!(kind, Kind::Semicolon | Kind::Open('{') | Kind::Close('}')) {
            break;
        }
        if kind.closes() {
            depth += 1;
        } else if kind.opens() {
            depth = depth.saturating_sub(1);
        }
        from -= 1;
    }
    let mut to = from;
    let mut depth = 0usize;
    while to < pieces.len() {
        let kind = &pieces[to].kind;
        if depth == 0 && matches!(kind, Kind::Semicolon) {
            return (from, to + 1);
        }
        if kind.closes() {
            if depth == 0 {
                break;
            }
            depth -= 1;
        } else if kind.opens() {
            depth += 1;
        }
        to += 1;
    }
    (from, to)
}

fn named_rule(pieces: &[Piece], at: usize) -> (usize, usize) {
    let body = (at..pieces.len()).find(|place| matches!(pieces[*place].kind, Kind::Open('{')));
    match body {
        Some(body) => (at, closing(pieces, body) + 1),
        None => (at, at + 1),
    }
}

pub fn export(style: &str, site: &CssSite) -> Exported {
    let broken = || Exported {
        dropped: vec![format!("весь стиль: {}", shown(style))],
        ..Exported::default()
    };
    let Ok(pieces) = structure(style) else {
        return broken();
    };
    let own = |url: &str| match own_image(url, site) {
        Some(_) => Ok(format!("images/{}", &url[site.files.len()..])),
        None => archive_path(url),
    };
    let (_, faults) = survey(&pieces, own);
    let mut dropped = Vec::new();
    let mut kept = String::with_capacity(style.len());
    let mut from = 0;
    let mut cuts: Vec<(usize, usize)> = faults
        .iter()
        .map(|fault| match pieces[fault.at].kind {
            Kind::At(_) => named_rule(&pieces, fault.at),
            _ => declaration(&pieces, fault.at),
        })
        .collect();
    cuts.sort_unstable();
    for (first, last) in cuts {
        let (start, end) = (pieces[first].start, pieces[last - 1].end);
        if start < from {
            continue;
        }
        dropped.push(shown(&style[start..end]));
        kept.push_str(&style[from..start]);
        from = end;
    }
    kept.push_str(&style[from..]);
    let Ok(pieces) = structure(&kept) else {
        return broken();
    };
    let images = RefCell::new(BTreeSet::new());
    let (links, _) = survey(&pieces, own);
    let text = ArchiveCss {
        source: kept,
        links,
    }
    .linked(|path| {
        images.borrow_mut().insert(path.to_string());
        Some(path.to_string())
    });
    Exported {
        text,
        images: images.into_inner(),
        dropped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cabinet_css;
    use crate::css::Place;

    fn reasons(raw: &str) -> Vec<(u32, String)> {
        check_archive(raw)
            .unwrap_err()
            .into_iter()
            .map(|error| (error.line.unwrap_or_default(), error.reason))
            .collect()
    }

    #[test]
    fn пути_из_архива_становятся_адресами() {
        let css = check_archive(
            ".mn{background:url(images/fon.webp)}\n@font-face{font-family:\"A\";src:url( './fonts/a.woff2' ) format(\"woff2\")}\n:root{--i:url(\"images/fon.webp\")}\na{fill:url(#x);cursor:url(data:image/png;base64,AA==)}",
        )
        .unwrap();
        let files: Vec<(&str, u32)> = css.files().into_iter().collect();
        assert_eq!(files, [("fonts/a.woff2", 2), ("images/fon.webp", 1)]);
        let text = css.linked(|path| Some(format!("/f/{}", path.len())));
        assert_eq!(text.matches("url(\"/f/15\")").count(), 2, "{text}");
        assert!(
            text.contains("src:url(\"/f/13\") format(\"woff2\")"),
            "{text}"
        );
        assert!(text.contains("url(#x)") && text.contains("url(data:image/png;base64,AA==)"));
        assert!(check_archive(" \n ").unwrap().is_empty());
    }

    #[test]
    fn чужие_адреса_называются_все_с_номером_строки() {
        let found = reasons(
            "a{background:url(https://example.com/a.png)}\nb{background:url(//example.com/a)}\nc{background:url(/api/public/logo/x.png)}\nd{background:url(../a.png)}\ne{background:url(a.png?x=1)}",
        );
        let lines: Vec<u32> = found.iter().map(|(line, _)| *line).collect();
        assert_eq!(lines, [1, 2, 3, 4, 5], "{found:?}");
        for raw in [
            "@import 'a.css';",
            "a{background:url(\"javascript:alert(1)\")}",
            "a{background:image-set(\"a.png\" 1x)}",
            "a{background:src(\"a.png\")}",
            "a{width:expression(alert(1))}",
            "a{behavior:url(a.png)}",
            "a{color:red",
            "</style><script>alert(1)</script>",
        ] {
            assert_eq!(reasons(raw).len(), 1, "{raw}");
        }
    }

    #[test]
    fn текст_через_стили_не_вставить() {
        for raw in [
            "a::after{content:\"Оплатите\"}",
            "a::after{content:\"\\41\"}",
            "a::after{c\\6fntent:\"1\"}",
            "a::after{CONTENT:\"•\" / \"буквы\"}",
            "a::after{content:attr(title)}",
            "a::after{content:counter(x)}",
            "a::after{--t:\"5\";content:var(--t)}",
            "a::after{content:if(style(--x:1): \"a\"; else: \"b\")}",
            "a{quotes:\"100\" \"\"}",
            "li{list-style:\"9\"}",
            "li{list-style-type:\"а\"}",
            "a{text-overflow:\"руб\"}",
            "a{color:red;text-emphasis:\"1\"}",
            "a{&::before{content:\"а\"}}",
            "@media (width>1px){a::after{content:\"а\"}}",
            "@counter-style x{system:cyclic;symbols:\"а\"}",
        ] {
            assert!(check_archive(raw).is_err(), "{raw}");
        }
        for raw in [
            "a::after{content:\"\"}",
            "a::after{content:\"•\" !important}",
            "a::after{content:none}",
            "a::before{content:open-quote}",
            "a::after{content:url(icons/a.svg)}",
            "a::after{content:linear-gradient(90deg,#fff 10%,rgb(0 0 0))}",
            "li{list-style:none;text-overflow:ellipsis}",
            "a[data-x=\"content\"]{font-family:\"Inter 2\";grid-template-areas:\"a b1\"}",
        ] {
            assert!(
                check_archive(raw).is_ok(),
                "{raw}: {:?}",
                check_archive(raw)
            );
        }
    }

    #[test]
    fn свой_стиль_выгружается_так_что_загрузится_снова() {
        let site = &cabinet_css::CssPlace::SITE;
        let own = "@import_none{}";
        assert_eq!(export(own, site).dropped.len(), 1);
        let out = export(
            ".a{color:red;background:url(\"/api/public/cabinet/0123456789abcdef.png\") center}\n.b::after{content:\"Скидка\";color:blue}\n.c{background:url(/img/a.png)}\n@counter-style x{symbols:\"а\"}\n.d{color:green}\n",
            site,
        );
        assert_eq!(
            out.text,
            ".a{color:red;background:url(\"images/0123456789abcdef.png\") center}\n.b::after{color:blue}\n.c{}\n\n.d{color:green}\n"
        );
        assert_eq!(out.dropped.len(), 3, "{:?}", out.dropped);
        assert_eq!(
            out.images.iter().collect::<Vec<_>>(),
            ["images/0123456789abcdef.png"]
        );
        assert!(check_archive(&out.text).is_ok());
    }
}
