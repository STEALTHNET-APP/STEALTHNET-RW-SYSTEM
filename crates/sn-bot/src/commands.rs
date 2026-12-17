use sn_domain::bot_screens::{REFERRAL_COMMAND, SUBSCRIPTIONS_COMMAND};
use sn_domain::client::Locale;
use sn_domain::module::ModuleId;
use sn_modules::catalog::referral;
use sn_services::Services;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sections {
    pub subscriptions: bool,
    pub referral: bool,
}

impl Sections {
    pub fn of(services: &Services) -> Self {
        let on = services.bot_content().content.commands();
        Sections {
            subscriptions: on,
            referral: on && services.modules().is_enabled(ModuleId::Referral),
        }
    }

    pub fn list(self, locale: Locale) -> Vec<(&'static str, &'static str)> {
        let (subscriptions, referral) = match locale {
            Locale::Ru => ("Мои подписки", "Пригласить друга"),
            Locale::En => ("My subscriptions", "Invite a friend"),
        };
        [
            (self.subscriptions, SUBSCRIPTIONS_COMMAND, subscriptions),
            (self.referral, REFERRAL_COMMAND, referral),
        ]
        .into_iter()
        .filter_map(|(on, command, title)| on.then_some((command, title)))
        .collect()
    }
}

pub fn opens(services: &Services, command: &str) -> Option<String> {
    let sections = match command {
        SUBSCRIPTIONS_COMMAND | REFERRAL_COMMAND => Sections::of(services),
        _ => return None,
    };
    match command {
        SUBSCRIPTIONS_COMMAND if sections.subscriptions => Some("subs".into()),
        REFERRAL_COMMAND if sections.referral => Some(format!("x:{}", referral::BOT_ENTRY)),
        _ => None,
    }
}
