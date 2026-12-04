use super::SupportOps;
use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sn_domain::ids::AdminId;
use sn_store::{Db, LockSpace};

pub const REPLIES_KEY: &str = "support.replies";
pub const REPLIES_AUDIT: &str = "support.replies";
pub const REPLIES_STALE: &str = "support.replies_stale";
pub const REPLIES_MAX: usize = 50;
pub const REPLY_TITLE_MAX: usize = 40;
pub const REPLY_TEXT_MAX: usize = 4_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    items: Vec<Reply>,
    #[serde(default)]
    version: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ReplyLimits {
    pub count: usize,
    pub title: usize,
    pub text: usize,
}

pub const LIMITS: ReplyLimits = ReplyLimits {
    count: REPLIES_MAX,
    title: REPLY_TITLE_MAX,
    text: REPLY_TEXT_MAX,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepliesView {
    pub items: Vec<Reply>,
    pub builtin: bool,
    pub version: i64,
    pub limits: ReplyLimits,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RepliesInput {
    pub items: Vec<Reply>,
    pub version: i64,
}

fn reply(title: &str, text: &str) -> Reply {
    Reply {
        title: title.to_string(),
        text: text.to_string(),
    }
}

pub fn builtin() -> Vec<Reply> {
    vec![
        reply(
            "Обновите подписку",
            "Обновите подписку в приложении. Если не поможет, напишите, разберёмся.",
        ),
        reply(
            "Подключитесь заново",
            "Отключили все устройства. Обновите подписку в приложении и подключитесь заново. Если не поможет, напишите, разберёмся.",
        ),
        reply(
            "Дата и время",
            "Проверьте дату и время на телефоне. Если не поможет, напишите, разберёмся.",
        ),
    ]
}

fn view(saved: Option<Saved>) -> RepliesView {
    match saved {
        Some(saved) => RepliesView {
            items: saved.items,
            builtin: false,
            version: saved.version,
            limits: LIMITS,
        },
        None => RepliesView {
            items: builtin(),
            builtin: true,
            version: 0,
            limits: LIMITS,
        },
    }
}

fn clean(items: Vec<Reply>) -> ServiceResult<Vec<Reply>> {
    if items.len() > REPLIES_MAX {
        return Err(ServiceError::rejected(
            "support.replies_max",
            format!("Заготовок может быть не больше {REPLIES_MAX}"),
        ));
    }
    let mut out: Vec<Reply> = Vec::with_capacity(items.len());
    for item in items {
        let title = item.title.split_whitespace().collect::<Vec<_>>().join(" ");
        let text = item.text.replace("\r\n", "\n").trim().to_string();
        if title.is_empty() {
            return Err(ServiceError::rejected(
                "support.reply_title",
                "У каждой заготовки должно быть название",
            ));
        }
        if title.chars().count() > REPLY_TITLE_MAX {
            return Err(ServiceError::rejected(
                "support.reply_title",
                format!("Название «{title}» длиннее {REPLY_TITLE_MAX} символов"),
            ));
        }
        if text.is_empty() {
            return Err(ServiceError::rejected(
                "support.reply_text",
                format!("В заготовке «{title}» нет текста"),
            ));
        }
        if text.chars().count() > REPLY_TEXT_MAX {
            return Err(ServiceError::rejected(
                "support.reply_text",
                format!("Текст заготовки «{title}» длиннее {REPLY_TEXT_MAX} символов"),
            ));
        }
        let folded = title.to_lowercase();
        if out.iter().any(|r| r.title.to_lowercase() == folded) {
            return Err(ServiceError::rejected(
                "support.reply_duplicate",
                format!("Две заготовки называются «{title}»: переименуйте одну"),
            ));
        }
        out.push(Reply { title, text });
    }
    Ok(out)
}

fn diff(before: &[Reply], after: &[Reply]) -> Value {
    let titles =
        |list: Vec<&Reply>| -> Vec<String> { list.into_iter().map(|r| r.title.clone()).collect() };
    let added = titles(
        after
            .iter()
            .filter(|r| before.iter().all(|b| b.title != r.title))
            .collect(),
    );
    let removed = titles(
        before
            .iter()
            .filter(|b| after.iter().all(|r| r.title != b.title))
            .collect(),
    );
    let changed = titles(
        after
            .iter()
            .filter(|r| {
                before
                    .iter()
                    .any(|b| b.title == r.title && b.text != r.text)
            })
            .collect(),
    );
    let mut details = Map::new();
    details.insert("count".into(), json!(after.len()));
    let reordered = added.is_empty() && removed.is_empty() && changed.is_empty();
    details.insert("added".into(), json!(added));
    details.insert("removed".into(), json!(removed));
    details.insert("changed".into(), json!(changed));
    if reordered {
        details.insert("reordered".into(), json!(true));
    }
    Value::Object(details)
}

impl SupportOps<'_> {
    pub async fn replies(&self) -> ServiceResult<RepliesView> {
        let mut conn = self.services.store().conn().await?;
        Ok(view(conn.settings().get_as::<Saved>(REPLIES_KEY).await?))
    }

    pub async fn save_replies(
        &self,
        admin: AdminId,
        input: RepliesInput,
    ) -> ServiceResult<RepliesView> {
        let items = clean(input.items)?;
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::SupportReplies, 0).await?;
        let current = view(tx.settings().get_as::<Saved>(REPLIES_KEY).await?);
        if current.version != input.version {
            return Err(ServiceError::rejected(
                REPLIES_STALE,
                "Заготовки только что изменил другой сотрудник: обновите страницу и повторите",
            ));
        }
        if current.items == items {
            return Ok(current);
        }
        let saved = Saved {
            items,
            version: current.version + 1,
        };
        tx.settings()
            .set_as(REPLIES_KEY, &saved, Some(admin))
            .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                REPLIES_AUDIT,
                "support",
                None,
                diff(&current.items, &saved.items),
            ))
            .await?;
        tx.commit().await?;
        Ok(view(Some(saved)))
    }
}

#[cfg(test)]
mod replies_tests {
    use super::*;

    fn item(title: &str, text: &str) -> Reply {
        reply(title, text)
    }

    #[test]
    fn заготовки_проверяются_и_чистятся() {
        let cleaned = clean(vec![item(
            "  Оплата   прошла ",
            " Спасибо!\r\nЖдём снова. ",
        )])
        .unwrap();
        assert_eq!(
            cleaned,
            vec![item("Оплата прошла", "Спасибо!\nЖдём снова.")]
        );
        let code = |items: Vec<Reply>| clean(items).unwrap_err().code();
        assert_eq!(code(vec![item(" ", "текст")]), "support.reply_title");
        assert_eq!(
            code(vec![item(&"я".repeat(REPLY_TITLE_MAX + 1), "текст")]),
            "support.reply_title"
        );
        assert_eq!(code(vec![item("Пусто", "  ")]), "support.reply_text");
        assert_eq!(
            code(vec![item("Длинно", &"я".repeat(REPLY_TEXT_MAX + 1))]),
            "support.reply_text"
        );
        assert_eq!(
            code(vec![item("Привет", "a"), item("привет", "b")]),
            "support.reply_duplicate"
        );
        let many: Vec<Reply> = (0..=REPLIES_MAX)
            .map(|n| item(&format!("№{n}"), "текст"))
            .collect();
        assert_eq!(code(many), "support.replies_max");
        assert!(clean(Vec::new()).unwrap().is_empty());
        assert!(
            clean(vec![item(
                &"я".repeat(REPLY_TITLE_MAX),
                &"я".repeat(REPLY_TEXT_MAX)
            )])
            .is_ok()
        );
    }

    #[test]
    fn в_журнал_пишется_что_изменилось() {
        let before = builtin();
        let mut after = before.clone();
        after.remove(2);
        after[0].text = "Новый текст".into();
        after.push(item("Возврат", "Деньги вернутся за 3 дня."));
        assert_eq!(
            diff(&before, &after),
            json!({
                "count": 3,
                "added": ["Возврат"],
                "removed": ["Дата и время"],
                "changed": ["Обновите подписку"],
            })
        );
        let mut swapped = before.clone();
        swapped.swap(0, 1);
        assert_eq!(diff(&before, &swapped)["reordered"], true);
    }
}
