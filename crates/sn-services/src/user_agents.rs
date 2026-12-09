use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentFlag {
    Script,
    Preview,
    Empty,
}

const SCRIPTS: [&str; 28] = [
    "aiohttp",
    "apache-httpclient",
    "axios",
    "curl",
    "fasthttp",
    "go-http-client",
    "got",
    "guzzlehttp",
    "headlesschrome",
    "httpie",
    "insomnia",
    "java",
    "java-http-client",
    "libwww-perl",
    "node",
    "node-fetch",
    "php",
    "postmanruntime",
    "powershell",
    "python",
    "python-httpx",
    "python-requests",
    "python-urllib",
    "ruby",
    "scrapy",
    "undici",
    "wget",
    "windowspowershell",
];

const PREVIEWS: [&str; 9] = [
    "bitrix link preview",
    "discordbot",
    "facebookexternalhit",
    "linkedinbot",
    "skypeuripreview",
    "slackbot",
    "telegrambot",
    "twitterbot",
    "vkshare",
];

const PREVIEW_APPS: [&str; 2] = ["viber", "whatsapp"];

pub fn agent_flag(user_agent: Option<&str>) -> Option<AgentFlag> {
    let agent = user_agent.map(str::trim).unwrap_or_default();
    if agent.is_empty() {
        return Some(AgentFlag::Empty);
    }
    let lower = agent.to_lowercase();
    if PREVIEWS.iter().any(|name| lower.contains(name)) {
        return Some(AgentFlag::Preview);
    }
    let name = lower.split(['/', ' ', ';', '(']).next().unwrap_or_default();
    if PREVIEW_APPS.contains(&name) {
        return Some(AgentFlag::Preview);
    }
    SCRIPTS.contains(&name).then_some(AgentFlag::Script)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn скрипты_и_превью_отмечаются_а_приложения_нет() {
        for agent in [
            "curl/8.4.0",
            "Wget/1.21",
            "python-requests/2.31.0",
            "Python/3.11 aiohttp/3.9.1",
            "Go-http-client/1.1",
            "PostmanRuntime/7.36.0",
            "node",
            "got (https://github.com/sindresorhus/got)",
            "Java/17.0.9",
        ] {
            assert_eq!(agent_flag(Some(agent)), Some(AgentFlag::Script), "{agent}");
        }
        for agent in [
            "TelegramBot (like TwitterBot)",
            "WhatsApp/2.23.20.0",
            "Mozilla/5.0 (compatible; Discordbot/2.0; +https://discordapp.com)",
        ] {
            assert_eq!(agent_flag(Some(agent)), Some(AgentFlag::Preview), "{agent}");
        }
        for agent in [
            "Happ/3.2.1",
            "v2rayNG/1.8.19",
            "HiddifyNext/2.5.7 (android)",
            "FlClash/v0.8.84 clash-verge",
            "Streisand/1.6",
            "okhttp/4.12.0",
            "Dalvik/2.1.0 (Linux; U; Android 14)",
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X)",
            "Mozilla/5.0 (Linux; Android 14) Chrome/130.0 Mobile Safari/537.36 Viber/24.1",
        ] {
            assert_eq!(agent_flag(Some(agent)), None, "{agent}");
        }
        assert_eq!(agent_flag(None), Some(AgentFlag::Empty));
        assert_eq!(agent_flag(Some("  ")), Some(AgentFlag::Empty));
    }
}
