use super::*;
use crate::catalog::antishare::measure_store;
use crate::catalog::antishare::measures::{
    Measures, Past, SETTINGS_KEY, Step, TEMPLATE_RESUMED, TEMPLATE_SUSPENDED, TEMPLATE_WARNING,
    TRIES_MAX, take_halt,
};
use chrono::{Duration, Timelike};

const DAY: i64 = 24 * 60;

fn body(change: Value) -> Value {
    let mut out = json!({
        "score": 80, "warn": false, "drop": false, "suspend": false, "hours": 24,
        "pause_hours": 24, "spare_paying": false, "hourly": 20, "confirmed": true,
    });
    for (key, value) in change.as_object().unwrap() {
        out[key] = value.clone();
    }
    out
}

async fn sharing(panel: &Panel, times: usize, people: &[Person]) {
    let homes: Vec<Vec<String>> = people
        .iter()
        .map(|person| {
            (1..=4)
                .map(|k| format!("2001:db8:{:x}::1", person.user * 16 + k))
                .collect()
        })
        .collect();
    let refs: Vec<Vec<&str>> = homes
        .iter()
        .map(|list| list.iter().map(String::as_str).collect())
        .collect();
    let seen: Vec<(Person, &[&str])> = people
        .iter()
        .zip(&refs)
        .map(|(person, list)| (*person, list.as_slice()))
        .collect();
    panel.rounds(times, &seen).await;
}

fn told(panel: &Panel) -> Vec<(i64, String)> {
    let mut told: Vec<(i64, String)> =
        std::mem::take(&mut panel.core.asked.lock().unwrap().notices)
            .into_iter()
            .map(|(client, template, _)| (client, template))
            .collect();
    told.sort();
    told
}

fn said(person: Person, template: &str) -> (i64, String) {
    (person.client.0, template.to_string())
}

impl Panel {
    async fn put(&self, change: Value) -> (StatusCode, Value) {
        self.ask("PUT", "/measures", Some(body(change))).await
    }

    async fn set(&self, change: Value) -> Value {
        let (status, answer) = self.put(change).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        answer
    }

    async fn run(&self, sql: &str) {
        let mut conn = self.db.store.conn().await.unwrap();
        sqlx::query(sql).execute(conn.conn()).await.unwrap();
    }

    async fn switch(&self, on: bool) {
        self.core.enabled.store(on, Ordering::SeqCst);
        let mut conn = self.db.store.conn().await.unwrap();
        conn.modules()
            .set_enabled(ModuleId::Antishare.as_str(), on, None)
            .await
            .unwrap();
    }

    async fn automations(&self, on: bool, config: Value) {
        let mut conn = self.db.store.conn().await.unwrap();
        sqlx::query(
            "INSERT INTO module_states (module, enabled, config) VALUES ('automations', $1, $2) \
             ON CONFLICT (module) DO UPDATE SET enabled = EXCLUDED.enabled, config = EXCLUDED.config",
        )
        .bind(on)
        .bind(config)
        .execute(conn.conn())
        .await
        .unwrap();
    }

    async fn trial(&self) -> Person {
        let owner = client(&self.db.store).await;
        self.own(owner, "trial", Some(1)).await
    }

    fn asked<T>(&self, read: impl Fn(&Asked) -> T) -> T {
        read(&self.core.asked.lock().unwrap())
    }

    async fn untouched(&self) {
        let calm = self.asked(|asked| {
            asked.notices.is_empty()
                && asked.messages.is_empty()
                && asked.dropped.is_empty()
                && asked.suspended.is_empty()
                && asked.resumed.is_empty()
        });
        assert!(calm);
        for table in ["antishare_measures", "jobs"] {
            let sql = format!("SELECT count(*) FROM {table}");
            assert_eq!(self.count(&sql).await, 0, "{table}");
        }
    }

    async fn actions(&self, action: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM audit_log WHERE action = '{action}'");
        self.count(&sql).await
    }
}

async fn suspended() -> Option<(Panel, Person, i64)> {
    let panel = panel().await?;
    let person = panel.paid(1).await;
    sharing(&panel, 3, &[person]).await;
    panel.set(json!({ "suspend": true })).await;
    sharing(&panel, 1, &[person]).await;
    assert_eq!(panel.asked(|a| a.suspended.clone()), [person.id]);
    assert_eq!(told(&panel), [said(person, TEMPLATE_SUSPENDED)]);
    let id = panel.count("SELECT max(id) FROM antishare_measures").await;
    Some((panel, person, id))
}

#[test]
fn лестница_поднимается_по_ступеням_и_не_спешит() {
    let now = Utc::now();
    let ago = |hours: i64| Some(now - Duration::hours(hours));
    let steps = |warn, drop, suspend| Measures {
        warn,
        drop,
        suspend,
        ..Measures::default()
    };
    let past = |warned, dropped, suspended| Past {
        warned,
        dropped,
        suspended,
        failed: None,
    };
    let all = steps(true, true, true);
    let month = 30 * 24;
    for (n, (measures, past, next)) in [
        (Measures::default(), past(None, None, None), None),
        (all, past(None, None, None), Some(Step::Warn)),
        (all, past(ago(23), None, None), None),
        (all, past(ago(24), None, None), Some(Step::Drop)),
        (all, past(ago(48), ago(23), None), None),
        (all, past(ago(48), ago(24), None), Some(Step::Suspend)),
        (all, past(ago(72), ago(48), ago(23)), None),
        (all, past(ago(72), ago(48), ago(24)), Some(Step::Suspend)),
        (all, past(ago(month), None, None), Some(Step::Warn)),
        (all, past(None, ago(1), None), None),
        (
            steps(true, false, true),
            past(ago(24), None, None),
            Some(Step::Suspend),
        ),
        (
            steps(false, true, false),
            past(None, ago(24), None),
            Some(Step::Drop),
        ),
        (steps(false, false, true), past(ago(1), None, None), None),
        (
            steps(false, false, true),
            past(None, None, None),
            Some(Step::Suspend),
        ),
        (steps(true, false, false), past(ago(48), None, None), None),
        (
            steps(true, false, false),
            past(ago(7 * 24), None, None),
            Some(Step::Warn),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(measures.next(&past, now), next, "{n}");
    }
    let after_failure = |hours| Past {
        failed: ago(hours),
        ..Past::default()
    };
    assert_eq!(all.next(&after_failure(23), now), None);
    assert_eq!(all.next(&after_failure(24), now), Some(Step::Warn));
    let patient = Measures {
        pause_hours: 72,
        ..all
    };
    assert_eq!(patient.next(&past(ago(71), None, None), now), None);
    assert_eq!(
        patient.next(&past(ago(72), None, None), now),
        Some(Step::Drop)
    );
}

#[test]
fn ужесточением_считается_всё_что_заденет_новых_клиентов() {
    let usual = Measures::default();
    let warn = Measures {
        warn: true,
        ..usual
    };
    assert!(warn.stricter(&usual));
    assert!(!usual.stricter(&warn));
    for (change, strict) in [
        (Measures { drop: true, ..warn }, true),
        (Measures { score: 75, ..warn }, true),
        (Measures { score: 85, ..warn }, false),
        (
            Measures {
                spare_paying: false,
                ..warn
            },
            true,
        ),
        (Measures { hours: 48, ..warn }, false),
        (
            Measures {
                warn: false,
                suspend: true,
                ..warn
            },
            true,
        ),
        (
            Measures {
                warn: false,
                spare_paying: false,
                score: 50,
                ..warn
            },
            false,
        ),
    ] {
        assert_eq!(change.stricter(&warn), strict, "{change:?}");
    }
}

#[tokio::test]
async fn без_включённых_мер_клиентов_никто_не_трогает() {
    let Some(panel) = panel().await else { return };
    let (person, trial) = (panel.paid(1).await, panel.trial().await);
    sharing(&panel, 12, &[person, trial]).await;
    panel.task(LIFT_TASK).await;
    assert_eq!(panel.listed().await.len(), 2);
    panel.untouched().await;
    for broken in [json!("да"), json!({ "warn": "да" }), json!([]), json!(null)] {
        let mut conn = panel.db.store.conn().await.unwrap();
        conn.settings()
            .set(SETTINGS_KEY, &broken, None)
            .await
            .unwrap();
        assert!(!Measures::load(&mut conn).await.unwrap().any(), "{broken}");
    }
    panel
        .set(json!({ "warn": true, "drop": true, "suspend": true, "score": 95 }))
        .await;
    panel.switch(false).await;
    panel.task(LIFT_TASK).await;
    panel.switch(true).await;
    let state = panel.get("/measures").await;
    for step in ["warn", "drop", "suspend"] {
        assert_eq!(state[step], false, "{step}");
    }
    sharing(&panel, 4, &[person, trial]).await;
    panel.untouched().await;
    panel.done().await;
}

#[tokio::test]
async fn мера_включается_только_с_подтверждением() {
    let Some(panel) = panel().await else { return };
    let refused = async |change: Value| {
        let (status, answer) = panel.put(change).await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert_eq!(answer["error"]["code"], "antishare.confirm_required");
    };
    let quiet = |mut change: Value| {
        change["confirmed"] = json!(false);
        change
    };
    refused(quiet(json!({ "warn": true }))).await;
    assert_eq!(panel.get("/measures").await["warn"], false);
    assert_eq!(panel.actions("antishare.measures").await, 0);

    panel.set(json!({ "warn": true, "score": 90 })).await;
    panel.set(quiet(json!({ "warn": true, "score": 90 }))).await;
    assert_eq!(panel.actions("antishare.measures").await, 1);
    panel
        .set(quiet(
            json!({ "warn": true, "score": 90, "spare_paying": true }),
        ))
        .await;
    panel
        .set(quiet(json!({
            "warn": true, "score": 95, "spare_paying": true, "hours": 72, "pause_hours": 48, "hourly": 5
        })))
        .await;
    for change in [
        json!({ "warn": true, "score": 90, "spare_paying": true }),
        json!({ "warn": true, "score": 95, "spare_paying": false }),
        json!({ "warn": true, "drop": true, "score": 95, "spare_paying": true }),
        json!({ "suspend": true, "score": 95, "spare_paying": true }),
    ] {
        refused(quiet(change)).await;
    }
    panel
        .set(quiet(json!({ "score": 50, "spare_paying": false })))
        .await;
    assert_eq!(panel.actions("antishare.measures").await, 4);
    let journal: Value = {
        let mut conn = panel.db.store.conn().await.unwrap();
        sqlx::query_scalar(
            "SELECT details FROM audit_log WHERE action = 'antishare.measures' ORDER BY id LIMIT 1",
        )
        .fetch_one(conn.conn())
        .await
        .unwrap()
    };
    assert_eq!(journal["from"]["warn"], "выключено");
    assert_eq!(journal["to"]["warn"], "включено");
    assert_eq!(journal["to"]["score"], 90);

    for wrong in [
        json!({ "score": 45 }),
        json!({ "score": 100 }),
        json!({ "hours": 0 }),
        json!({ "hours": 721 }),
        json!({ "pause_hours": 0 }),
        json!({ "pause_hours": 169 }),
        json!({ "hourly": 0 }),
        json!({ "hourly": 501 }),
    ] {
        let (status, _) = panel.put(wrong.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{wrong}");
    }
    panel.untouched().await;
    panel.done().await;
}

#[tokio::test]
async fn предпросмотр_называет_тех_кого_мера_заденет() {
    let Some(panel) = panel().await else { return };
    let (person, trial) = (panel.paid(1).await, panel.trial().await);
    sharing(&panel, 3, &[person, trial]).await;
    let ask = async |change: Value| {
        let (status, answer) = panel
            .ask("POST", "/measures/preview", Some(body(change)))
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        (
            answer["confirm"].as_bool().unwrap(),
            ["now", "now_paying", "month", "month_paying"].map(|key| answer[key].as_i64().unwrap()),
            answer["clients"].as_array().unwrap().len(),
        )
    };
    assert_eq!(ask(json!({})).await, (false, [0, 0, 2, 1], 0));
    assert_eq!(ask(json!({ "warn": true })).await, (true, [2, 1, 2, 1], 2));
    assert_eq!(
        ask(json!({ "suspend": true, "spare_paying": true })).await,
        (true, [1, 0, 1, 0], 1)
    );
    assert_eq!(
        ask(json!({ "warn": true, "score": 90 })).await,
        (true, [0, 0, 0, 0], 0)
    );
    let (status, _) = panel
        .ask(
            "POST",
            "/measures/preview",
            Some(body(json!({ "score": 10 }))),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    panel.untouched().await;
    assert_eq!(panel.count("SELECT count(*) FROM audit_log").await, 0);

    panel.set(json!({ "warn": true })).await;
    assert_eq!(
        ask(json!({ "warn": true, "drop": true })).await,
        (true, [0, 0, 2, 1], 0)
    );
    let state = panel.get("/measures").await;
    let month = state["month"].as_array().unwrap();
    assert_eq!(month.len(), 10);
    assert_eq!(
        month[0],
        json!({ "threshold": 50, "clients": 2, "paying": 1 })
    );
    assert_eq!(
        month[9],
        json!({ "threshold": 95, "clients": 0, "paying": 0 })
    );
    assert_eq!(
        (&state["score"], &state["halted_at"]),
        (&json!(80), &Value::Null)
    );
    panel.done().await;
}

#[tokio::test]
async fn меры_идут_по_лестнице_и_доступ_возвращается_сам() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel
        .set(json!({ "warn": true, "drop": true, "suspend": true }))
        .await;
    sharing(&panel, 2, &[person]).await;
    panel.untouched().await;
    sharing(&panel, 1, &[person]).await;
    assert_eq!(told(&panel), [said(person, TEMPLATE_WARNING)]);
    assert!(panel.listed().await.is_empty());
    let done = panel.get("/cases?state=done").await;
    let case = &done["items"][0];
    assert_eq!(case["decision"], "measured");
    assert_eq!(case["measure"]["step"], "warn");
    assert_eq!(case["measure"]["until"], Value::Null);
    assert!(case["warned_at"].is_string());
    assert_eq!(panel.actions("antishare.auto_warned").await, 1);

    sharing(&panel, 24, &[person]).await;
    assert!(told(&panel).is_empty());
    panel.later(DAY);
    sharing(&panel, 2, &[person]).await;
    assert!(panel.asked(|a| a.dropped.is_empty()));
    sharing(&panel, 2, &[person]).await;
    assert_eq!(panel.asked(|a| a.dropped.clone()), [person.id]);
    assert!(told(&panel).is_empty());

    panel.later(DAY);
    sharing(&panel, 4, &[person]).await;
    assert_eq!(panel.asked(|a| a.suspended.clone()), [person.id]);
    {
        let mut asked = panel.core.asked.lock().unwrap();
        let (client, template, params) = asked.notices.remove(0);
        assert_eq!((client, template), said(person, TEMPLATE_SUSPENDED));
        assert!(!params["until"].as_str().unwrap().is_empty());
        assert!(params["until_at"].is_string());
        assert_eq!(params["also_mail"], true);
        assert!(asked.notices.is_empty());
    }
    assert_eq!(panel.get("/measures").await["suspended"], 1);
    let shown = panel.get(&format!("/clients/{}", person.client)).await;
    let measure = panel.count("SELECT max(id) FROM antishare_measures").await;
    assert_eq!(shown["suspended"][0]["id"], measure);
    assert_eq!(shown["suspended"][0]["subscription_id"], person.id);
    assert!(shown["suspended"][0]["until"].is_string());
    let case = panel.get(&format!("/cases/{}", person.id)).await;
    assert_eq!(case["measure"]["step"], "suspend");
    assert!(case["measure"]["until"].is_string());

    panel.later(23 * 60);
    panel.task(LIFT_TASK).await;
    assert!(panel.asked(|a| a.resumed.is_empty()));
    panel.later(61);
    panel.task(LIFT_TASK).await;
    panel.task(LIFT_TASK).await;
    assert_eq!(panel.asked(|a| a.resumed.clone()), [person.id]);
    assert_eq!(told(&panel), [said(person, TEMPLATE_RESUMED)]);
    assert_eq!(panel.get("/measures").await["suspended"], 0);

    sharing(&panel, 4, &[person]).await;
    assert_eq!(panel.listed().await.len(), 1);
    panel.later(22 * 60);
    sharing(&panel, 4, &[person]).await;
    assert_eq!(panel.asked(|a| a.suspended.len()), 1);
    panel.later(2 * 60);
    sharing(&panel, 4, &[person]).await;
    assert_eq!(panel.asked(|a| a.suspended.clone()), [person.id, person.id]);
    assert_eq!(
        panel.count("SELECT count(*) FROM antishare_measures").await,
        4
    );
    panel.done().await;
}

#[tokio::test]
async fn платящих_по_умолчанию_не_трогаем() {
    let Some(panel) = panel().await else { return };
    assert_eq!(panel.get("/measures").await["spare_paying"], true);
    let (person, trial) = (panel.paid(1).await, panel.trial().await);
    panel
        .set(json!({ "warn": true, "spare_paying": true }))
        .await;
    sharing(&panel, 6, &[person, trial]).await;
    assert_eq!(told(&panel), [said(trial, TEMPLATE_WARNING)]);
    assert_eq!(panel.listed().await, [(person.id, 85)]);
    panel.done().await;
}

#[tokio::test]
async fn к_мере_ведут_только_лишние_сети_и_две_страны() {
    let Some(panel) = panel().await else { return };
    let now = panel.now();
    let mut people = Vec::new();
    for (kind, details, ended) in [
        ("networks", "{}", now),
        ("countries", r#"{"over": true}"#, now),
        ("countries", r#"{"over": false}"#, now),
        ("countries", "{}", now),
        ("device", r#"{"clients": 9}"#, now),
        ("travel", r#"{"limit": 1}"#, now),
        ("hosting", "{}", now),
        ("networks", "{}", now - Duration::minutes(5)),
    ] {
        let person = panel.paid(1).await;
        panel
            .run(&format!(
                "INSERT INTO antishare_cases (subscription_id, score, first_at, last_at) \
                 VALUES ({}, 95, '{now}', '{now}')",
                person.id
            ))
            .await;
        panel
            .run(&format!(
                "INSERT INTO antishare_episodes (subscription_id, kind, details, started_at, ended_at) \
                 VALUES ({}, '{kind}', '{details}', '{ended}', '{ended}')",
                person.id
            ))
            .await;
        people.push(person.id);
    }
    let mut conn = panel.db.store.conn().await.unwrap();
    let found: Vec<i64> = measure_store::targets(&mut conn, 80, now - Duration::seconds(1))
        .await
        .unwrap()
        .into_iter()
        .map(|target| target.subscription_id)
        .collect();
    assert_eq!(found, people[..2]);
    drop(conn);
    panel.done().await;
}

#[tokio::test]
async fn меры_касаются_только_явных_нарушителей() {
    let Some(panel) = panel().await else { return };
    let control = panel.paid(1).await;
    let mut spared = Vec::new();
    for _ in 0..6 {
        spared.push(panel.paid(1).await);
    }
    let weak = panel.paid(1).await;
    let mut phones = Vec::new();
    for _ in 0..5 {
        phones.push(panel.paid(1).await);
    }
    *panel.core.devices.lock().unwrap() = Ok(phones
        .iter()
        .map(|person| device(*person, "bbbb-2222-shared-device"))
        .collect());
    let home: Vec<(Person, &[&str])> = phones
        .iter()
        .map(|person| (*person, &["198.51.100.77"][..]))
        .collect();
    panel.rounds(1, &home).await;
    panel.task(DEVICES_TASK).await;
    sharing(&panel, 3, &spared).await;
    panel
        .rounds(
            3,
            &[(weak, &["192.0.2.20", "198.51.100.20", "203.0.113.220"])],
        )
        .await;
    assert_eq!(panel.listed().await.len(), 12);
    let [skipped, dismissed, warned, limited, blocked, listed] = spared[..] else {
        unreachable!()
    };
    panel
        .post("/skips", json!({ "client_id": skipped.client.0 }))
        .await;
    panel
        .post(
            &format!("/cases/{}/dismiss", dismissed.id),
            json!({ "days": 30 }),
        )
        .await;
    panel
        .post(
            &format!("/cases/{}/warn", warned.id),
            json!({ "text": "Проверьте доступ" }),
        )
        .await;
    panel
        .run(&format!(
            "UPDATE subscriptions SET status = 'limited' WHERE id = {}",
            limited.id
        ))
        .await;
    panel
        .run(&format!(
            "UPDATE clients SET status = 'blocked' WHERE id = {}",
            blocked.client
        ))
        .await;
    panel
        .automations(false, json!({ "skip": format!("№{}", listed.client) }))
        .await;
    panel
        .set(json!({ "warn": true, "drop": true, "suspend": true, "score": 70 }))
        .await;
    let mut everyone = spared.clone();
    everyone.push(control);
    sharing(&panel, 6, &everyone).await;
    assert_eq!(told(&panel), [said(control, TEMPLATE_WARNING)]);
    assert!(panel.asked(|a| a.dropped.is_empty() && a.suspended.is_empty()));
    let top = panel.get("/cases").await["items"][0].clone();
    assert_eq!(top["score"], 90);
    panel.done().await;
}

#[tokio::test]
async fn на_паузе_и_в_тихие_часы_меры_ждут() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.set(json!({ "warn": true })).await;
    panel.core.paused.store(true, Ordering::SeqCst);
    sharing(&panel, 4, &[person]).await;
    panel.untouched().await;
    panel.core.paused.store(false, Ordering::SeqCst);
    let hour = panel.now().hour();
    let quiet = json!({ "quiet_from": hour, "quiet_to": (hour + 2) % 24 });
    panel.automations(true, quiet.clone()).await;
    sharing(&panel, 1, &[person]).await;
    panel.untouched().await;
    panel.automations(false, quiet).await;
    sharing(&panel, 1, &[person]).await;
    assert_eq!(told(&panel), [said(person, TEMPLATE_WARNING)]);
    panel.done().await;
}

#[tokio::test]
async fn написавшего_в_поддержку_меры_ждут() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.set(json!({ "warn": true, "drop": true })).await;
    sharing(&panel, 3, &[person]).await;
    assert_eq!(told(&panel).len(), 1);
    panel.later(60);
    {
        let mut conn = panel.db.store.conn().await.unwrap();
        sqlx::query("INSERT INTO tickets (client_id, channel, created_at) VALUES ($1, 'bot', $2)")
            .bind(person.client.0)
            .bind(panel.now())
            .execute(conn.conn())
            .await
            .unwrap();
    }
    panel.later(DAY);
    sharing(&panel, 6, &[person]).await;
    assert!(panel.asked(|a| a.dropped.is_empty()));
    assert_eq!(panel.listed().await.len(), 1);
    panel.later(2 * DAY);
    sharing(&panel, 6, &[person]).await;
    assert_eq!(panel.asked(|a| a.dropped.clone()), [person.id]);
    panel.done().await;
}

#[tokio::test]
async fn при_наплыве_нарушителей_меры_встают_на_паузу() {
    let Some(panel) = panel().await else { return };
    let mut people = Vec::new();
    for _ in 0..4 {
        people.push(panel.paid(1).await);
    }
    panel.set(json!({ "warn": true, "hourly": 2 })).await;
    sharing(&panel, 3, &people).await;
    assert_eq!(told(&panel).len(), 2);
    let state = panel.get("/measures").await;
    assert!(state["halted_at"].is_string());
    assert_eq!(state["waiting"], 2);
    assert_eq!(panel.actions("antishare.halted").await, 1);
    let halts = async || {
        let mut tx = panel.db.store.begin().await.unwrap();
        let halt = take_halt(&mut tx).await.unwrap();
        tx.commit().await.unwrap();
        halt
    };
    assert_eq!(halts().await, Some(2));
    assert_eq!(halts().await, None);
    sharing(&panel, 20, &people).await;
    assert!(told(&panel).is_empty());

    let (status, state) = panel.ask("POST", "/measures/resume", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state["halted_at"], Value::Null);
    assert_eq!(state["waiting"], 0);
    assert_eq!(panel.actions("antishare.resumed").await, 1);
    sharing(&panel, 1, &people).await;
    assert_eq!(told(&panel).len(), 2);
    let state = panel.get("/measures").await;
    assert_eq!(state["halted_at"], Value::Null);
    assert_eq!(halts().await, None);
    panel.ask("POST", "/measures/resume", None).await;
    assert_eq!(panel.actions("antishare.resumed").await, 1);
    panel.done().await;
}

#[tokio::test]
async fn согласованное_число_клиентов_предохранитель_пропускает() {
    let Some(panel) = panel().await else { return };
    let mut people = Vec::new();
    for _ in 0..3 {
        people.push(panel.paid(1).await);
    }
    sharing(&panel, 3, &people).await;
    panel.set(json!({ "warn": true, "hourly": 1 })).await;
    sharing(&panel, 1, &people).await;
    assert_eq!(told(&panel).len(), 3);
    for _ in 0..2 {
        people.push(panel.paid(1).await);
    }
    sharing(&panel, 3, &people[3..]).await;
    assert_eq!(told(&panel).len(), 1);
    assert!(panel.get("/measures").await["halted_at"].is_string());

    panel.later(2 * DAY);
    panel.set(json!({ "hourly": 1 })).await;
    panel.set(json!({ "warn": true, "hourly": 1 })).await;
    panel.later(2 * DAY);
    sharing(&panel, 3, &people[..3]).await;
    assert!(told(&panel).is_empty());
    panel.later(7 * DAY);
    sharing(&panel, 3, &people[..3]).await;
    assert_eq!(told(&panel).len(), 3);
    assert_eq!(panel.get("/measures").await["halted_at"], Value::Null);
    panel.done().await;
}

#[tokio::test]
async fn сбой_remnawave_не_оставляет_клиента_без_доступа() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.set(json!({ "suspend": true })).await;
    panel.core.mute.store(true, Ordering::SeqCst);
    sharing(&panel, 4, &[person]).await;
    assert_eq!(panel.asked(|a| a.suspended.len()), 2);
    panel.core.mute.store(false, Ordering::SeqCst);
    sharing(&panel, 2, &[person]).await;
    assert_eq!(panel.asked(|a| a.suspended.len()), 3);
    assert_eq!(told(&panel), [said(person, TEMPLATE_SUSPENDED)]);
    panel.later(DAY);
    panel.task(LIFT_TASK).await;
    assert_eq!(panel.asked(|a| a.resumed.clone()), [person.id]);
    assert_eq!(told(&panel), [said(person, TEMPLATE_RESUMED)]);

    panel.later(2 * DAY);
    panel.core.mute.store(true, Ordering::SeqCst);
    sharing(&panel, 20, &[person]).await;
    assert_eq!(
        panel.asked(|a| a.suspended.len()),
        3 + usize::try_from(TRIES_MAX).unwrap()
    );
    panel.core.off.lock().unwrap().insert(person.id);
    panel.task(LIFT_TASK).await;
    assert_eq!(panel.asked(|a| a.resumed.len()), 1);
    panel.core.mute.store(false, Ordering::SeqCst);
    panel.task(LIFT_TASK).await;
    assert_eq!(panel.asked(|a| a.resumed.len()), 2);
    assert!(told(&panel).is_empty());
    assert_eq!(
        panel
            .count("SELECT count(*) FROM antishare_measures WHERE closed_at IS NULL")
            .await,
        0
    );
    panel.done().await;
}

#[tokio::test]
async fn чужое_выключение_модуль_не_трогает() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.core.off.lock().unwrap().insert(person.id);
    panel.set(json!({ "suspend": true })).await;
    sharing(&panel, 8, &[person]).await;
    assert_eq!(panel.asked(|a| a.suspended.len()), 1);
    assert!(told(&panel).is_empty());
    panel.later(3 * DAY);
    panel.task(LIFT_TASK).await;
    assert!(panel.asked(|a| a.resumed.is_empty()));
    assert!(panel.core.off.lock().unwrap().contains(&person.id));
    panel.done().await;
}

#[tokio::test]
async fn решение_оператора_во_время_выключения_сильнее() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.set(json!({ "suspend": true })).await;
    *panel.core.meanwhile.lock().unwrap() = Some((
        panel.db.store.clone(),
        "UPDATE antishare_measures SET closed_at = now(), close_reason = 'admin'".into(),
    ));
    sharing(&panel, 3, &[person]).await;
    assert_eq!(panel.asked(|a| a.suspended.clone()), [person.id]);
    assert!(told(&panel).is_empty());
    panel.task(LIFT_TASK).await;
    assert_eq!(panel.asked(|a| a.resumed.clone()), [person.id]);
    assert!(told(&panel).is_empty());
    panel.done().await;
}

#[tokio::test]
async fn доступ_можно_вернуть_раньше_срока() {
    let Some((panel, person, id)) = suspended().await else {
        return;
    };
    let lift = format!("/measures/{id}/lift");
    let (status, _) = panel.ask("POST", &lift, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(panel.asked(|a| a.resumed.clone()), [person.id]);
    assert_eq!(told(&panel), [said(person, TEMPLATE_RESUMED)]);
    assert_eq!(panel.actions("antishare.lifted").await, 1);
    let (status, answer) = panel.ask("POST", &lift, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(answer["error"]["code"], "antishare.not_suspended");
    panel.later(2 * DAY);
    panel.task(LIFT_TASK).await;
    assert_eq!(panel.asked(|a| a.resumed.len()), 1);
    panel.done().await;
}

#[tokio::test]
async fn отметка_не_шаринг_сразу_возвращает_доступ() {
    for (uri, change) in [("dismiss", json!({ "days": 7 })), ("skip", json!({}))] {
        let Some((panel, person, _)) = suspended().await else {
            return;
        };
        let status = match uri {
            "skip" => {
                panel
                    .post("/skips", json!({ "client_id": person.client.0 }))
                    .await
            }
            _ => {
                panel
                    .post(&format!("/cases/{}/dismiss", person.id), change)
                    .await
            }
        };
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(panel.asked(|a| a.resumed.clone()), [person.id], "{uri}");
        panel.later(3 * DAY);
        sharing(&panel, 8, &[person]).await;
        assert_eq!(panel.asked(|a| a.suspended.len()), 1, "{uri}");
        panel.done().await;
    }
}

#[tokio::test]
async fn недоступная_remnawave_не_мешает_отметить_не_шаринг() {
    let Some((panel, person, _)) = suspended().await else {
        return;
    };
    panel.core.mute.store(true, Ordering::SeqCst);
    let status = panel
        .post(
            &format!("/cases/{}/dismiss", person.id),
            json!({ "days": 7 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(panel.asked(|a| a.resumed.is_empty()));
    panel.core.mute.store(false, Ordering::SeqCst);
    panel.task(LIFT_TASK).await;
    assert_eq!(panel.asked(|a| a.resumed.clone()), [person.id]);
    panel.done().await;
}

#[tokio::test]
async fn выключенная_мера_и_выключенный_модуль_возвращают_доступ() {
    let Some((panel, person, _)) = suspended().await else {
        return;
    };
    panel.set(json!({ "warn": true })).await;
    panel.task(LIFT_TASK).await;
    assert_eq!(panel.asked(|a| a.resumed.clone()), [person.id]);
    assert_eq!(told(&panel), [said(person, TEMPLATE_RESUMED)]);
    panel.done().await;

    let Some((panel, person, _)) = suspended().await else {
        return;
    };
    panel.switch(false).await;
    panel.task(LIFT_TASK).await;
    assert_eq!(panel.asked(|a| a.resumed.clone()), [person.id]);
    assert!(told(&panel).is_empty());
    let mut conn = panel.db.store.conn().await.unwrap();
    assert!(!Measures::load(&mut conn).await.unwrap().any());
    drop(conn);
    panel.done().await;
}

#[tokio::test]
async fn о_мере_группа_узнаёт_вместе_с_подозрением() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.set(json!({ "warn": true, "suspend": true })).await;
    let take = async || {
        let mut conn = panel.db.store.conn().await.unwrap();
        take_notices(&mut conn, true, 50, panel.now())
            .await
            .unwrap()
            .into_iter()
            .map(|notice| (notice.client_id, notice.measure, notice.until.is_some()))
            .collect::<Vec<_>>()
    };
    sharing(&panel, 3, &[person]).await;
    assert_eq!(take().await, [(person.client.0, Some(Step::Warn), false)]);
    assert!(take().await.is_empty());
    panel.later(DAY);
    sharing(&panel, 4, &[person]).await;
    assert_eq!(take().await, [(person.client.0, Some(Step::Suspend), true)]);
    panel.done().await;
}

#[tokio::test]
async fn в_мерах_и_журнале_нет_адресов() {
    let Some((panel, person, id)) = suspended().await else {
        return;
    };
    panel
        .ask("POST", &format!("/measures/{id}/lift"), None)
        .await;
    panel.set(json!({ "warn": true })).await;
    let hides = |text: &str| !text.contains("2001:db8");
    for uri in [
        "/measures".to_string(),
        format!("/clients/{}", person.client),
    ] {
        assert!(hides(&panel.get(&uri).await.to_string()), "{uri}");
    }
    assert!(hides(&panel.asked(|a| format!("{:?}", a.notices))));
    let mut conn = panel.db.store.conn().await.unwrap();
    for table in ["antishare_measures", "audit_log", "settings", "jobs"] {
        let text: String = sqlx::query_scalar(&format!(
            "SELECT COALESCE(string_agg(x::text, ' '), '') FROM {table} x"
        ))
        .fetch_one(conn.conn())
        .await
        .unwrap();
        assert!(hides(&text), "{table}");
    }
    drop(conn);
    panel.done().await;
}

#[tokio::test]
async fn старые_меры_удаляются_а_действующие_остаются() {
    let Some((panel, person, _)) = suspended().await else {
        return;
    };
    let rows = "SELECT count(*) FROM antishare_measures";
    panel.core.mute.store(true, Ordering::SeqCst);
    panel.later(181 * DAY);
    panel.task(PRUNE_TASK).await;
    assert_eq!(panel.count(rows).await, 1);
    panel.core.mute.store(false, Ordering::SeqCst);
    panel.task(LIFT_TASK).await;
    assert_eq!(panel.asked(|a| a.resumed.clone()), [person.id]);
    panel.task(PRUNE_TASK).await;
    assert_eq!(panel.count(rows).await, 0);
    panel.done().await;
}
