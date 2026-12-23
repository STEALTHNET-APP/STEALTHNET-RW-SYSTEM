use crate::catalog::broadcast::BotSection;
use async_trait::async_trait;
use serde::Serialize;
use sn_domain::mail_layout::Look;
use sn_domain::video::VideoInfo;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OutButton {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<BotSection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji_id: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub beside: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaFile<'a> {
    Cached(&'a str),
    Upload {
        bytes: &'a [u8],
        content_type: &'a str,
    },
    Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media<'a> {
    Photo(MediaFile<'a>),
    Video(MediaFile<'a>, VideoInfo),
}

impl<'a> Media<'a> {
    pub const fn file(&self) -> MediaFile<'a> {
        match self {
            Media::Photo(file) | Media::Video(file, _) => *file,
        }
    }

    pub const fn uploads(&self) -> bool {
        matches!(self.file(), MediaFile::Upload { .. })
    }

    pub const fn cached(&self) -> bool {
        matches!(self.file(), MediaFile::Cached(_))
    }

    pub const fn absent(&self) -> bool {
        matches!(self.file(), MediaFile::Absent)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outgoing<'a> {
    pub html: &'a str,
    pub media: Option<Media<'a>>,
    pub media_id: Option<i64>,
    pub media_optional: bool,
    pub buttons: &'a [OutButton],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    Sent { file_id: Option<String> },
    Blocked(String),
    Wait(Duration),
    StaleFile,
    Failed { error: String, retry: bool },
    Offline { error: String, unsent: bool },
    NoBot(String),
}

impl Delivery {
    pub fn is_sent(&self) -> bool {
        matches!(self, Delivery::Sent { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recipient {
    pub broadcast_id: i64,
    pub client_id: i64,
    pub chat_id: i64,
}

#[async_trait]
pub trait BotSender: Send + Sync {
    fn bot_id(&self) -> Option<i64>;

    fn available(&self) -> bool {
        self.bot_id().is_some()
    }

    async fn online(&self) -> bool {
        true
    }

    async fn send(&self, chat_id: i64, message: &Outgoing<'_>) -> Delivery;

    async fn send_to(&self, recipient: Recipient, message: &Outgoing<'_>) -> Delivery {
        self.send(recipient.chat_id, message).await
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailSite {
    pub base_url: String,
    pub brand: String,
    pub look: Look,
}

impl MailSite {
    pub fn new(base_url: &str, brand: &str) -> MailSite {
        MailSite {
            base_url: base_url.to_string(),
            brand: brand.to_string(),
            look: Look::plain(brand, Some(base_url)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MailOut<'a> {
    pub to: &'a str,
    pub subject: &'a str,
    pub text: &'a str,
    pub html: &'a str,
    pub unsubscribe: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MailDelivery {
    Sent,
    Wait(Duration),
    Rejected(String),
    Failed { error: String, retry: bool },
    Off(String),
}

pub const NO_SITE_ADDRESS: &str = "у панели не задан адрес сервиса, а без него в письме не будет ссылки «Отписаться». Адрес задаётся на сервере командой stealthnet domain";

#[async_trait]
pub trait MailSender: Send + Sync {
    fn site(&self) -> Result<MailSite, String>;

    async fn send(&self, mail: &MailOut<'_>) -> MailDelivery;
}
