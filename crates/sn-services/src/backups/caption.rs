use super::format::{Counts, RunKind};
use chrono::{DateTime, FixedOffset, Utc};
use serde::Serialize;
use sn_domain::bot_content;
use std::collections::BTreeMap;

pub const DEFAULT: &str =
    "<b>Резервная копия {brand}</b>\n{date} · {kind} · {size}\n{counts}\n{encryption}";
pub const MAX: usize = 800;
const SOURCE_MAX: usize = 4000;
const UNKNOWN: &str = "нет данных";

pub const VARS: [&str; 17] = [
    "brand",
    "date",
    "kind",
    "size",
    "counts",
    "clients",
    "subscriptions",
    "payments",
    "panel_version",
    "remnawave_version",
    "postgres",
    "disk",
    "disk_used",
    "disk_total",
    "disk_percent",
    "sha256",
    "encryption",
];

pub type Values = Vec<(&'static str, String)>;

#[derive(Debug, Clone, Serialize)]
pub struct CaptionView {
    pub text: Option<String>,
    pub default: &'static str,
    pub max: usize,
    pub samples: BTreeMap<&'static str, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Disk {
    pub free: u64,
    pub total: u64,
}

impl Disk {
    fn used(self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    fn percent(self) -> u64 {
        let total = u128::from(self.total.max(1));
        let percent = (u128::from(self.used()) * 100 + total / 2) / total;
        u64::try_from(percent).unwrap_or(100)
    }
}

pub struct Facts {
    pub brand: String,
    pub created_at: DateTime<Utc>,
    pub kind: RunKind,
    pub size: u64,
    pub counts: Counts,
    pub panel_version: String,
    pub remnawave_version: Option<String>,
    pub postgres: Option<String>,
    pub disk: Option<Disk>,
    pub sha256: Option<String>,
    pub encryption: &'static str,
}

pub fn encryption(key_included: bool, sealed: bool) -> &'static str {
    if key_included {
        "Зашифрована паролем копий, ключ шифрования секретов внутри."
    } else if sealed {
        "Зашифрована паролем копий."
    } else {
        "Без пароля: ключей платёжек в копии нет."
    }
}

pub fn values(facts: &Facts, offset: FixedOffset) -> Values {
    let local = facts.created_at.with_timezone(&offset);
    let known = |value: &Option<String>| value.clone().unwrap_or_else(|| UNKNOWN.into());
    let disk = |shown: fn(Disk) -> String| facts.disk.map_or_else(|| UNKNOWN.into(), shown);
    vec![
        ("brand", facts.brand.clone()),
        (
            "date",
            format!(
                "{} {}",
                local.format("%d.%m.%Y %H:%M"),
                super::utc_label(offset)
            ),
        ),
        ("kind", super::kind_title(facts.kind).into()),
        ("size", super::size_text(facts.size)),
        ("counts", super::counts_line(&facts.counts)),
        (
            "clients",
            sn_domain::format::group_digits(facts.counts.clients),
        ),
        (
            "subscriptions",
            sn_domain::format::group_digits(facts.counts.subscriptions),
        ),
        (
            "payments",
            sn_domain::format::group_digits(facts.counts.payments),
        ),
        ("panel_version", facts.panel_version.clone()),
        ("remnawave_version", known(&facts.remnawave_version)),
        ("postgres", known(&facts.postgres)),
        (
            "disk",
            disk(|disk| {
                format!(
                    "свободно {} из {}",
                    super::size_text(disk.free),
                    super::size_text(disk.total)
                )
            }),
        ),
        ("disk_used", disk(|disk| super::size_text(disk.used()))),
        ("disk_total", disk(|disk| super::size_text(disk.total))),
        ("disk_percent", disk(|disk| format!("{}%", disk.percent()))),
        ("sha256", known(&facts.sha256)),
        ("encryption", facts.encryption.into()),
    ]
}

fn widest(brand: &str, panel_version: &str) -> Values {
    let wide = |n: usize| "8".repeat(n);
    vec![
        ("brand", brand.to_string()),
        ("date", "31.12.2099 23:59 UTC−12:45".into()),
        ("kind", super::kind_title(RunKind::BeforeRestore).into()),
        ("size", "1023,99 ГБ".into()),
        (
            "counts",
            "99 999 999 клиентов, 99 999 999 подписок, 99 999 999 оплат".into(),
        ),
        ("clients", "99 999 999".into()),
        ("subscriptions", "99 999 999".into()),
        ("payments", "99 999 999".into()),
        ("panel_version", format!("{panel_version}{}", wide(8))),
        ("remnawave_version", wide(20)),
        ("postgres", wide(20)),
        ("disk", "свободно 1023,99 ГБ из 1023,99 ГБ".into()),
        ("disk_used", "1023,99 ГБ".into()),
        ("disk_total", "1023,99 ГБ".into()),
        ("disk_percent", "нет данных".into()),
        ("sha256", wide(64)),
        ("encryption", encryption(true, true).into()),
    ]
}

pub fn fill(template: &str, values: &[(&'static str, String)]) -> String {
    let mut out = String::with_capacity(template.len() + 64);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let found = after.find('}').and_then(|end| {
            values
                .iter()
                .find(|(name, _)| *name == &after[..end])
                .map(|(_, value)| (end, value))
        });
        match found {
            Some((end, value)) => {
                out.push_str(&bot_content::escape(value));
                rest = &after[end + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn unknown_var(template: &str) -> Option<String> {
    bot_content::placeholders(template)
        .into_iter()
        .find(|name| !VARS.contains(&name.as_str()))
}

pub fn check(raw: &str, brand: &str, panel_version: &str) -> Result<Option<String>, String> {
    let raw = raw.replace("\r\n", "\n");
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.chars().count() > SOURCE_MAX {
        return Err(format!("Подпись длиннее {SOURCE_MAX} символов"));
    }
    if let Some(name) = unknown_var(raw) {
        return Err(format!(
            "Подстановки {{{name}}} нет, можно: {}",
            VARS.iter()
                .map(|v| format!("{{{v}}}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let clean = bot_content::normalize_static_markup(raw).map_err(|problem| {
        let message = problem.message();
        let mut chars = message.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => message,
        }
    })?;
    let filled = fill(&clean, &widest(brand, panel_version));
    if bot_content::markup_plain(&filled).trim().is_empty() {
        return Err("В подписи нет текста".into());
    }
    let length = bot_content::visible_len(&filled);
    if length > MAX {
        return Err(format!(
            "С длинными значениями подстановок подпись выйдет в {length} знаков, Telegram примет до {MAX}"
        ));
    }
    Ok((clean != DEFAULT).then_some(clean))
}

pub fn render(
    template: Option<&str>,
    values: &[(&'static str, String)],
    tail: Option<&str>,
) -> (String, bool) {
    let join = |body: String| match tail {
        Some(tail) => format!("{body}\n{tail}"),
        None => body,
    };
    if let Some(template) = template {
        if unknown_var(template).is_none()
            && let Ok(clean) = bot_content::normalize_static_markup(template)
        {
            let text = join(fill(&clean, values));
            if bot_content::visible_len(&text) <= bot_content::CAPTION_MAX {
                return (text, true);
            }
        }
        tracing::warn!("своя подпись к резервной копии не подошла, отправлена стандартная");
    }
    (join(fill(DEFAULT, values)), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1024 * 1024 * 1024;

    fn facts() -> Facts {
        Facts {
            brand: "Test VPN".into(),
            created_at: "2026-12-07T12:00:00Z".parse().unwrap(),
            kind: RunKind::Manual,
            size: 3 * 1024 * 1024 / 2,
            counts: Counts {
                clients: 1234,
                subscriptions: 2,
                active_subscriptions: Some(2),
                payments: 21,
            },
            panel_version: "0.1.540".into(),
            remnawave_version: Some("2.1.19".into()),
            postgres: Some("16.4".into()),
            disk: Some(Disk {
                free: 9_700 * GB / 1000,
                total: 18_700 * GB / 1000,
            }),
            sha256: Some("ab".repeat(32)),
            encryption: encryption(false, true),
        }
    }

    fn msk() -> FixedOffset {
        FixedOffset::east_opt(3 * 3600).unwrap()
    }

    #[test]
    fn по_умолчанию_подпись_как_раньше() {
        let values = values(&facts(), msk());
        let (text, custom) = render(None, &values, None);
        assert!(!custom);
        assert_eq!(
            text,
            "<b>Резервная копия Test VPN</b>\n07.12.2026 15:00 UTC+3 · вручную · 1,5 МБ\n1\u{a0}234 клиента, 2 подписки, 21 оплата\nЗашифрована паролем копий."
        );
        let (parted, _) = render(None, &values, Some("Часть 1 из 2."));
        assert_eq!(parted, format!("{text}\nЧасть 1 из 2."));
    }

    #[test]
    fn подстановки_заполняются_и_экранируются() {
        let mut facts = facts();
        facts.brand = "A&B <VPN>".into();
        facts.remnawave_version = None;
        let values = values(&facts, msk());
        let template = "<b>{brand}</b> #backup\nПанель {panel_version}, Remnawave {remnawave_version}, PostgreSQL {postgres}\n{clients} · {subscriptions} · {payments}\n{disk}\n<code>{sha256}</code>";
        let (text, custom) = render(Some(template), &values, None);
        assert!(custom);
        assert_eq!(
            text,
            format!(
                "<b>A&amp;B &lt;VPN&gt;</b> #backup\nПанель 0.1.540, Remnawave нет данных, PostgreSQL 16.4\n1\u{a0}234 · 2 · 21\nсвободно 9,70 ГБ из 18,70 ГБ\n<code>{}</code>",
                "ab".repeat(32)
            )
        );
        assert_eq!(
            fill("{name} {brand} {", &values),
            "{name} A&amp;B &lt;VPN&gt; {"
        );
    }

    #[test]
    fn занятое_место_размер_диска_и_процент_отдельно() {
        let line = "Диск: {disk_used} из {disk_total} ({disk_percent})";
        let shown = |disk: Option<Disk>| {
            let facts = Facts { disk, ..facts() };
            fill(line, &values(&facts, msk()))
        };
        let disk = |free: u64, total: u64| Some(Disk { free, total });
        assert_eq!(
            check(line, "VPN", "0.1.540"),
            Ok(Some(line.into())),
            "подстановки известны"
        );
        assert_eq!(shown(facts().disk), "Диск: 9,00 ГБ из 18,70 ГБ (48%)");
        assert_eq!(shown(disk(0, 10 * GB)), "Диск: 10,00 ГБ из 10,00 ГБ (100%)");
        assert!(shown(disk(10 * GB, 10 * GB)).ends_with("(0%)"));
        assert!(shown(disk(20 * GB, 10 * GB)).ends_with("(0%)"));
        assert_eq!(shown(None), "Диск: нет данных из нет данных (нет данных)");
    }

    #[test]
    fn проверка_подписи() {
        assert_eq!(check("", "VPN", "0.1.540"), Ok(None));
        assert_eq!(check("  \n ", "VPN", "0.1.540"), Ok(None));
        assert_eq!(check(DEFAULT, "VPN", "0.1.540"), Ok(None));
        assert_eq!(
            check("\r\n<b>{brand}</b>\r\n{sha256}\n", "VPN", "0.1.540"),
            Ok(Some("<b>{brand}</b>\n{sha256}".into()))
        );
        assert_eq!(
            check("1 < 2 & {brand}", "VPN", "0.1.540"),
            Ok(Some("1 &lt; 2 &amp; {brand}".into()))
        );
        let unknown = check("{brand} {name}", "VPN", "0.1.540").unwrap_err();
        assert!(unknown.starts_with("Подстановки {name} нет, можно: {brand}, {date}"));
        assert_eq!(
            check("<b>{brand}", "VPN", "0.1.540"),
            Err("Тег <b> не закрыт".into())
        );
        assert_eq!(
            check("<b> </b>", "VPN", "0.1.540"),
            Err("В подписи нет текста".into())
        );
        let long = check(&"{sha256}\n".repeat(13), "VPN", "0.1.540").unwrap_err();
        assert!(long.contains("Telegram примет до 800"), "{long}");
        assert!(check(&"{sha256}\n".repeat(12), "VPN", "0.1.540").is_ok());
        let source = check(&"а".repeat(4001), "VPN", "0.1.540").unwrap_err();
        assert_eq!(source, "Подпись длиннее 4000 символов");
    }

    #[test]
    fn негодная_или_длинная_подпись_уходит_стандартной() {
        let values = values(&facts(), msk());
        let (fallback, custom) = render(Some("<b>{brand}"), &values, None);
        assert!(!custom);
        assert_eq!(fallback, render(None, &values, None).0);
        let (unknown, custom) = render(Some("{name}"), &values, None);
        assert!(!custom);
        assert_eq!(unknown, fallback);
        let long = "я".repeat(1015);
        let (text, custom) = render(Some(&long), &values, Some("Часть 1 из 2."));
        assert!(!custom);
        assert_eq!(text, format!("{fallback}\nЧасть 1 из 2."));
        let (text, custom) = render(Some(&long), &values, None);
        assert!(custom);
        assert_eq!(text, long);
    }
}
