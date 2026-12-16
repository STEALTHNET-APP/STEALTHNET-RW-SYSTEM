use super::{
    Alert, AlertsOps, BODY_MAX, NOTICE_MAX, REASON_MAX, SCAN_LIMIT, client_label, clock_text, cut,
    escape, summary,
};
use crate::error::ServiceResult;
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use sn_domain::alerts::{AlertKind, AlertsConfig};
use sn_modules::catalog::contests::PrizeConfig;
use sn_modules::catalog::prize::Prize;
use sn_store::Db;
use std::collections::BTreeMap;

const REPLIES_CURSOR: &str = "alerts.cursor.support_replies";
const CONTESTS_CURSOR: &str = "alerts.cursor.contest_prizes";
const FRESH_HOURS: i64 = 24;
const LATE_MINUTES: i64 = 10;
const TICKETS_MAX: usize = 10;
const PRIZES_MAX: i64 = 20;

#[derive(sqlx::FromRow)]
struct ReplyRow {
    ticket_id: i64,
    body: String,
    subject: Option<String>,
    client_id: i64,
    admin: Option<String>,
}

struct Thread {
    count: usize,
    last: ReplyRow,
}

#[derive(sqlx::FromRow)]
struct PrizeRow {
    event: String,
    client_id: i64,
    title: String,
    source: Option<String>,
    note: Option<String>,
    happened_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct ContestPrizeRow {
    contest_id: i64,
    title: String,
    prize: Value,
    client_id: Option<i64>,
    place: Option<i32>,
}

fn line(name: &str, value: Option<&str>, max: usize) -> Option<String> {
    value
        .map(|v| cut(v, max))
        .filter(|v| !v.is_empty())
        .map(|v| format!("{name}: {}", escape(&v)))
}

impl AlertsOps<'_> {
    pub(super) async fn managers(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let mut out = self.support_replies(config).await?;
        out.extend(self.module_prizes(config).await?);
        out.extend(self.contest_prizes(config).await?);
        Ok(out)
    }

    async fn watch_from(
        &self,
        key: &str,
        on: bool,
        newest: &'static str,
    ) -> ServiceResult<Option<(i64, i64)>> {
        let cursor = self.state(key).await?.and_then(|v| v.as_i64());
        if !on {
            if cursor.is_some() {
                self.put_state(key, &Value::Null).await?;
            }
            return Ok(None);
        }
        let mut conn = self.services.store().conn().await?;
        let newest: i64 = sqlx::query_scalar(newest).fetch_one(conn.conn()).await?;
        drop(conn);
        match cursor {
            Some(cursor) if newest > cursor => Ok(Some((cursor, newest))),
            Some(_) => Ok(None),
            None => {
                self.put_state(key, &serde_json::json!(newest)).await?;
                Ok(None)
            }
        }
    }

    async fn support_replies(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let kind = AlertKind::SupportReplies;
        let Some((cursor, newest)) = self
            .watch_from(
                REPLIES_CURSOR,
                config.route(kind).on,
                "SELECT coalesce(max(id), 0) FROM ticket_messages WHERE author = 'support'",
            )
            .await?
        else {
            return Ok(Vec::new());
        };
        let mut conn = self.services.store().conn().await?;
        let rows: Vec<ReplyRow> = sqlx::query_as(
            "SELECT m.ticket_id, coalesce(nullif(m.body, ''), (SELECT 'Файл: ' || f.name \
                    FROM ticket_files f WHERE f.message_id = m.id ORDER BY f.id LIMIT 1), '') AS body, \
                    t.subject, t.client_id, a.email AS admin \
             FROM ticket_messages m JOIN tickets t ON t.id = m.ticket_id \
             LEFT JOIN admins a ON a.id = m.admin_id \
             WHERE m.author = 'support' AND m.id > $1 AND m.id <= $2 AND m.created_at > $3 \
             ORDER BY m.id LIMIT $4",
        )
        .bind(cursor)
        .bind(newest)
        .bind(self.services.now() - Duration::hours(FRESH_HOURS))
        .bind(SCAN_LIMIT)
        .fetch_all(conn.conn())
        .await?;
        let mut order: Vec<i64> = Vec::new();
        let mut threads: BTreeMap<i64, Thread> = BTreeMap::new();
        for row in rows {
            let ticket = row.ticket_id;
            match threads.get_mut(&ticket) {
                Some(thread) => {
                    thread.count += 1;
                    thread.last = row;
                }
                None => {
                    order.push(ticket);
                    threads.insert(
                        ticket,
                        Thread {
                            count: 1,
                            last: row,
                        },
                    );
                }
            }
        }
        let mut out = Vec::new();
        for ticket in order.iter().take(TICKETS_MAX) {
            let Some(Thread { count, last }) = threads.get(ticket) else {
                continue;
            };
            let mut lines = vec![
                format!("<b>Ответ в обращении №{ticket}</b>"),
                format!(
                    "Клиент: {}",
                    escape(&client_label(&mut conn, last.client_id).await)
                ),
            ];
            lines.extend(line("Тема", last.subject.as_deref(), 80));
            lines.extend(line("Администратор", last.admin.as_deref(), 120));
            let body = cut(&last.body, BODY_MAX);
            if !body.is_empty() {
                lines.push(format!("«{}»", escape(&body)));
            }
            if *count > 1 {
                lines.push(format!("Сообщений: {count}"));
            }
            out.push(Alert {
                kind,
                html: lines.join("\n"),
                path: format!("/admin/support?ticket={ticket}"),
            });
        }
        if order.len() > TICKETS_MAX {
            out.push(summary(kind, order.len() - TICKETS_MAX));
        }
        drop(conn);
        self.put_state(REPLIES_CURSOR, &serde_json::json!(newest))
            .await?;
        Ok(out)
    }

    async fn module_prizes(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        if !config.route(AlertKind::Prizes).on {
            return Ok(Vec::new());
        }
        let now = self.services.now();
        let offset = self.services.settings().remna_offset();
        let mut tx = self.services.store().begin().await?;
        let rows: Vec<PrizeRow> = sqlx::query_as(
            "WITH due AS (SELECT id FROM ext_module_alerts \
                 WHERE sent_at IS NULL AND created_at > $1 ORDER BY id LIMIT $2 FOR UPDATE SKIP LOCKED), \
             taken AS (UPDATE ext_module_alerts a SET sent_at = $3 FROM due WHERE a.id = due.id \
                 RETURNING a.id, a.event, a.client_id, a.title, a.source, a.note, a.happened_at) \
             SELECT event, client_id, title, source, note, happened_at FROM taken ORDER BY id",
        )
        .bind(now - Duration::hours(FRESH_HOURS))
        .bind(PRIZES_MAX)
        .bind(now)
        .fetch_all(tx.conn())
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let contacts = row.event == "contacts";
            let mut lines = vec![
                if contacts {
                    "<b>Контакты для приза</b>".to_string()
                } else {
                    "<b>Физический приз</b>".to_string()
                },
                format!(
                    "Клиент: {}",
                    escape(&client_label(&mut tx, row.client_id).await)
                ),
            ];
            lines.extend(line("Приз", Some(&row.title), REASON_MAX));
            lines.extend(line("Откуда", row.source.as_deref(), REASON_MAX));
            let note = row.note.as_deref().map(|n| cut(n, NOTICE_MAX));
            if let Some(note) = note.filter(|n| !n.is_empty()) {
                lines.push(if contacts {
                    format!("Контакты: {}", escape(&note))
                } else {
                    escape(&note)
                });
            }
            if now - row.happened_at > Duration::minutes(LATE_MINUTES) {
                lines.push(format!(
                    "Когда: {}",
                    clock_text(row.happened_at, offset, now)
                ));
            }
            out.push(Alert {
                kind: AlertKind::Prizes,
                html: lines.join("\n"),
                path: format!("/admin/clients/{}", row.client_id),
            });
        }
        tx.commit().await?;
        Ok(out)
    }

    async fn contest_prizes(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let Some((cursor, newest)) = self
            .watch_from(
                CONTESTS_CURSOR,
                config.route(AlertKind::Prizes).on,
                "SELECT coalesce(max(id), 0) FROM contest_log",
            )
            .await?
        else {
            return Ok(Vec::new());
        };
        let mut conn = self.services.store().conn().await?;
        let rows: Vec<ContestPrizeRow> = sqlx::query_as(
            "SELECT l.contest_id, c.title, c.prize, (l.details ->> 'client_id')::bigint AS client_id, \
                    (l.details ->> 'place')::integer AS place \
             FROM contest_log l JOIN contests c ON c.id = l.contest_id \
             WHERE l.kind = 'prize_manual' AND l.id > $1 AND l.id <= $2 AND l.created_at > $3 \
             ORDER BY l.id LIMIT $4",
        )
        .bind(cursor)
        .bind(newest)
        .bind(self.services.now() - Duration::hours(FRESH_HOURS))
        .bind(SCAN_LIMIT)
        .fetch_all(conn.conn())
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let place = row.place.and_then(|p| u32::try_from(p).ok());
            let prize = serde_json::from_value::<PrizeConfig>(row.prize)
                .ok()
                .and_then(|config| config.prize_for(place?).map(Prize::label));
            let mut lines = vec!["<b>Приз в конкурсе</b>".to_string()];
            if let Some(client) = row.client_id {
                lines.push(format!(
                    "Клиент: {}",
                    escape(&client_label(&mut conn, client).await)
                ));
            }
            lines.extend(line("Приз", prize.as_deref(), REASON_MAX));
            let contest = escape(&cut(&row.title, 80));
            lines.push(match place {
                Some(place) => format!("Конкурс: «{contest}», место {place}"),
                None => format!("Конкурс: «{contest}»"),
            });
            out.push(Alert {
                kind: AlertKind::Prizes,
                html: lines.join("\n"),
                path: format!("/admin/m/contests/{}", row.contest_id),
            });
        }
        drop(conn);
        self.put_state(CONTESTS_CURSOR, &serde_json::json!(newest))
            .await?;
        Ok(out)
    }
}
