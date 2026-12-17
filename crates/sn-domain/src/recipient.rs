use crate::client::{Identity, IdentityKind, deliverable_email};
use std::future::Future;

pub const ID: &str = "id";
pub const USER: &str = "user";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recipient {
    id: String,
    user: String,
}

tokio::task_local! {
    static RECIPIENT: Recipient;
}

impl Recipient {
    pub fn telegram(id: &str, username: Option<&str>, name: &str) -> Recipient {
        let nick = username
            .map(|raw| raw.trim().trim_start_matches('@'))
            .filter(|nick| !nick.is_empty());
        Recipient {
            id: id.trim().to_string(),
            user: match nick {
                Some(nick) => format!("@{nick}"),
                None => name.trim().to_string(),
            },
        }
    }

    pub fn of(identities: &[Identity]) -> Recipient {
        let Some(telegram) = identities
            .iter()
            .find(|identity| identity.kind == IdentityKind::Telegram)
        else {
            return Recipient::default();
        };
        let field = |key: &str| telegram.meta.get(key).and_then(|value| value.as_str());
        Recipient::telegram(
            &telegram.value,
            field("username"),
            field("first_name").unwrap_or_default(),
        )
    }

    fn value(&self, name: &str) -> Option<&str> {
        match name {
            ID => Some(&self.id),
            USER => Some(&self.user),
            _ => None,
        }
    }
}

const APPLE_RELAY: &str = "@privaterelay.appleid.com";
const NAME_MAX: usize = 64;

fn looks_like_link(name: &str) -> bool {
    let address = name.split_whitespace().any(|word| {
        word.trim_matches(|ch: char| !ch.is_alphanumeric())
            .rsplit_once('.')
            .is_some_and(|(_, zone)| zone.chars().count() > 1)
    });
    address || name.contains(['/', '@', ':'])
}

fn plain_name(raw: &str) -> Option<String> {
    let visible: String = raw
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .filter(|ch| !matches!(ch, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'))
        .collect();
    let name = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    (!name.is_empty() && !looks_like_link(&name)).then(|| name.chars().take(NAME_MAX).collect())
}

pub fn shown_to_others(identities: &[Identity]) -> Option<String> {
    let field = |identity: &Identity, key: &str| {
        identity
            .meta
            .get(key)
            .and_then(|value| value.as_str())
            .map(str::to_string)
    };
    let telegram = identities
        .iter()
        .find(|identity| identity.kind == IdentityKind::Telegram);
    let nick = telegram
        .and_then(|identity| field(identity, "username"))
        .map(|raw| raw.trim().trim_start_matches('@').to_string())
        .filter(|nick| !nick.is_empty())
        .map(|nick| format!("@{nick}"));
    let email = || {
        identities
            .iter()
            .filter(|identity| identity.takes_letters())
            .map(|identity| identity.value.trim())
            .find(|email| {
                deliverable_email(email) && !email.to_ascii_lowercase().ends_with(APPLE_RELAY)
            })
            .map(str::to_string)
    };
    let telegram_name = || {
        let identity = telegram?;
        let parts: Vec<String> = ["first_name", "last_name"]
            .into_iter()
            .filter_map(|key| field(identity, key))
            .collect();
        plain_name(&parts.join(" "))
    };
    let login_name = || {
        identities
            .iter()
            .filter(|identity| {
                matches!(
                    identity.kind,
                    IdentityKind::Google | IdentityKind::Apple | IdentityKind::Clerk
                )
            })
            .filter_map(|identity| field(identity, "name"))
            .find_map(|name| plain_name(&name))
    };
    nick.or_else(email)
        .or_else(telegram_name)
        .or_else(login_name)
}

pub fn scope<F: Future>(who: Recipient, f: F) -> impl Future<Output = F::Output> {
    RECIPIENT.scope(who, f)
}

pub fn value(name: &str) -> Option<String> {
    RECIPIENT
        .try_with(|who| who.value(name).map(str::to_string))
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn identity(kind: IdentityKind, value: &str, meta: serde_json::Value) -> Identity {
        Identity {
            kind,
            value: value.into(),
            verified: true,
            meta,
            created_at: Utc::now(),
        }
    }

    #[test]
    fn ник_пишется_с_собакой_а_без_ника_стоит_имя() {
        let seen = |username: Option<&str>| Recipient::telegram("42", username, " Аня ").user;
        assert_eq!(seen(Some("anna_k")), "@anna_k");
        assert_eq!(seen(Some(" @anna_k ")), "@anna_k");
        assert_eq!(seen(Some("  ")), "Аня");
        assert_eq!(seen(Some("@")), "Аня");
        assert_eq!(seen(None), "Аня");
    }

    #[test]
    fn получатель_берётся_из_входа_через_telegram() {
        let mail = identity(
            IdentityKind::Email,
            "anna@example.com",
            serde_json::json!({ "username": "mail" }),
        );
        assert_eq!(Recipient::of(&[]), Recipient::default());
        assert_eq!(
            Recipient::of(std::slice::from_ref(&mail)),
            Recipient::default()
        );
        let telegram = identity(
            IdentityKind::Telegram,
            "5093118422",
            serde_json::json!({ "username": "anna_k", "first_name": "Аня" }),
        );
        assert_eq!(
            Recipient::of(&[mail.clone(), telegram]),
            Recipient::telegram("5093118422", Some("anna_k"), "Аня")
        );
        let nameless = identity(
            IdentityKind::Telegram,
            "5093118422",
            serde_json::json!({ "username": null }),
        );
        assert_eq!(
            Recipient::of(&[mail, nameless]),
            Recipient::telegram("5093118422", None, "")
        );
    }

    fn login(kind: IdentityKind, value: &str, meta: serde_json::Value) -> Identity {
        Identity {
            kind,
            value: value.into(),
            verified: true,
            meta,
            created_at: chrono::Utc::now(),
        }
    }

    #[test]
    fn пригласивший_видит_ник_почту_или_имя_друга() {
        let telegram = |meta| login(IdentityKind::Telegram, "42", meta);
        let mail = |value: &str| login(IdentityKind::Email, value, serde_json::json!({}));
        let google = login(
            IdentityKind::Google,
            "g-1",
            serde_json::json!({ "name": "Лена Крылова", "email": "hidden@gmail.com" }),
        );
        let yandex = login(
            IdentityKind::Yandex,
            "y-1",
            serde_json::json!({ "name": "lena-login", "login": "lena-login" }),
        );
        let named = |first: &str| telegram(serde_json::json!({ "first_name": first }));
        let mut linked = mail("typed@gmail.com");
        linked.verified = false;
        linked.meta = serde_json::json!({ crate::client::LINKED_WITHOUT_CODE: true });
        for (identities, expected) in [
            (
                vec![
                    mail("lena@gmail.com"),
                    telegram(serde_json::json!({ "username": "lena_k", "first_name": "Лена" })),
                ],
                Some("@lena_k"),
            ),
            (
                vec![named("Лена"), mail("lena@gmail.com")],
                Some("lena@gmail.com"),
            ),
            (
                vec![
                    telegram(serde_json::json!({ "first_name": " Лена ", "last_name": "К." })),
                    google.clone(),
                ],
                Some("Лена К."),
            ),
            (vec![google.clone()], Some("Лена Крылова")),
            (
                vec![mail("abc@privaterelay.appleid.com"), google],
                Some("Лена Крылова"),
            ),
            (vec![linked], None),
            (vec![yandex], None),
            (vec![named("Dr. Who")], Some("Dr. Who")),
            (vec![named("А.Б.")], Some("А.Б.")),
            (vec![named("Бонус bonus.example.com")], None),
            (vec![named("https://example.com")], None),
            (vec![named("\u{202e}\u{200b} ")], None),
            (vec![telegram(serde_json::json!({}))], None),
            (vec![], None),
        ] {
            assert_eq!(
                shown_to_others(&identities).as_deref(),
                expected,
                "{identities:?}"
            );
        }
        assert_eq!(
            shown_to_others(&[named(&"я".repeat(200))]).map(|name| name.chars().count()),
            Some(NAME_MAX)
        );
    }

    #[tokio::test]
    async fn получатель_виден_только_внутри_своего_сообщения() {
        assert_eq!(value(ID), None);
        assert_eq!(value(USER), None);
        let who = Recipient::telegram("42", Some("anna_k"), "Аня");
        let inside = scope(who, async {
            tokio::task::yield_now().await;
            (value(ID), value(USER), value("name"))
        })
        .await;
        assert_eq!(
            inside,
            (Some("42".to_string()), Some("@anna_k".to_string()), None)
        );
        assert_eq!(value(ID), None);
    }
}
