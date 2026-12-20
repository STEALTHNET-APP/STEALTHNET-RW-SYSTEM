use super::ButtonSpec;
use super::auto_promo::Words;
use super::auto_tariff;
use crate::sender::MailSite;
use sn_domain::lang;
use sn_domain::mail_layout::{Look, Page};
use uuid::Uuid;

pub fn unsubscribe_url(site: &MailSite, token: Uuid) -> String {
    format!(
        "{}/api/public/m/broadcast/unsubscribe/{token}",
        site.base_url
    )
}

pub fn image_url(site: &MailSite, key: Uuid) -> String {
    format!("{}/api/public/m/broadcast/images/{key}", site.base_url)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Letter {
    pub subject: String,
    body: String,
    image: Option<String>,
    buttons: Vec<(String, String)>,
    look: Look,
}

impl Letter {
    pub fn new(
        subject: &str,
        telegram: &str,
        image: Option<String>,
        buttons: &[ButtonSpec],
        site: &MailSite,
    ) -> Self {
        let buttons = buttons
            .iter()
            .filter(|button| {
                !button
                    .section
                    .as_ref()
                    .is_some_and(super::BotSection::bot_only)
            })
            .map(|button| {
                let href = match (&button.url, &button.section) {
                    (Some(url), _) => url.clone(),
                    (None, Some(section)) => format!("{}{}", site.base_url, section.web_path()),
                    (None, None) => site.base_url.clone(),
                };
                (button.text.clone(), href)
            })
            .collect();
        Letter {
            subject: subject.to_string(),
            body: telegram.to_string(),
            image,
            buttons,
            look: site.look.clone(),
        }
    }

    pub fn with(&self, words: &Words) -> Self {
        Letter {
            subject: words.plain(&self.subject),
            body: words.html(&self.body),
            ..self.clone()
        }
    }

    pub fn about(&self, tariff: &str) -> Self {
        Letter {
            subject: auto_tariff::plain(&self.subject, tariff),
            body: auto_tariff::html(&self.body, tariff),
            ..self.clone()
        }
    }

    fn page<'a>(&'a self, unsubscribe: &'a str) -> Page<'a> {
        Page {
            subject: &self.subject,
            body: &self.body,
            image: self.image.as_deref(),
            buttons: &self.buttons,
            unsubscribe: Some(unsubscribe),
        }
    }

    pub fn html(&self, unsubscribe: &str) -> String {
        self.look.html(lang::current(), &self.page(unsubscribe))
    }

    pub fn text(&self, unsubscribe: &str) -> String {
        self.look.text(lang::current(), &self.page(unsubscribe))
    }
}
