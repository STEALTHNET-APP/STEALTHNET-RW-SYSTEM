use serde::{Deserialize, Serialize};

pub const MAX_LEN: usize = 64;
pub const SEPARATOR: &str = "__";
const OLD_CAMPAIGN: &str = "_c_";

fn valid_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_LEN
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn segments(raw: &str) -> impl Iterator<Item = &str> {
    raw.trim()
        .split(SEPARATOR)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn segment<'a>(raw: &'a str, prefix: &str) -> Option<&'a str> {
    segments(raw)
        .filter_map(|s| s.strip_prefix(prefix))
        .find(|value| valid_value(value))
}

fn old_campaign(raw: &str) -> Option<&str> {
    segments(raw).find_map(|s| {
        s.strip_prefix("c_")
            .or_else(|| s.strip_prefix("C_"))
            .or_else(|| Some(s.strip_prefix("ref_")?.split_once(OLD_CAMPAIGN)?.1))
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Utm {
    pub source: Option<String>,
    pub medium: Option<String>,
    pub campaign: Option<String>,
    pub content: Option<String>,
    pub term: Option<String>,
}

impl Utm {
    pub fn parse(raw: &str) -> Option<Utm> {
        let pick = |prefix: &str| segment(raw, prefix).map(str::to_string);
        let utm = Utm {
            source: pick("s_"),
            medium: pick("m_"),
            campaign: pick("k_"),
            content: pick("n_"),
            term: pick("t_"),
        };
        if utm.is_empty() {
            return Utm::parse_old(raw);
        }
        Some(utm)
    }

    fn parse_old(raw: &str) -> Option<Utm> {
        let parts: Vec<&str> = old_campaign(raw)?
            .split('_')
            .filter(|part| !part.is_empty())
            .collect();
        let (source, rest) = parts.split_first()?;
        let (campaign, medium) = match rest.split_last() {
            Some((campaign, medium)) => (Some(*campaign), medium.join("_")),
            None => (None, String::new()),
        };
        Utm::from_parts(Some(source), Some(&medium), campaign, None, None)
    }

    pub fn is_empty(&self) -> bool {
        self.source.is_none()
            && self.medium.is_none()
            && self.campaign.is_none()
            && self.content.is_none()
            && self.term.is_none()
    }

    pub fn from_parts(
        source: Option<&str>,
        medium: Option<&str>,
        campaign: Option<&str>,
        content: Option<&str>,
        term: Option<&str>,
    ) -> Option<Utm> {
        let pick = |value: Option<&str>| {
            value
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .filter(|v| tag_value(v))
                .map(str::to_string)
        };
        let utm = Utm {
            source: pick(source),
            medium: pick(medium),
            campaign: pick(campaign),
            content: pick(content),
            term: pick(term),
        };
        (!utm.is_empty()).then_some(utm)
    }

    pub fn to_param(&self) -> String {
        [
            ("s_", &self.source),
            ("m_", &self.medium),
            ("k_", &self.campaign),
            ("n_", &self.content),
            ("t_", &self.term),
        ]
        .iter()
        .filter_map(|(prefix, value)| value.as_deref().map(|v| format!("{prefix}{v}")))
        .collect::<Vec<_>>()
        .join(SEPARATOR)
    }
}

pub fn tag_value(value: &str) -> bool {
    valid_value(value)
        && !value.contains(SEPARATOR)
        && !value.starts_with('_')
        && !value.ends_with('_')
}

pub fn with_referral(param: Option<&str>, referral: Option<&str>) -> Option<String> {
    let parts: Vec<String> = referral
        .map(|code| format!("ref_{code}"))
        .into_iter()
        .chain(param.map(str::to_string))
        .filter(|p| !p.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(SEPARATOR))
}

pub const LINK_PREFIX: &str = "tglink_";

pub const ADMIN_LINK_PREFIX: &str = "admlink_";

pub const SECRET_PREFIXES: [&str; 5] = [
    crate::catalog::gifts::START_PREFIX,
    crate::catalog::promolinks::START_PREFIX,
    "auth_",
    LINK_PREFIX,
    ADMIN_LINK_PREFIX,
];

pub fn masked(raw: &str) -> String {
    segments(raw)
        .map(|segment| {
            SECRET_PREFIXES
                .iter()
                .find(|prefix| segment.starts_with(**prefix))
                .map_or(segment, |prefix| prefix)
        })
        .collect::<Vec<_>>()
        .join(SEPARATOR)
}

pub fn referral_code(raw: &str) -> Option<String> {
    let code = segment(raw, "ref_")?;
    let code = code.split_once(OLD_CAMPAIGN).map_or(code, |(code, _)| code);
    crate::catalog::referral::clean_code(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn метки_разбираются_через_двойное_подчёркивание() {
        let utm =
            Utm::parse("ref_ABC123__s_tiktok__m_cpc__k_winter-sale__n_video1__t_vpn").unwrap();
        assert_eq!(utm.source.as_deref(), Some("tiktok"));
        assert_eq!(utm.medium.as_deref(), Some("cpc"));
        assert_eq!(utm.campaign.as_deref(), Some("winter-sale"));
        assert_eq!(utm.content.as_deref(), Some("video1"));
        assert_eq!(utm.term.as_deref(), Some("vpn"));
        assert_eq!(
            referral_code("ref_abc123__s_tiktok").as_deref(),
            Some("ABC123")
        );
    }

    #[test]
    fn чужие_параметры_не_принимаются_за_метки() {
        assert_eq!(Utm::parse("auth_0123456789abcdef"), None);
        assert_eq!(Utm::parse("ref_ABC"), None);
        assert_eq!(Utm::parse(""), None);
        assert_eq!(Utm::parse("s_"), None);
        assert_eq!(Utm::parse("s_bad value"), None);
        assert_eq!(referral_code("auth_x"), None);
        assert_eq!(referral_code("ref_"), None);
        assert_eq!(referral_code("ref_A-B"), None);
        assert_eq!(referral_code("ref_ABC"), None);
        assert_eq!(referral_code(&format!("ref_{}", "A".repeat(33))), None);
    }

    #[test]
    fn рекламные_ссылки_старой_панели_дают_метки() {
        let tags = |source: &str, medium: Option<&str>, campaign: Option<&str>| {
            Utm::from_parts(Some(source), medium, campaign, None, None)
        };
        for (raw, expected) in [
            ("c_vk", tags("vk", None, None)),
            ("c_vk_spring", tags("vk", None, Some("spring"))),
            ("C_vk_winter", tags("vk", None, Some("winter"))),
            ("c_vk_winter-sale", tags("vk", None, Some("winter-sale"))),
            (
                "c_vk_cpc_feed_winter",
                tags("vk", Some("cpc_feed"), Some("winter")),
            ),
            (
                "ref_REF-1A2B3C_c_vk_winter",
                tags("vk", None, Some("winter")),
            ),
            ("c_vk_winter__s_tiktok", tags("tiktok", None, None)),
            ("c_", None),
            ("c", None),
            ("cvk_winter", None),
            ("ref_REF-1A2B3C", None),
            ("auth_0123456789abcdef", None),
            ("gift_c_vk_winter", None),
        ] {
            assert_eq!(Utm::parse(raw), expected, "{raw}");
        }
    }

    #[test]
    fn приглашение_старой_панели_находит_код_без_дефиса() {
        for raw in [
            "ref_REF-1A2B3C",
            "ref_ref-1a2b3c",
            "ref_REF_1A2B3C",
            "ref_REF-1A2B3C__s_vk",
            "ref_REF-1A2B3C_c_vk_winter",
        ] {
            assert_eq!(referral_code(raw).as_deref(), Some("REF1A2B3C"), "{raw}");
        }
        assert_eq!(referral_code("ref_A-B_c_vk_winter"), None);
    }

    #[test]
    fn длинный_код_приглашения_принимается_до_32_знаков() {
        assert_eq!(
            referral_code("ref_partner1234567890").as_deref(),
            Some("PARTNER1234567890")
        );
        let longest = "P".repeat(32);
        assert_eq!(
            referral_code(&format!("ref_{longest}__s_tiktok")).as_deref(),
            Some(longest.as_str())
        );
    }

    #[test]
    fn метки_собираются_в_параметр_и_разбираются_обратно() {
        let utm = Utm::from_parts(
            Some("tiktok"),
            Some("video"),
            Some("osen-shorts"),
            None,
            Some(" "),
        )
        .unwrap();
        assert_eq!(utm.to_param(), "s_tiktok__m_video__k_osen-shorts");
        assert_eq!(Utm::parse(&utm.to_param()), Some(utm));
        assert_eq!(
            Utm::from_parts(Some("telegram_ads"), None, None, None, None)
                .unwrap()
                .to_param(),
            "s_telegram_ads"
        );
        assert_eq!(
            Utm::from_parts(Some("bad__value"), Some("ok"), None, None, None)
                .unwrap()
                .to_param(),
            "m_ok"
        );
        assert_eq!(Utm::from_parts(Some("осень"), None, None, None, None), None);
        assert_eq!(Utm::from_parts(None, None, None, None, None), None);
        assert_eq!(
            with_referral(Some("s_tiktok"), Some("ABC123")).as_deref(),
            Some("ref_ABC123__s_tiktok")
        );
        assert_eq!(with_referral(None, None), None);
    }

    #[test]
    fn коды_подарков_промо_ссылок_и_входа_скрываются() {
        assert_eq!(masked("gift_WRWM-48NG-B662"), "gift_");
        assert_eq!(masked("pl_blogger-nov"), "pl_");
        assert_eq!(masked("auth_0123456789abcdef"), "auth_");
        assert_eq!(masked("tglink_0123456789abcdef"), "tglink_");
        assert_eq!(masked("admlink_0123456789abcdef"), "admlink_");
        assert_eq!(
            masked("ref_ABC123__s_tiktok__gift_WRWM-48NG-B662"),
            "ref_ABC123__s_tiktok__gift_"
        );
        assert_eq!(masked("youtube"), "youtube");
        assert_eq!(masked(""), "");
    }

    #[test]
    fn берётся_первое_значение_метки() {
        let utm = Utm::parse("s_first__s_second").unwrap();
        assert_eq!(utm.source.as_deref(), Some("first"));
        assert_eq!(utm.medium, None);
    }
}
