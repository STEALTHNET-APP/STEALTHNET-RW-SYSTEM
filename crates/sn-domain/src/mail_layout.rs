use crate::bot_content::escape;
use crate::client::Locale;
use crate::image::ImageKind;
use crate::mail_letters::{self, Values};
use crate::settings::{ClientDesign, CoreSettings};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

pub const CODE_OPEN: char = '\u{e000}';
pub const CODE_CLOSE: char = '\u{e001}';

const SANS: &str = "-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif";
const SERIF: &str = "Georgia,'Times New Roman',Times,serif";
const MONO: &str = "ui-monospace,SFMono-Regular,Menlo,Consolas,monospace";
const PREHEADER_MAX: usize = 140;
const WIDTH: u32 = 600;
const INSET: u32 = 536;

const INK: Rgb = Rgb(0x15, 0x1a, 0x22);
const SOFT: Rgb = Rgb(0x3e, 0x46, 0x52);
const MUTED: Rgb = Rgb(0x6b, 0x73, 0x80);
const LINE: Rgb = Rgb(0xe5, 0xe8, 0xed);
const QUOTE: Rgb = Rgb(0xd0, 0xd5, 0xdd);
const CARD: Rgb = Rgb(0xff, 0xff, 0xff);
const GRAY: Rgb = Rgb(0xf2, 0xf4, 0xf7);
const WHITE: Rgb = Rgb(0xff, 0xff, 0xff);
const BLACK: Rgb = Rgb(0x00, 0x00, 0x00);
const ACCENT: Rgb = Rgb(0xff, 0x4d, 0x79);
const AMBER: Rgb = Rgb(0xff, 0xb5, 0x47);
const MONO_LINK: Rgb = Rgb(0x2b, 0x5b, 0xf0);
const DARK_INK: Rgb = Rgb(0x10, 0x11, 0x14);
const MARK: Rgb = Rgb(0x0b, 0x0b, 0x0c);

const NIGHT_PAGE: Rgb = Rgb(0x0f, 0x11, 0x14);
const NIGHT_CARD: Rgb = Rgb(0x18, 0x1b, 0x21);
const NIGHT_INK: Rgb = Rgb(0xe9, 0xec, 0xf1);
const NIGHT_SOFT: Rgb = Rgb(0xc3, 0xc9, 0xd2);
const NIGHT_MUTED: Rgb = Rgb(0x8d, 0x96, 0xa3);
const NIGHT_LINE: Rgb = Rgb(0x2a, 0x2f, 0x37);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub(crate) fn parse(raw: &str) -> Option<Rgb> {
        let raw = raw.trim();
        let digits = raw.strip_prefix('#').unwrap_or(raw);
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let full: String = match digits.len() {
            3 => digits.chars().flat_map(|c| [c, c]).collect(),
            6 => digits.to_string(),
            _ => return None,
        };
        let part = |at: usize| u8::from_str_radix(&full[at..at + 2], 16).ok();
        Some(Rgb(part(0)?, part(2)?, part(4)?))
    }

    pub(crate) fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }

    pub(crate) fn luminance(self) -> f64 {
        let channel = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(self.0) + 0.7152 * channel(self.1) + 0.0722 * channel(self.2)
    }

    pub(crate) fn mix(self, other: Rgb, share: f64) -> Rgb {
        let blend = |a: u8, b: u8| {
            (f64::from(a) + (f64::from(b) - f64::from(a)) * share)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Rgb(
            blend(self.0, other.0),
            blend(self.1, other.1),
            blend(self.2, other.2),
        )
    }
}

fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (a.luminance(), b.luminance());
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn ink_on(fill: Rgb) -> Rgb {
    if contrast(DARK_INK, fill) >= contrast(WHITE, fill) {
        DARK_INK
    } else {
        WHITE
    }
}

fn readable_on(color: Rgb, against: Rgb) -> Rgb {
    let toward = if contrast(WHITE, against) > contrast(BLACK, against) {
        WHITE
    } else {
        BLACK
    };
    (0..=10)
        .map(|step| color.mix(toward, f64::from(step) / 10.0))
        .find(|c| contrast(*c, against) >= 4.5)
        .unwrap_or(toward)
}

pub fn normalize_color(raw: &str) -> Option<String> {
    Rgb::parse(raw).map(Rgb::hex)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Header {
    #[default]
    LogoName,
    Logo,
    None,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonColor {
    #[default]
    Brand,
    Custom,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backdrop {
    #[default]
    Gray,
    White,
    Custom,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corners {
    #[default]
    Round,
    Square,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Font {
    #[default]
    Sans,
    Serif,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailLayout {
    #[serde(default)]
    pub header: Header,
    #[serde(default)]
    pub button: ButtonColor,
    #[serde(default)]
    pub button_color: Option<String>,
    #[serde(default)]
    pub backdrop: Backdrop,
    #[serde(default)]
    pub backdrop_color: Option<String>,
    #[serde(default)]
    pub corners: Corners,
    #[serde(default)]
    pub font: Font,
}

fn color_field(raw: Option<&str>, problem: &'static str) -> Result<Option<String>, &'static str> {
    match raw.map(str::trim).filter(|r| !r.is_empty()) {
        None => Ok(None),
        Some(raw) => normalize_color(raw).map(Some).ok_or(problem),
    }
}

impl MailLayout {
    pub fn cleaned(&self) -> Result<MailLayout, &'static str> {
        let button_color = color_field(
            self.button_color.as_deref(),
            "Цвет кнопок записан неверно: нужен вид #RRGGBB",
        )?;
        if self.button == ButtonColor::Custom && button_color.is_none() {
            return Err("Цвет кнопок: укажите цвет в виде #RRGGBB");
        }
        let backdrop_color = color_field(
            self.backdrop_color.as_deref(),
            "Фон вокруг письма записан неверно: нужен вид #RRGGBB",
        )?;
        if self.backdrop == Backdrop::Custom && backdrop_color.is_none() {
            return Err("Фон вокруг письма: укажите цвет в виде #RRGGBB");
        }
        Ok(MailLayout {
            button_color,
            backdrop_color,
            ..self.clone()
        })
    }

    fn custom_button(&self) -> Option<Rgb> {
        (self.button == ButtonColor::Custom)
            .then(|| self.button_color.as_deref().and_then(Rgb::parse))
            .flatten()
    }

    fn page(&self) -> Rgb {
        match self.backdrop {
            Backdrop::Gray => GRAY,
            Backdrop::White => WHITE,
            Backdrop::Custom => self
                .backdrop_color
                .as_deref()
                .and_then(Rgb::parse)
                .unwrap_or(GRAY),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailSigns {
    #[serde(default)]
    pub ru: Option<String>,
    #[serde(default)]
    pub en: Option<String>,
}

impl MailSigns {
    pub fn get(&self, locale: Locale) -> Option<&str> {
        match locale {
            Locale::Ru => self.ru.as_deref(),
            Locale::En => self.en.as_deref(),
        }
        .filter(|s| !s.trim().is_empty())
    }

    pub fn set(&mut self, locale: Locale, value: Option<String>) {
        let value = value.filter(|s| !s.trim().is_empty());
        match locale {
            Locale::Ru => self.ru = value,
            Locale::En => self.en = value,
        }
    }
}

pub fn mailable(kind: ImageKind) -> bool {
    matches!(kind, ImageKind::Png | ImageKind::Jpeg)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Logo {
    pub url: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub brand: String,
    pub site: Option<String>,
    pub logo: Option<Logo>,
    pub support: Option<String>,
    pub design: ClientDesign,
    pub layout: MailLayout,
    pub signs: MailSigns,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page<'a> {
    pub subject: &'a str,
    pub body: &'a str,
    pub image: Option<&'a str>,
    pub buttons: &'a [(String, String)],
    pub unsubscribe: Option<&'a str>,
}

struct Palette {
    font: &'static str,
    page: Rgb,
    note: Rgb,
    fill: Rgb,
    fill_ink: Rgb,
    mono: bool,
    link: Rgb,
    night_link: Rgb,
    radius: u32,
    inner: u32,
}

pub fn site_of(public_url: Option<&str>) -> Option<String> {
    public_url
        .map(|u| u.trim().trim_end_matches('/').to_string())
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
}

impl Look {
    pub fn of(settings: &CoreSettings) -> Look {
        let site = site_of(settings.public_url.as_deref());
        let logo = match (&site, &settings.logo) {
            (Some(site), Some(meta)) if mailable(meta.kind) => {
                settings.logo_url().map(|path| Logo {
                    url: format!("{site}{path}"),
                    width: meta.width,
                    height: meta.height,
                })
            }
            _ => None,
        };
        Look {
            brand: settings.brand_name.clone(),
            site,
            logo,
            support: settings.support_link().map(str::to_string),
            design: settings.appearance.client,
            layout: settings.mail_layout.clone(),
            signs: settings.mail_signs.clone(),
        }
    }

    pub fn plain(brand: &str, site: Option<&str>) -> Look {
        Look {
            brand: brand.to_string(),
            site: site_of(site),
            logo: None,
            support: None,
            design: ClientDesign::default(),
            layout: MailLayout::default(),
            signs: MailSigns::default(),
        }
    }

    pub fn sign_values(&self) -> Values {
        Values::new()
            .with("brand", self.brand.clone())
            .maybe("support", self.support.clone())
            .maybe("site", self.site.clone())
    }

    pub fn sign(&self, locale: Locale) -> String {
        mail_letters::first_html(
            self.signs
                .get(locale)
                .into_iter()
                .chain([mail_letters::sign_default(locale)]),
            &self.sign_values(),
        )
        .unwrap_or_default()
    }

    pub fn button_fill(&self) -> (String, String) {
        let palette = self.palette();
        (palette.fill.hex(), palette.fill_ink.hex())
    }

    fn palette(&self) -> Palette {
        let (fill, mono) = match self.layout.custom_button() {
            Some(color) => (color, false),
            None => match self.design {
                ClientDesign::Accent => (ACCENT, false),
                ClientDesign::Mono => (INK, true),
                ClientDesign::Amber => (AMBER, false),
            },
        };
        let tone = if mono { MONO_LINK } else { fill };
        let page = self.layout.page();
        let (radius, inner) = match self.layout.corners {
            Corners::Round => (16, 10),
            Corners::Square => (0, 0),
        };
        Palette {
            font: match self.layout.font {
                Font::Sans => SANS,
                Font::Serif => SERIF,
            },
            page,
            note: readable_on(MUTED, page),
            fill,
            fill_ink: ink_on(fill),
            mono,
            link: readable_on(tone, CARD),
            night_link: readable_on(tone, NIGHT_CARD),
            radius,
            inner,
        }
    }

    pub fn html(&self, locale: Locale, page: &Page<'_>) -> String {
        let palette = self.palette();
        let body = markup(page.body, &palette);
        let sign = markup(&self.sign(locale), &palette);
        let mut out = String::with_capacity(body.len() + sign.len() + 8192);
        let _ = write!(
            out,
            "<!doctype html><html lang=\"{lang}\"><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
             <meta name=\"x-apple-disable-message-reformatting\">\
             <meta name=\"format-detection\" content=\"telephone=no,date=no,address=no,email=no,url=no\">\
             <meta name=\"color-scheme\" content=\"light dark\">\
             <meta name=\"supported-color-schemes\" content=\"light dark\">\
             <title>{title}</title><style>{css}</style></head>\
             <body class=\"sn-page\" style=\"margin:0;padding:0;background:{page};-webkit-text-size-adjust:100%;\">",
            lang = locale.as_str(),
            title = escape(page.subject),
            css = styles(&palette),
            page = palette.page.hex(),
        );
        out.push_str(&preheader(&plain_body(page.body)));
        let _ = write!(
            out,
            "<table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" border=\"0\" class=\"sn-page\" bgcolor=\"{page}\" style=\"background:{page};\">\
             <tr><td align=\"center\" class=\"sn-outer\" style=\"padding:28px 12px;\">\
             <!--[if mso]><table role=\"presentation\" width=\"{WIDTH}\" align=\"center\" cellpadding=\"0\" cellspacing=\"0\" border=\"0\"><tr><td><![endif]-->\
             <table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" border=\"0\" class=\"sn-card\" bgcolor=\"{card}\" \
             style=\"max-width:{WIDTH}px;background:{card};border-radius:{radius}px;font-family:{font};color:{ink};\">",
            page = palette.page.hex(),
            card = CARD.hex(),
            radius = palette.radius,
            font = palette.font,
            ink = INK.hex(),
        );
        let mut first = true;
        if let Some(header) = self.header(&palette) {
            let _ = write!(
                out,
                "<tr><td class=\"sn-x\" style=\"padding:28px 32px 0;\">{header}</td></tr>"
            );
            first = false;
        }
        if let Some(image) = page.image {
            let _ = write!(
                out,
                "<tr><td class=\"sn-x\" style=\"padding:{top} 32px 0;\">\
                 <img src=\"{src}\" width=\"{INSET}\" alt=\"{alt}\" \
                 style=\"display:block;width:100%;max-width:{INSET}px;height:auto;border:0;border-radius:{inner}px;\"></td></tr>",
                top = if first { "32px" } else { "22px" },
                src = escape(image),
                alt = escape(page.subject),
                inner = palette.inner,
            );
            first = false;
        }
        let _ = write!(
            out,
            "<tr><td class=\"sn-ink sn-x\" style=\"padding:{top} 32px 0;font-family:{font};font-size:16px;line-height:1.6;color:{ink};\">{body}</td></tr>",
            top = if first { "30px" } else { "22px" },
            font = palette.font,
            ink = INK.hex(),
        );
        if !page.buttons.is_empty() {
            out.push_str("<tr><td class=\"sn-x\" style=\"padding:16px 32px 0;\">");
            for (label, href) in page.buttons {
                out.push_str(&button(label, href, &palette));
            }
            out.push_str("</td></tr>");
        }
        if sign.trim().is_empty() {
            out.push_str(
                "<tr><td style=\"padding:0 0 30px;font-size:0;line-height:0;\">&nbsp;</td></tr>",
            );
        } else {
            let _ = write!(
                out,
                "<tr><td class=\"sn-x\" style=\"padding:28px 32px 30px;\">\
                 <div class=\"sn-soft sn-line\" style=\"padding-top:18px;border-top:1px solid {line};font-family:{font};font-size:14px;line-height:1.55;color:{soft};\">{sign}</div>\
                 </td></tr>",
                line = LINE.hex(),
                font = palette.font,
                soft = SOFT.hex(),
            );
        }
        let _ = write!(
            out,
            "</table>\
             <table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" border=\"0\" style=\"max-width:{WIDTH}px;\">\
             <tr><td class=\"sn-note sn-x\" style=\"padding:18px 32px 4px;font-family:{font};font-size:12px;line-height:1.55;color:{note};text-align:center;\">{text}</td></tr>\
             </table>\
             <!--[if mso]></td></tr></table><![endif]-->\
             </td></tr></table></body></html>",
            font = palette.font,
            note = palette.note.hex(),
            text = self.note_html(locale, page.unsubscribe, &palette),
        );
        out
    }

    pub fn text(&self, locale: Locale, page: &Page<'_>) -> String {
        let mut out = plain_body(page.body);
        if !page.buttons.is_empty() {
            out.push('\n');
            for (label, href) in page.buttons {
                let _ = write!(out, "\n{label}: {href}");
            }
        }
        let sign = body_text(&self.sign(locale)).trim().to_string();
        if !sign.is_empty() {
            let _ = write!(out, "\n\n{sign}");
        }
        out.push_str("\n\n—\n");
        match page.unsubscribe {
            Some(url) => {
                let (reason, link) = unsubscribe_words(locale);
                let _ = writeln!(out, "{reason} {}.\n{link}: {url}", self.brand);
            }
            None => {
                let _ = writeln!(out, "{} {}.", account_words(locale), self.brand);
            }
        }
        out
    }

    fn header(&self, palette: &Palette) -> Option<String> {
        let (height, room) = match self.layout.header {
            Header::None => return None,
            Header::LogoName => (32, 160),
            Header::Logo => (40, 220),
        };
        let mark = match &self.logo {
            Some(logo) => {
                let width = if logo.width == 0 || logo.height == 0 {
                    height
                } else {
                    (logo.width * height)
                        .div_ceil(logo.height)
                        .clamp(height / 2, room)
                };
                let squarish = width.abs_diff(height) * 5 <= height;
                let radius = if squarish && palette.inner > 0 {
                    height / 4
                } else {
                    0
                };
                format!(
                    "<img src=\"{src}\" width=\"{width}\" height=\"{height}\" alt=\"{alt}\" \
                     style=\"display:block;width:{width}px;height:{height}px;border:0;border-radius:{radius}px;\">",
                    src = escape(&logo.url),
                    alt = escape(&self.brand),
                )
            }
            None => format!(
                "<table role=\"presentation\" cellpadding=\"0\" cellspacing=\"0\" border=\"0\"><tr>\
                 <td width=\"{height}\" height=\"{height}\" align=\"center\" valign=\"middle\" bgcolor=\"{mark}\" \
                 style=\"width:{height}px;height:{height}px;border-radius:{radius}px;background:{mark};color:#ffffff;\
                 font-family:{font};font-size:{size}px;font-weight:800;line-height:{height}px;text-align:center;\">{letter}</td>\
                 </tr></table>",
                radius = if palette.inner > 0 { height / 4 } else { 0 },
                mark = MARK.hex(),
                font = palette.font,
                size = height / 2 + 1,
                letter = escape(
                    &self
                        .brand
                        .chars()
                        .next()
                        .map(|c| c.to_uppercase().collect::<String>())
                        .unwrap_or_default()
                ),
            ),
        };
        let cells = match self.layout.header {
            Header::Logo => format!("<td>{mark}</td>"),
            _ => format!(
                "<td style=\"line-height:0;\">{mark}</td>\
                 <td class=\"sn-ink\" style=\"padding-left:12px;font-family:{font};font-size:16px;font-weight:700;letter-spacing:0.02em;color:{ink};\">{brand}</td>",
                font = palette.font,
                ink = INK.hex(),
                brand = escape(&self.brand),
            ),
        };
        Some(format!(
            "<table role=\"presentation\" cellpadding=\"0\" cellspacing=\"0\" border=\"0\"><tr>{cells}</tr></table>"
        ))
    }

    fn note_html(&self, locale: Locale, unsubscribe: Option<&str>, palette: &Palette) -> String {
        match unsubscribe {
            Some(url) => {
                let (reason, link) = unsubscribe_words(locale);
                format!(
                    "{reason} {brand}. <a href=\"{url}\" class=\"sn-note\" style=\"color:{note};text-decoration:underline;white-space:nowrap;\">{link}</a>",
                    brand = escape(&self.brand),
                    url = escape(url),
                    note = palette.note.hex(),
                )
            }
            None => format!("{} {}.", account_words(locale), escape(&self.brand)),
        }
    }
}

fn unsubscribe_words(locale: Locale) -> (&'static str, &'static str) {
    match locale {
        Locale::Ru => (
            "Это письмо пришло, потому что у вас есть аккаунт в",
            "Отписаться от рассылок",
        ),
        Locale::En => (
            "You're getting this email because you have an account at",
            "Unsubscribe",
        ),
    }
}

fn account_words(locale: Locale) -> &'static str {
    match locale {
        Locale::Ru => "Это письмо о вашем аккаунте в",
        Locale::En => "This email is about your account at",
    }
}

fn styles(palette: &Palette) -> String {
    format!(
        ":root{{color-scheme:light dark;supported-color-schemes:light dark;}}\
         a[x-apple-data-detectors]{{color:inherit !important;text-decoration:none !important;}}\
         @media (prefers-color-scheme: dark){{\
         .sn-page{{background:{page} !important;}}\
         .sn-card{{background:{card} !important;}}\
         .sn-ink{{color:{ink} !important;}}\
         .sn-soft{{color:{soft} !important;}}\
         .sn-note,.sn-note a{{color:{muted} !important;}}\
         .sn-line{{border-color:{line} !important;}}\
         .sn-link{{color:{link} !important;}}\
         .sn-mono{{background:{ink} !important;}}\
         .sn-mono a{{color:{dark} !important;}}\
         }}\
         [data-ogsc] .sn-ink{{color:{ink} !important;}}\
         [data-ogsc] .sn-soft{{color:{soft} !important;}}\
         [data-ogsc] .sn-note,[data-ogsc] .sn-note a{{color:{muted} !important;}}\
         [data-ogsc] .sn-link{{color:{link} !important;}}\
         [data-ogsb] .sn-page{{background:{page} !important;}}\
         [data-ogsb] .sn-card{{background:{card} !important;}}\
         @media (max-width:620px){{\
         .sn-x{{padding-left:20px !important;padding-right:20px !important;}}\
         .sn-outer{{padding:12px 8px !important;}}\
         }}",
        page = NIGHT_PAGE.hex(),
        card = NIGHT_CARD.hex(),
        ink = NIGHT_INK.hex(),
        soft = NIGHT_SOFT.hex(),
        muted = NIGHT_MUTED.hex(),
        line = NIGHT_LINE.hex(),
        link = palette.night_link.hex(),
        dark = INK.hex(),
    )
}

fn preheader(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return String::new();
    }
    let mut cut: String = line.chars().take(PREHEADER_MAX).collect();
    if cut.chars().count() < line.chars().count() {
        cut = format!("{}…", cut.trim_end());
    }
    format!(
        "<div style=\"display:none;max-height:0;max-width:0;overflow:hidden;opacity:0;mso-hide:all;font-size:1px;line-height:1px;\">{}{}</div>",
        escape(&cut),
        "&#847;&zwnj;&nbsp;".repeat(40)
    )
}

fn button(label: &str, href: &str, palette: &Palette) -> String {
    format!(
        "<table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" border=\"0\" style=\"margin:10px 0 0;\"><tr>\
         <td align=\"center\" bgcolor=\"{fill}\"{class} style=\"background:{fill};border-radius:{radius}px;mso-padding-alt:14px 18px;\">\
         <a href=\"{href}\" target=\"_blank\" style=\"display:block;padding:14px 18px;color:{ink};text-decoration:none;font-family:{font};font-weight:600;font-size:16px;line-height:20px;\">{label}</a>\
         </td></tr></table>",
        fill = palette.fill.hex(),
        class = if palette.mono {
            " class=\"sn-mono\""
        } else {
            ""
        },
        radius = palette.inner,
        href = escape(href),
        ink = palette.fill_ink.hex(),
        font = palette.font,
        label = escape(label),
    )
}

fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let end = tail.find(';').filter(|e| *e <= 10);
        let entity = end.map(|e| &tail[1..e]);
        let decoded = match entity {
            Some("amp") => Some('&'),
            Some("lt") => Some('<'),
            Some("gt") => Some('>'),
            Some("quot") => Some('"'),
            Some(name) if name.starts_with("#x") || name.starts_with("#X") => {
                u32::from_str_radix(&name[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            Some(name) if name.starts_with('#') => {
                name[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        match (decoded, end) {
            (Some(ch), Some(e)) => {
                out.push(ch);
                rest = &tail[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!("{name}=\""))?;
    let value = &tag[at + name.len() + 2..];
    value.find('"').map(|end| &value[..end])
}

fn tag_name(tag: &str) -> String {
    tag.trim_start_matches('<')
        .trim_start_matches('/')
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect::<String>()
        .to_ascii_lowercase()
}

fn markup(telegram: &str, palette: &Palette) -> String {
    let mut out = String::with_capacity(telegram.len() + 64);
    let mut pre = 0usize;
    let mut rest = telegram;
    loop {
        let next = rest.find(['<', '\n']);
        let Some(at) = next else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if let Some(after) = tail.strip_prefix('\n') {
            out.push_str(if pre > 0 { "\n" } else { "<br>" });
            rest = after;
            continue;
        }
        let Some(close) = tail.find('>') else {
            out.push_str("&lt;");
            rest = &tail[1..];
            continue;
        };
        let tag = &tail[..=close];
        let closing = tag.starts_with("</");
        let name = tag_name(tag);
        let mapped = match (name.as_str(), closing) {
            ("tg-emoji", _) => String::new(),
            ("tg-spoiler" | "span", false) => "<span>".into(),
            ("tg-spoiler" | "span", true) => "</span>".into(),
            ("a", false) => format!(
                "<a href=\"{}\" class=\"sn-link\" style=\"color:{};text-decoration:underline;\">",
                attribute(tag, "href").unwrap_or("#"),
                palette.link.hex()
            ),
            ("code", false) => {
                format!("<code style=\"font-family:{MONO};font-size:14px;\">")
            }
            ("pre", false) => {
                pre += 1;
                format!(
                    "<pre style=\"margin:8px 0;white-space:pre-wrap;font-family:{MONO};font-size:14px;\">"
                )
            }
            ("pre", true) => {
                pre = pre.saturating_sub(1);
                "</pre>".into()
            }
            ("blockquote", false) => format!(
                "<blockquote class=\"sn-soft sn-line\" style=\"margin:8px 0;padding:0 0 0 12px;border-left:3px solid {};color:{};\">",
                QUOTE.hex(),
                SOFT.hex()
            ),
            (other, true) => format!("</{other}>"),
            (other, false) => format!("<{other}>"),
        };
        out.push_str(&mapped);
        rest = &tail[close + 1..];
    }
    if out.contains(CODE_OPEN) {
        out = out
            .replace(
                CODE_OPEN,
                &format!(
                    "<span class=\"sn-ink\" style=\"display:inline-block;margin:4px 0;font-family:{MONO};font-size:30px;font-weight:700;letter-spacing:0.08em;line-height:1.3;color:{};\">",
                    INK.hex()
                ),
            )
            .replace(CODE_CLOSE, "</span>");
    }
    out
}

pub fn body_text(telegram: &str) -> String {
    let mut out = String::with_capacity(telegram.len());
    let mut links: Vec<Option<String>> = Vec::new();
    let mut rest = telegram;
    while let Some(at) = rest.find('<') {
        out.push_str(&decode(&rest[..at]));
        let tail = &rest[at..];
        let Some(close) = tail.find('>') else {
            out.push_str(&decode(tail));
            rest = "";
            break;
        };
        let tag = &tail[..=close];
        let name = tag_name(tag);
        if name == "a" {
            if tag.starts_with("</") {
                if let Some(Some(href)) = links.pop()
                    && !out.ends_with(&href)
                {
                    let _ = write!(out, " ({href})");
                }
            } else {
                links.push(attribute(tag, "href").map(decode));
            }
        }
        rest = &tail[close + 1..];
    }
    out.push_str(&decode(rest));
    out
}

fn plain_body(telegram: &str) -> String {
    body_text(telegram)
        .replace([CODE_OPEN, CODE_CLOSE], "")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests;
