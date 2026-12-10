use super::{SubscriptionOps, actions, app_name, device_title, platform_title, staff_only};
use crate::Actor;
use crate::error::ServiceResult;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::ids::SubscriptionId;
use sn_remnawave::HwidDevice;
use sn_remnawave::webhook::events;
use sn_store::{AuditRecord, Db, RemnaEventRecord, audit_entity};
use std::collections::HashMap;

const SHOWN: usize = 50;
const RECORDS_READ: i64 = 200;
const EVENTS_READ: i64 = 400;
const SAME_REMOVAL_MINUTES: i64 = 10;

const REMOVALS: [&str; 5] = [
    actions::DISCONNECT_DEVICE,
    actions::DISCONNECT_ALL_DEVICES,
    actions::REISSUE_LINK,
    actions::RELEASE_DEVICES,
    actions::CHANGE_LIMITS,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RemovedBy {
    Client,
    Admin,
    Panel,
    Remnawave,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RemovedDeviceView {
    pub at: DateTime<Utc>,
    pub title: String,
    pub platform: Option<String>,
    pub os_version: Option<String>,
    pub app: Option<String>,
    pub added_at: Option<DateTime<Utc>>,
    pub by: RemovedBy,
    pub admin: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DeviceTrace {
    hwid: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    platform: Option<String>,
    #[serde(default)]
    os_version: Option<String>,
    #[serde(default)]
    app: Option<String>,
    #[serde(default)]
    added_at: Option<DateTime<Utc>>,
}

impl From<&HwidDevice> for DeviceTrace {
    fn from(device: &HwidDevice) -> Self {
        DeviceTrace {
            hwid: device.hwid.clone(),
            title: Some(device_title(device)),
            platform: device.platform.clone(),
            os_version: device.os_version.clone(),
            app: app_name(device.user_agent.as_deref()),
            added_at: Some(device.created_at),
        }
    }
}

impl DeviceTrace {
    fn bare(hwid: &str) -> Self {
        DeviceTrace {
            hwid: hwid.to_string(),
            title: None,
            platform: None,
            os_version: None,
            app: None,
            added_at: None,
        }
    }

    fn all(count: u64) -> Self {
        DeviceTrace {
            title: Some(format!("Все устройства: {count}")),
            ..DeviceTrace::bare("")
        }
    }

    fn fill(&mut self, device: &HwidDevice) {
        let known = DeviceTrace::from(device);
        self.title = self.title.take().or(known.title);
        self.platform = self.platform.take().or(known.platform);
        self.os_version = self.os_version.take().or(known.os_version);
        self.app = self.app.take().or(known.app);
        self.added_at = self.added_at.or(known.added_at);
    }
}

pub(super) fn traces(devices: &[HwidDevice]) -> Vec<DeviceTrace> {
    devices.iter().map(DeviceTrace::from).collect()
}

struct Removal {
    at: DateTime<Utc>,
    trace: DeviceTrace,
    by: RemovedBy,
    admin: Option<i64>,
    seen_by_remnawave: bool,
}

struct Sweep {
    at: DateTime<Utc>,
    by: RemovedBy,
    admin: Option<i64>,
    unlisted: Option<u64>,
}

struct Seen {
    at: DateTime<Utc>,
    device: HwidDevice,
}

fn recorded_devices(record: &AuditRecord) -> Vec<DeviceTrace> {
    let details = &record.details;
    if record.action == actions::DISCONNECT_DEVICE {
        return serde_json::from_value(details.clone())
            .map(|trace| vec![trace])
            .unwrap_or_default();
    }
    if let Some(list) = details.get("disconnected") {
        return serde_json::from_value(list.clone()).unwrap_or_default();
    }
    let hwids: Vec<String> = details
        .get("removed_devices")
        .and_then(|list| serde_json::from_value(list.clone()).ok())
        .unwrap_or_default();
    hwids.iter().map(|hwid| DeviceTrace::bare(hwid)).collect()
}

fn author(record: &AuditRecord) -> (RemovedBy, Option<i64>) {
    match record.actor_kind.as_str() {
        "admin" => (RemovedBy::Admin, record.actor_id),
        "client" => (RemovedBy::Client, None),
        _ => (RemovedBy::Panel, None),
    }
}

fn removals_of(record: &AuditRecord) -> Vec<Removal> {
    let (by, admin) = author(record);
    recorded_devices(record)
        .into_iter()
        .map(|trace| Removal {
            at: record.created_at,
            trace,
            by,
            admin,
            seen_by_remnawave: false,
        })
        .collect()
}

fn sweep_of(record: &AuditRecord) -> Option<Sweep> {
    let details = &record.details;
    let whole = [actions::DISCONNECT_ALL_DEVICES, actions::REISSUE_LINK];
    let listed = details["disconnected"].as_array();
    if !whole.contains(&record.action.as_str())
        || details["devices_removed"] != true
        || listed.is_some_and(|list| !list.is_empty())
    {
        return None;
    }
    let (by, admin) = author(record);
    Some(Sweep {
        at: record.created_at,
        by,
        admin,
        unlisted: details["devices_before"]
            .as_u64()
            .filter(|count| listed.is_none() && *count > 0),
    })
}

fn seen(record: &RemnaEventRecord) -> Option<Seen> {
    let device = record.payload.get("data")?.get("hwidUserDevice")?;
    Some(Seen {
        at: record.occurred_at,
        device: serde_json::from_value(device.clone()).ok()?,
    })
}

fn history(records: &[AuditRecord], events: &[RemnaEventRecord]) -> Vec<Removal> {
    let mut removals: Vec<Removal> = records.iter().flat_map(removals_of).collect();
    let mut sweeps: Vec<Sweep> = records.iter().filter_map(sweep_of).collect();
    let of = |name: &str| {
        events
            .iter()
            .filter(|event| event.event == name)
            .filter_map(seen)
            .collect::<Vec<Seen>>()
    };
    let window = Duration::minutes(SAME_REMOVAL_MINUTES);
    for gone in of(events::HWID_DELETED) {
        let known = removals
            .iter_mut()
            .filter(|removal| {
                !removal.seen_by_remnawave
                    && removal.trace.hwid == gone.device.hwid
                    && (removal.at - gone.at).abs() <= window
            })
            .min_by_key(|removal| (removal.at - gone.at).abs());
        match known {
            Some(removal) => {
                removal.seen_by_remnawave = true;
                removal.trace.fill(&gone.device);
            }
            None => {
                let sweep = sweeps
                    .iter_mut()
                    .filter(|sweep| (sweep.at - gone.at).abs() <= window)
                    .min_by_key(|sweep| (sweep.at - gone.at).abs());
                let (by, admin) = match sweep {
                    Some(sweep) => {
                        sweep.unlisted = None;
                        (sweep.by, sweep.admin)
                    }
                    None => (RemovedBy::Remnawave, None),
                };
                removals.push(Removal {
                    at: gone.at,
                    trace: DeviceTrace::from(&gone.device),
                    by,
                    admin,
                    seen_by_remnawave: true,
                });
            }
        }
    }
    for sweep in sweeps {
        if let Some(count) = sweep.unlisted {
            removals.push(Removal {
                at: sweep.at,
                trace: DeviceTrace::all(count),
                by: sweep.by,
                admin: sweep.admin,
                seen_by_remnawave: false,
            });
        }
    }
    let added = of(events::HWID_ADDED);
    for removal in removals.iter_mut().filter(|r| r.trace.title.is_none()) {
        let last = added
            .iter()
            .filter(|seen| seen.device.hwid == removal.trace.hwid && seen.at <= removal.at)
            .max_by_key(|seen| seen.at);
        if let Some(last) = last {
            removal.trace.fill(&last.device);
        }
    }
    removals.sort_by(|a, b| b.at.cmp(&a.at));
    removals.truncate(SHOWN);
    removals
}

impl SubscriptionOps<'_> {
    pub async fn removed_devices(
        &self,
        id: SubscriptionId,
        actor: Actor,
    ) -> ServiceResult<Vec<RemovedDeviceView>> {
        let subscription = self.owned(id, actor).await?;
        staff_only(actor)?;
        let mut conn = self.services.store().conn().await?;
        let records = conn
            .audit()
            .entity_actions(audit_entity::SUBSCRIPTION, id.0, &REMOVALS, RECORDS_READ)
            .await?;
        let events = match &subscription.remna {
            Some(link) => {
                conn.remna_events()
                    .for_subject(
                        "user",
                        &link.user_id.to_string(),
                        &[events::HWID_DELETED, events::HWID_ADDED],
                        EVENTS_READ,
                    )
                    .await?
            }
            None => Vec::new(),
        };
        let removals = history(&records, &events);
        let admins: HashMap<i64, String> = if removals.iter().any(|r| r.admin.is_some()) {
            conn.admins()
                .list()
                .await?
                .into_iter()
                .map(|admin| (admin.id.0, admin.email))
                .collect()
        } else {
            HashMap::new()
        };
        Ok(removals
            .into_iter()
            .map(|removal| RemovedDeviceView {
                at: removal.at,
                title: removal
                    .trace
                    .title
                    .unwrap_or_else(|| platform_title(removal.trace.platform.as_deref())),
                platform: removal.trace.platform,
                os_version: removal.trace.os_version,
                app: removal.trace.app,
                added_at: removal.trace.added_at,
                by: removal.by,
                admin: removal.admin.and_then(|id| admins.get(&id).cloned()),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{ADMIN, Env, env};
    use super::*;
    use crate::remna_journal;
    use serde_json::{Value, json};
    use sn_domain::ids::RemnaUserId;
    use sn_remnawave::fake::{sample_device, sample_user, webhook_body};
    use sn_remnawave::webhook::{scopes, sign};

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    fn record(actor: &str, action: &str, at: DateTime<Utc>, details: Value) -> AuditRecord {
        AuditRecord {
            id: 1,
            actor_kind: actor.into(),
            actor_id: Some(7),
            action: action.into(),
            entity_kind: Some(audit_entity::SUBSCRIPTION.into()),
            entity_id: Some(1),
            details,
            created_at: at,
            ext_module: None,
        }
    }

    fn event(name: &str, hwid: &str, at: DateTime<Utc>) -> RemnaEventRecord {
        let device = sample_device(RemnaUserId(1), hwid, at - Duration::days(30));
        RemnaEventRecord {
            id: 1,
            scope: scopes::USER_HWID_DEVICES.into(),
            event: name.into(),
            occurred_at: at,
            subject_kind: Some("user".into()),
            subject_id: Some("1".into()),
            payload: json!({ "data": { "hwidUserDevice": device } }),
            received_at: at,
            processed_at: None,
        }
    }

    fn rows(removals: &[Removal]) -> Vec<(&str, RemovedBy)> {
        removals
            .iter()
            .map(|removal| (removal.trace.hwid.as_str(), removal.by))
            .collect()
    }

    #[test]
    fn отключение_панелью_и_событие_remnawave_складываются_в_одну_строку() {
        let now = Utc::now();
        let records = [record(
            "client",
            actions::DISCONNECT_DEVICE,
            now,
            json!({ "hwid": "hw-1", "title": "Телефон", "platform": "iOS" }),
        )];
        let events = [
            event(events::HWID_DELETED, "hw-1", now - Duration::seconds(2)),
            event(events::HWID_DELETED, "hw-2", now - Duration::hours(3)),
        ];
        let removals = history(&records, &events);
        assert_eq!(
            rows(&removals),
            vec![("hw-1", RemovedBy::Client), ("hw-2", RemovedBy::Remnawave)]
        );
        assert_eq!(removals[0].trace.title.as_deref(), Some("Телефон"));
        assert_eq!(removals[0].trace.os_version.as_deref(), Some("18.1"));
        assert_eq!(removals[1].trace.title.as_deref(), Some("iPhone 15 Pro"));
    }

    #[test]
    fn повторное_отключение_того_же_устройства_остаётся_отдельной_строкой() {
        let now = Utc::now();
        let month = now - Duration::days(30);
        let details = json!({ "hwid": "hw-1", "title": "Телефон" });
        let records = [
            record("admin", actions::DISCONNECT_DEVICE, now, details.clone()),
            record("client", actions::DISCONNECT_DEVICE, month, details),
        ];
        let events = [
            event(events::HWID_DELETED, "hw-1", now),
            event(events::HWID_DELETED, "hw-1", now - Duration::hours(1)),
            event(events::HWID_DELETED, "hw-1", month),
        ];
        assert_eq!(
            rows(&history(&records, &events)),
            vec![
                ("hw-1", RemovedBy::Admin),
                ("hw-1", RemovedBy::Remnawave),
                ("hw-1", RemovedBy::Client),
            ]
        );
    }

    #[test]
    fn записи_прежних_версий_тоже_попадают_в_историю() {
        let now = Utc::now();
        let hour = Duration::hours(1);
        let records = [
            record(
                "admin",
                actions::DISCONNECT_ALL_DEVICES,
                now,
                json!({ "devices_before": 3, "devices_removed": true }),
            ),
            record(
                "admin",
                actions::DISCONNECT_ALL_DEVICES,
                now - hour,
                json!({ "devices_before": 0, "devices_removed": true }),
            ),
            record(
                "admin",
                actions::DISCONNECT_ALL_DEVICES,
                now - hour * 2,
                json!({ "devices_before": 2, "devices_removed": false }),
            ),
            record(
                "system",
                actions::RELEASE_DEVICES,
                now - hour * 3,
                json!({ "removed_devices": ["hw-5", "hw-6"] }),
            ),
            record(
                "client",
                actions::REISSUE_LINK,
                now - hour * 4,
                json!({ "devices_removed": true }),
            ),
            record(
                "admin",
                actions::CHANGE_LIMITS,
                now - hour * 5,
                json!({ "removed_devices": [] }),
            ),
        ];
        let events = [event(events::HWID_ADDED, "hw-5", now - Duration::days(9))];
        let removals = history(&records, &events);
        assert_eq!(
            rows(&removals),
            vec![
                ("", RemovedBy::Admin),
                ("hw-5", RemovedBy::Panel),
                ("hw-6", RemovedBy::Panel),
            ]
        );
        assert_eq!(
            removals[0].trace.title.as_deref(),
            Some("Все устройства: 3")
        );
        assert_eq!(removals[1].trace.title.as_deref(), Some("iPhone 15 Pro"));
        assert_eq!(removals[2].trace.title, None);
    }

    #[test]
    fn отключение_всех_устройств_не_двоится_с_событиями_remnawave() {
        let now = Utc::now();
        let second = Duration::seconds(1);
        let day = Duration::days(1);
        let records = [
            record(
                "admin",
                actions::DISCONNECT_ALL_DEVICES,
                now,
                json!({ "devices_before": 2, "devices_removed": true }),
            ),
            record(
                "client",
                actions::REISSUE_LINK,
                now - day,
                json!({ "devices_removed": true }),
            ),
            record(
                "admin",
                actions::DISCONNECT_ALL_DEVICES,
                now - day * 2,
                json!({
                    "devices_before": 4,
                    "devices_removed": true,
                    "disconnected": [{ "hwid": "hw-4", "title": "Телефон" }],
                }),
            ),
        ];
        let events = [
            event(events::HWID_DELETED, "hw-1", now - second),
            event(events::HWID_DELETED, "hw-2", now - second * 2),
            event(events::HWID_DELETED, "hw-3", now - day),
            event(events::HWID_DELETED, "hw-4", now - day * 2),
            event(events::HWID_DELETED, "hw-5", now - day * 2 - second),
            event(events::HWID_DELETED, "hw-6", now - day * 5),
        ];
        assert_eq!(
            rows(&history(&records, &events)),
            vec![
                ("hw-1", RemovedBy::Admin),
                ("hw-2", RemovedBy::Admin),
                ("hw-3", RemovedBy::Client),
                ("hw-4", RemovedBy::Admin),
                ("hw-5", RemovedBy::Remnawave),
                ("hw-6", RemovedBy::Remnawave),
            ]
        );
    }

    async fn deliver(env: &Env, hwid: &str) {
        let body = webhook_body(
            scopes::USER_HWID_DEVICES,
            events::HWID_DELETED,
            Utc::now(),
            json!({
                "user": sample_user(1, "sn_gone"),
                "hwidUserDevice": sample_device(RemnaUserId(1), hwid, Utc::now()),
            }),
        );
        env.services.set_remna_webhook_secret(Some(SECRET.into()));
        env.services
            .remna_sync()
            .accept_webhook(Some(&sign(SECRET, &body)), &body)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn история_отключений_собирается_из_журнала_и_событий_remnawave() {
        let Some(env) = env().await else { return };
        let client = env.client().await;
        for hwid in ["hw-1", "hw-2", "hw-3"] {
            env.fake.add_device(sample_device(
                RemnaUserId(1),
                hwid,
                Utc::now() - Duration::days(20),
            ));
        }
        let subscription = env.linked(client.id, sample_user(1, "sn_gone")).await;
        let ops = env.services.subscriptions();
        let own = Actor::Client(client.id);
        assert!(
            ops.removed_devices(subscription.id, ADMIN)
                .await
                .unwrap()
                .is_empty()
        );
        ops.disconnect_device(subscription.id, "hw-1", own)
            .await
            .unwrap();
        deliver(&env, "hw-1").await;
        deliver(&env, "hw-9").await;
        ops.disconnect_all_devices(subscription.id, ADMIN)
            .await
            .unwrap();
        let list = ops.removed_devices(subscription.id, ADMIN).await.unwrap();
        let by = |by: RemovedBy| list.iter().filter(|row| row.by == by).count();
        assert_eq!(list.len(), 4);
        assert_eq!(by(RemovedBy::Admin), 2);
        assert_eq!(by(RemovedBy::Client), 1);
        assert_eq!(by(RemovedBy::Remnawave), 1);
        assert!(list.iter().all(|row| row.title == "iPhone 15 Pro"
            && row.os_version.as_deref() == Some("18.1")
            && row.app.as_deref() == Some("Happ 3.2")
            && row.added_at.is_some()));
        assert!(list.windows(2).all(|pair| pair[0].at >= pair[1].at));
        let err = ops.removed_devices(subscription.id, own).await.unwrap_err();
        assert_eq!(err.code(), "auth.forbidden");
        env.finish().await;
    }

    #[tokio::test]
    async fn чистка_адресов_не_меняет_историю_отключений() {
        let Some(env) = env().await else { return };
        let client = env.client().await;
        let subscription = env.linked(client.id, sample_user(1, "sn_gone")).await;
        for hwid in ["hw-1", "hw-2"] {
            deliver(&env, hwid).await;
        }
        let pool = env.services.store().pool();
        sqlx::query(
            "UPDATE remna_events SET payload = \
             jsonb_set(payload, '{data,hwidUserDevice,requestIp}', '\"203.0.113.7\"')",
        )
        .execute(pool)
        .await
        .unwrap();
        let ops = env.services.subscriptions();
        let before = ops.removed_devices(subscription.id, ADMIN).await.unwrap();
        assert_eq!(before.len(), 2);
        let run = remna_journal::sweep(&env.services, 1, std::time::Duration::from_secs(60))
            .await
            .unwrap();
        assert_eq!(run.scrubbed, 2);
        let left: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM remna_events WHERE payload::text LIKE '%203.0.113.7%'",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(left, 0);
        assert_eq!(
            ops.removed_devices(subscription.id, ADMIN).await.unwrap(),
            before
        );
        env.finish().await;
    }
}
