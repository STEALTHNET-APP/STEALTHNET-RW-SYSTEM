use super::body::{Body, Kind, Question};
use super::store::{Counts, Sheet, Totals};
use chrono::FixedOffset;
use serde::Serialize;
use sn_domain::csv;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OptionCount {
    pub key: String,
    pub title: String,
    pub count: i64,
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuestionCount {
    pub key: String,
    pub kind: Kind,
    pub text: String,
    pub answered: i64,
    pub removed: bool,
    pub options: Vec<OptionCount>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    #[serde(flatten)]
    pub totals: Totals,
    pub questions: Vec<QuestionCount>,
}

struct Known<'a> {
    question: &'a Question,
    removed: bool,
    options: Vec<(&'a str, &'a str, bool)>,
}

fn known(versions: &[Body]) -> Vec<Known<'_>> {
    let mut out: Vec<Known<'_>> = Vec::new();
    for (age, body) in versions.iter().rev().enumerate() {
        for question in &body.questions {
            let found = out.iter().position(|k| k.question.key == question.key);
            let at = found.unwrap_or_else(|| {
                out.push(Known {
                    question,
                    removed: age > 0,
                    options: Vec::new(),
                });
                out.len() - 1
            });
            let entry = &mut out[at];
            for option in &question.options {
                if !entry.options.iter().any(|(key, ..)| *key == option.key) {
                    entry.options.push((&option.key, &option.title.ru, age > 0));
                }
            }
        }
    }
    out
}

pub fn summary(versions: &[Body], totals: Totals, counts: &Counts) -> Report {
    let questions = known(versions)
        .into_iter()
        .map(|entry| {
            let key = &entry.question.key;
            let options = entry
                .options
                .into_iter()
                .map(|(option, title, removed)| OptionCount {
                    key: option.to_string(),
                    title: title.to_string(),
                    count: counts
                        .options
                        .get(&(key.clone(), option.to_string()))
                        .copied()
                        .unwrap_or(0),
                    removed: removed && !entry.removed,
                })
                .filter(|o| o.count > 0 || !o.removed)
                .collect();
            QuestionCount {
                key: key.clone(),
                kind: entry.question.kind,
                text: entry.question.text.ru.clone(),
                answered: counts.answered.get(key).copied().unwrap_or(0),
                removed: entry.removed,
                options,
            }
        })
        .filter(|q| q.answered > 0 || !q.removed)
        .collect();
    Report { totals, questions }
}

pub fn answer_text(
    versions: &[Body],
    question: &str,
    options: &[String],
    words: Option<&str>,
) -> String {
    if let Some(words) = words {
        return words.to_string();
    }
    known(versions)
        .iter()
        .find(|k| k.question.key == question)
        .map(|entry| {
            entry
                .options
                .iter()
                .filter(|(key, ..)| options.iter().any(|o| o == key))
                .map(|(_, title, _)| *title)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

const fn state_text(state: &[u8]) -> &'static str {
    match state {
        b"done" => "До конца",
        _ => "Не до конца",
    }
}

pub fn table(versions: &[Body], sheets: &[Sheet], names: bool, offset: FixedOffset) -> String {
    let given: HashSet<&str> = sheets.iter().map(|s| s.question.as_str()).collect();
    let questions: Vec<Known<'_>> = known(versions)
        .into_iter()
        .filter(|k| !k.removed || given.contains(k.question.key.as_str()))
        .collect();
    let mut head = vec!["Дата".to_string()];
    if names {
        head.push("Клиент №".into());
        head.push("Имя".into());
    }
    head.push("Прошли".into());
    head.extend(questions.iter().map(|k| k.question.text.ru.clone()));
    let mut lines = vec![head];
    let mut places: HashMap<i64, usize> = HashMap::new();
    let first = if names { 4 } else { 2 };
    for sheet in sheets {
        let at = *places.entry(sheet.id).or_insert_with(|| {
            let mut line = vec![
                sheet
                    .opened_at
                    .with_timezone(&offset)
                    .format("%d.%m.%Y %H:%M")
                    .to_string(),
            ];
            if names {
                line.push(sheet.client_id.to_string());
                line.push(sheet.name.clone());
            }
            line.push(state_text(sheet.state.as_bytes()).into());
            line.resize(first + questions.len(), String::new());
            lines.push(line);
            lines.len() - 1
        });
        if let Some(column) = questions
            .iter()
            .position(|k| k.question.key == sheet.question)
        {
            lines[at][first + column] = answer_text(
                versions,
                &sheet.question,
                &sheet.options,
                sheet.words.as_deref(),
            );
        }
    }
    let mut out = String::from("\u{feff}");
    for line in lines {
        let cells: Vec<String> = line.iter().map(|cell| csv::strict(cell)).collect();
        out.push_str(&cells.join(";"));
        out.push_str("\r\n");
    }
    out
}
