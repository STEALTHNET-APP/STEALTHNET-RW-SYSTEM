use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::mail::RichLetter;
use crate::mail_letters::{
    ByLang, LangSigns, LettersOps, PreviewView, SignView, VarView, cleaned_sign, compose,
    mail_error, read_saved, rejected, sign_key,
};
use crate::services::Services;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sn_domain::bot_content::escape;
use sn_domain::client::{IdentityKind, Locale, normalize_identity};
use sn_domain::ids::AdminId;
use sn_domain::mail_layout::{Look, MailLayout, Page, mailable};
use sn_domain::mail_letters::{self as catalog, LetterId, SIGN_MAX, SIGN_VARS};
use sn_domain::module::ModuleId;
use sn_domain::settings::keys;
use sn_modules::MailSite;
use sn_modules::catalog::broadcast::{PREVIEW_TOKEN, unsubscribe_url};
use sn_modules::catalog::mail::MailSettings;
use sn_store::Db;

#[cfg(test)]
mod tests;

const SAMPLE_SITE: &str = "https://vpn.example.com";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sample {
    #[default]
    Broadcast,
    Code,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogoView {
    pub url: String,
    pub mailable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Swatch {
    pub fill: String,
    pub ink: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LayoutView {
    pub layout: MailLayout,
    pub sign: SignView,
    pub brand: String,
    pub logo: Option<LogoView>,
    pub brand_button: Swatch,
    pub site: bool,
    pub sends: bool,
    pub english: bool,
    pub sign_max: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct LayoutUpdate {
    #[serde(default)]
    pub layout: Option<MailLayout>,
    #[serde(default)]
    pub sign: LangSigns,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct LayoutDraft {
    #[serde(default)]
    pub layout: MailLayout,
    #[serde(default)]
    pub sign: LangSigns,
    #[serde(default)]
    pub lang: Locale,
    #[serde(default)]
    pub sample: Sample,
}

struct Built {
    subject: String,
    html: String,
    text: String,
    unsubscribe: Option<String>,
}

fn invalid(message: &'static str) -> ServiceError {
    rejected("mail_layout.invalid", message)
}

pub fn broadcast_sample(locale: Locale, site: &str) -> (String, String, Vec<(String, String)>) {
    let link = escape(site);
    match locale {
        Locale::Ru => (
            "Новые серверы в Нидерландах".into(),
            format!(
                "<b>Новые серверы в Нидерландах</b>\nСкорость выше, пинг ниже. Обновите подписку в приложении, \
                 чтобы новые серверы появились в списке.\n\nПодробности — <a href=\"{link}\">на сайте</a>."
            ),
            vec![
                ("Продлить подписку".into(), format!("{site}/cabinet/pay")),
                ("Открыть кабинет".into(), format!("{site}/cabinet")),
            ],
        ),
        Locale::En => (
            "New servers in the Netherlands".into(),
            format!(
                "<b>New servers in the Netherlands</b>\nFaster speed, lower ping. Update your subscription in the app \
                 to see the new servers in the list.\n\nMore details <a href=\"{link}\">on our website</a>."
            ),
            vec![
                ("Renew subscription".into(), format!("{site}/cabinet/pay")),
                ("Open account".into(), format!("{site}/cabinet")),
            ],
        ),
    }
}

fn sign_view(look: &Look) -> SignView {
    SignView {
        saved: ByLang {
            ru: look.signs.ru.clone(),
            en: look.signs.en.clone(),
        },
        default: ByLang {
            ru: catalog::sign_default(Locale::Ru),
            en: catalog::sign_default(Locale::En),
        },
        vars: SIGN_VARS.iter().map(VarView::of).collect(),
    }
}

pub struct LayoutOps<'a> {
    services: &'a Services,
}

impl<'a> LayoutOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        LayoutOps { services }
    }

    pub fn view(&self) -> LayoutView {
        let settings = self.services.settings();
        let look = Look::of(&settings);
        let (fill, ink) = Look {
            layout: MailLayout::default(),
            ..look.clone()
        }
        .button_fill();
        let mail = MailSettings::parse(&self.services.modules().config(ModuleId::Mail)).ok();
        let enabled = self.services.modules().is_enabled(ModuleId::Mail);
        LayoutView {
            layout: settings.mail_layout.clone(),
            sign: sign_view(&look),
            brand: settings.brand_name.clone(),
            logo: settings.logo.as_ref().and_then(|meta| {
                settings.logo_url().map(|url| LogoView {
                    url,
                    mailable: mailable(meta.kind),
                })
            }),
            brand_button: Swatch { fill, ink },
            site: look.site.is_some(),
            sends: enabled && mail.as_ref().is_some_and(MailSettings::sends),
            english: settings.languages.english,
            sign_max: SIGN_MAX,
        }
    }

    pub async fn update(&self, update: &LayoutUpdate, admin: AdminId) -> ServiceResult<LayoutView> {
        let mut writes: Vec<(String, Option<Value>)> = Vec::new();
        if let Some(layout) = &update.layout {
            let layout = layout.cleaned().map_err(invalid)?;
            let value = if layout == MailLayout::default() {
                None
            } else {
                Some(serde_json::to_value(&layout).map_err(|e| {
                    ServiceError::Internal(format!("оформление писем не записалось: {e}"))
                })?)
            };
            writes.push((keys::MAIL_LAYOUT.to_string(), value));
        }
        for (locale, raw) in [(Locale::Ru, &update.sign.ru), (Locale::En, &update.sign.en)] {
            let Some(raw) = raw else {
                continue;
            };
            writes.push((
                sign_key(locale),
                cleaned_sign(locale, raw)?.map(Value::String),
            ));
        }
        if writes.is_empty() {
            return Ok(self.view());
        }
        let mut tx = self.services.store().begin().await?;
        for (key, value) in &writes {
            match value {
                Some(value) => tx.settings().set(key, value, Some(admin)).await?,
                None => {
                    tx.settings().delete(key).await?;
                }
            }
        }
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "mail.layout",
                "settings",
                None,
                serde_json::json!({
                    "keys": writes.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
                }),
            ))
            .await?;
        tx.commit().await?;
        self.services.reload().await?;
        self.services.notify_settings_changed().await?;
        Ok(self.view())
    }

    fn draft_look(&self, draft: &LayoutDraft) -> ServiceResult<Look> {
        let mut look = Look::of(&self.services.settings());
        look.layout = draft.layout.cleaned().map_err(invalid)?;
        for (locale, raw) in [(Locale::Ru, &draft.sign.ru), (Locale::En, &draft.sign.en)] {
            if let Some(raw) = raw {
                look.signs.set(locale, cleaned_sign(locale, raw)?);
            }
        }
        Ok(look)
    }

    async fn build(&self, draft: &LayoutDraft) -> ServiceResult<Built> {
        let look = self.draft_look(draft)?;
        let locale = draft.lang;
        match draft.sample {
            Sample::Broadcast => {
                let site = look.site.clone().unwrap_or_else(|| SAMPLE_SITE.to_string());
                let (subject, body, buttons) = broadcast_sample(locale, &site);
                let unsubscribe =
                    unsubscribe_url(&MailSite::new(&site, &look.brand), PREVIEW_TOKEN);
                let page = Page {
                    subject: &subject,
                    body: &body,
                    image: None,
                    buttons: &buttons,
                    unsubscribe: Some(&unsubscribe),
                };
                Ok(Built {
                    html: look.html(locale, &page),
                    text: look.text(locale, &page),
                    subject,
                    unsubscribe: Some(unsubscribe),
                })
            }
            Sample::Code => {
                let id = LetterId::LoginCode;
                let saved = {
                    let mut conn = self.services.store().conn().await?;
                    read_saved(&mut conn, id, locale).await?
                };
                let settings = self.services.settings();
                let values =
                    catalog::samples(id.spec(), locale, settings.currency, &settings.brand_name);
                let composed = compose(id.spec(), locale, &saved, &values, &look)
                    .ok_or_else(|| invalid("Письмо не собралось на выдуманных данных"))?;
                Ok(Built {
                    subject: composed.subject,
                    html: composed.html,
                    text: composed.text,
                    unsubscribe: None,
                })
            }
        }
    }

    pub async fn preview(&self, draft: &LayoutDraft) -> ServiceResult<PreviewView> {
        let built = self.build(draft).await?;
        Ok(PreviewView {
            from: LettersOps::new(self.services).sender_line(),
            subject: built.subject,
            html: built.html,
            text: built.text,
        })
    }

    pub async fn test(&self, draft: &LayoutDraft, to: &str) -> ServiceResult<()> {
        let to = normalize_identity(IdentityKind::Email, to)
            .map_err(|_| rejected("mail.address", "Адрес для проверки записан неверно"))?;
        if !self.services.mail().available() {
            return Err(rejected(
                "mail.unavailable",
                "Письма не отправляются: во вкладке «Отправка» не выбран способ отправки",
            ));
        }
        let built = self.build(draft).await?;
        self.services
            .mail()
            .deliver(&RichLetter {
                to,
                subject: built.subject,
                text: built.text,
                html: built.html,
                unsubscribe: built.unsubscribe,
            })
            .await
            .map_err(mail_error)
    }
}
