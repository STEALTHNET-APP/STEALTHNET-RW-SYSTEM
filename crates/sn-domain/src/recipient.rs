use crate::client::{Identity, IdentityKind};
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
