use super::*;

const LAPTOP: &str = "3f8ac21d-0000-4000-8000-9b1c5e7a77b0";
const HOME: &str = "192.0.2.10";

fn asked(person: Person, hwid: &str, from: &str, at: DateTime<Utc>) -> RemnaDevice {
    RemnaDevice {
        ip: Some(ip(from)),
        last_seen: at,
        ..device(person, hwid)
    }
}

impl Panel {
    async fn crowd(&self, people: usize) -> Vec<Person> {
        let mut out = Vec::new();
        for _ in 0..people {
            out.push(self.paid(1).await);
        }
        out
    }

    async fn seen_at(&self, seen: &[(Person, &str)]) {
        let spots: Vec<(Person, [&str; 1])> = seen.iter().map(|(p, ip)| (*p, [*ip])).collect();
        let spots: Vec<(Person, &[&str])> = spots.iter().map(|(p, ip)| (*p, &ip[..])).collect();
        self.rounds(1, &spots).await;
    }

    fn share(&self, people: &[Person]) {
        self.devices(people.iter().map(|p| device(*p, LAPTOP)).collect());
    }

    fn devices(&self, devices: Vec<RemnaDevice>) {
        *self.core.devices.lock().unwrap() = Ok(devices);
    }

    async fn scores(&self, people: &[Person]) -> Vec<i64> {
        let mut out = Vec::new();
        for person in people {
            out.push(
                self.count(&format!(
                    "SELECT COALESCE(max(score), 0)::bigint FROM antishare_cases WHERE subscription_id = {}",
                    person.id
                ))
                .await,
            );
        }
        out
    }

    async fn check(&self) {
        self.task(DEVICES_TASK).await;
    }

    async fn recheck(&self) {
        self.later(6 * 60);
        self.check().await;
    }
}

#[tokio::test]
async fn одинаковый_hwid_в_разных_сетях_не_улика() {
    let Some(panel) = panel().await else { return };
    let people = panel.crowd(6).await;
    let homes = [
        "192.0.2.10",
        "192.0.2.11",
        "192.0.2.200",
        "198.51.100.10",
        "203.0.113.10",
        "203.0.113.200",
    ];
    let seen: Vec<(Person, &str)> = people.iter().copied().zip(homes).collect();
    panel.seen_at(&seen).await;
    panel.share(&people);
    panel.check().await;
    assert_eq!(panel.core.asked.lock().unwrap().devices, 3);
    assert_eq!(panel.scores(&people).await, [0; 6]);
    assert_eq!(
        panel.count("SELECT count(*) FROM antishare_devices").await,
        0
    );
    assert_eq!(
        panel.count("SELECT count(*) FROM antishare_episodes").await,
        0
    );
    let now = panel.now();
    panel.devices(
        people
            .iter()
            .zip(homes)
            .map(|(person, from)| asked(*person, LAPTOP, from, now))
            .collect(),
    );
    panel.recheck().await;
    assert_eq!(panel.scores(&people).await, [0; 6]);
    panel.done().await;
}

#[tokio::test]
async fn три_подписки_на_одном_домашнем_компьютере() {
    let Some(panel) = panel().await else { return };
    let owner = client(&panel.db.store).await;
    let own = panel.own(owner, "paid", Some(1)).await;
    let same = panel.own(owner, "trial", Some(1)).await;
    let people = panel.crowd(3).await;
    let lonely = panel.paid(1).await;
    let mut seen: Vec<(Person, &str)> = people.iter().map(|p| (*p, HOME)).collect();
    seen.extend([(own, "198.51.100.10"), (same, "198.51.100.10")]);
    panel.seen_at(&seen).await;
    panel.devices(vec![
        device(own, "aaaa-1111-own-device"),
        device(same, "aaaa-1111-own-device"),
        device(lonely, "aaaa-1111-own-device"),
        device(people[0], LAPTOP),
        device(people[1], LAPTOP),
        device(people[2], &format!("  {LAPTOP} ")),
        device(lonely, "cccc-3333-only-mine"),
        device(lonely, "short"),
        device(own, "short"),
        device(lonely, "0000000000000000"),
        device(own, "0000000000000000"),
    ]);
    panel.check().await;
    assert_eq!(panel.core.asked.lock().unwrap().devices, 6);
    let mut listed = panel.listed().await;
    listed.sort_unstable();
    let mut expected: Vec<(i64, i64)> = people.iter().map(|p| (p.id, 70)).collect();
    expected.sort_unstable();
    assert_eq!(listed, expected);
    let details = panel.get(&format!("/cases/{}", people[0].id)).await;
    assert_eq!(
        details["reasons"][0]["text"],
        "Устройство Notebook 15_x86_64 есть ещё у 2 клиентов: совпали HWID и IP"
    );
    let devices = details["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0]["name"], "Notebook 15_x86_64");
    assert_eq!(devices[0]["hwid"], "3f8a…77b0");
    let mut owners: Vec<i64> = devices[0]["owners"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["client_id"].as_i64().unwrap())
        .collect();
    owners.sort_unstable();
    let mut others = [people[1].client.0, people[2].client.0];
    others.sort_unstable();
    assert_eq!(owners, others);
    assert_eq!(
        panel.count("SELECT count(*) FROM antishare_devices").await,
        3
    );
    let stored = "SELECT count(*) FROM antishare_devices d WHERE d::text LIKE";
    assert_eq!(panel.count(&format!("{stored} '%{LAPTOP}%'")).await, 0);
    assert_eq!(panel.count(&format!("{stored} '%192.0.2%'")).await, 0);
    panel.later(60);
    panel.check().await;
    assert_eq!(panel.core.asked.lock().unwrap().devices, 6);
    *panel.core.devices.lock().unwrap() = Err("Эта Remnawave не отдаёт список устройств".into());
    panel.recheck().await;
    let state = panel.get("/summary").await;
    assert_eq!(
        state["devices_problem"],
        "Эта Remnawave не отдаёт список устройств"
    );
    assert_eq!(panel.listed().await.len(), 3);
    panel.done().await;
}

#[tokio::test]
async fn адрес_запроса_подписки_тоже_доказывает_общий_дом() {
    let Some(panel) = panel().await else { return };
    let people = panel.crowd(3).await;
    let (now, hour) = (panel.now(), chrono::Duration::hours(1));
    panel.devices(vec![
        asked(people[0], LAPTOP, HOME, now - hour),
        asked(people[1], LAPTOP, HOME, now - hour * 20),
        asked(people[2], LAPTOP, "::ffff:192.0.2.10", now - hour * 2),
    ]);
    panel.check().await;
    assert_eq!(panel.scores(&people).await, [70; 3]);

    let other = panel.crowd(2).await;
    panel.seen_at(&[(other[0], "198.51.100.10")]).await;
    panel.devices(vec![
        device(other[0], LAPTOP),
        asked(other[1], LAPTOP, "198.51.100.10", panel.now()),
    ]);
    panel.recheck().await;
    assert_eq!(panel.scores(&other).await, [40; 2]);
    panel.done().await;
}

#[tokio::test]
async fn мобильная_сеть_хостинг_и_свои_адреса_общим_домом_не_считаются() {
    let Some(panel) = panel().await else { return };
    let people = panel.crowd(3).await;
    *panel.core.own.lock().unwrap() = vec![ip("192.0.2.50")];
    panel.config(json!({ "own_networks": "192.0.2.64/28" }));
    for place in [
        "198.51.100.140",
        "203.0.113.70",
        "203.0.113.130",
        "10.0.0.7",
        "192.0.2.50",
        "192.0.2.70",
    ] {
        let seen: Vec<(Person, &str)> = people.iter().map(|p| (*p, place)).collect();
        panel.seen_at(&seen).await;
        panel.share(&people);
        panel.recheck().await;
        assert_eq!(panel.scores(&people).await, [0; 3], "{place}");
        let now = panel.now();
        panel.devices(
            people
                .iter()
                .map(|p| asked(*p, LAPTOP, place, now))
                .collect(),
        );
        panel.recheck().await;
        assert_eq!(panel.scores(&people).await, [0; 3], "{place}");
    }
    let seen: Vec<(Person, &str)> = people.iter().map(|p| (*p, HOME)).collect();
    panel.seen_at(&seen).await;
    panel.recheck().await;
    assert_eq!(panel.scores(&people).await, [70; 3]);
    panel.done().await;
}

#[tokio::test]
async fn без_истории_и_адреса_запроса_улики_нет() {
    let Some(panel) = panel().await else { return };
    let people = panel.crowd(4).await;
    panel.share(&people);
    panel.check().await;
    assert_eq!(panel.scores(&people).await, [0; 4]);
    let long_ago = panel.now() - chrono::Duration::days(15);
    panel.devices(
        people
            .iter()
            .map(|p| asked(*p, LAPTOP, HOME, long_ago))
            .collect(),
    );
    panel.recheck().await;
    assert_eq!(panel.scores(&people).await, [0; 4]);
    panel.done().await;
}

#[tokio::test]
async fn адрес_где_много_чужих_клиентов_ничего_не_доказывает() {
    let Some(panel) = panel().await else { return };
    let pair = panel.crowd(2).await;
    let strangers = panel.crowd(4).await;
    panel.share(&pair);
    let seen: Vec<(Person, &str)> = pair.iter().chain(&strangers).map(|p| (*p, HOME)).collect();
    panel.seen_at(&seen).await;
    panel.check().await;
    assert_eq!(panel.scores(&pair).await, [0; 2], "чужих четверо");

    let quieter = panel.crowd(2).await;
    let seen: Vec<(Person, &str)> = quieter
        .iter()
        .chain(&strangers[..3])
        .map(|p| (*p, "198.51.100.10"))
        .collect();
    panel.seen_at(&seen).await;
    panel.share(&quieter);
    panel.recheck().await;
    assert_eq!(panel.scores(&quieter).await, [40; 2], "чужих трое");

    let farm = panel.crowd(6).await;
    let seen: Vec<(Person, &str)> = farm.iter().map(|p| (*p, "203.0.113.200")).collect();
    panel.seen_at(&seen).await;
    panel.share(&farm);
    panel.recheck().await;
    assert_eq!(panel.scores(&farm).await, [90; 6], "чужих нет");

    let now = panel.now();
    let proxied = panel.crowd(2).await;
    let mut devices: Vec<RemnaDevice> = strangers
        .iter()
        .map(|p| asked(*p, &format!("own-device-{}", p.id), "192.0.2.99", now))
        .collect();
    devices.extend(proxied.iter().map(|p| asked(*p, LAPTOP, "192.0.2.99", now)));
    panel.devices(devices);
    panel.recheck().await;
    assert_eq!(panel.scores(&proxied).await, [0; 2], "адрес прокси");
    panel.done().await;
}

#[tokio::test]
async fn считаются_только_те_у_кого_совпал_и_дом() {
    let Some(panel) = panel().await else { return };
    let people = panel.crowd(7).await;
    let seen: Vec<(Person, &str)> = people
        .iter()
        .copied()
        .zip([
            HOME,
            HOME,
            HOME,
            "198.51.100.10",
            "198.51.100.10",
            "203.0.113.10",
            "203.0.113.200",
        ])
        .collect();
    panel.seen_at(&seen).await;
    panel.share(&people);
    panel.check().await;
    assert_eq!(panel.scores(&people).await, [70, 70, 70, 40, 40, 0, 0]);
    for (who, others) in [(0, vec![1, 2]), (3, vec![4])] {
        let details = panel.get(&format!("/cases/{}", people[who].id)).await;
        let devices = details["devices"].as_array().unwrap();
        assert_eq!(devices.len(), 1);
        let mut shown: Vec<i64> = devices[0]["owners"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["client_id"].as_i64().unwrap())
            .collect();
        shown.sort_unstable();
        let mut expected: Vec<i64> = others.iter().map(|n| people[*n].client.0).collect();
        expected.sort_unstable();
        assert_eq!(shown, expected);
    }
    panel.done().await;
}

#[tokio::test]
async fn адрес_перешедший_к_другому_клиенту_через_неделю_не_улика() {
    let Some(panel) = panel().await else { return };
    let people = panel.crowd(3).await;
    panel.share(&people);
    panel.seen_at(&[(people[0], HOME)]).await;
    panel.later(7 * 24 * 60);
    panel.seen_at(&[(people[1], HOME)]).await;
    panel.check().await;
    assert_eq!(panel.scores(&people).await, [0; 3]);
    panel.later(20 * 60);
    panel.seen_at(&[(people[2], HOME)]).await;
    panel.check().await;
    assert_eq!(panel.scores(&people).await, [0, 40, 40]);
    panel.done().await;
}

#[tokio::test]
async fn домашняя_сеть_ipv6_узнаётся_по_первой_половине_адреса() {
    let Some(panel) = panel().await else { return };
    let people = panel.crowd(4).await;
    panel.share(&people);
    panel
        .seen_at(&[
            (people[0], "2001:db8:1:2::10"),
            (people[1], "2001:db8:1:2:aaaa:bbbb:cccc:1"),
            (people[2], "2001:db8:1:3::10"),
            (people[3], "2001:db8:2:2::10"),
        ])
        .await;
    panel.check().await;
    assert_eq!(panel.scores(&people).await, [40, 40, 0, 0]);
    let strangers = panel.crowd(4).await;
    let seen: Vec<(Person, String)> = strangers
        .iter()
        .enumerate()
        .map(|(n, p)| (*p, format!("2001:db8:1:2:5::{n}")))
        .collect();
    let seen: Vec<(Person, &str)> = seen.iter().map(|(p, ip)| (*p, ip.as_str())).collect();
    panel.seen_at(&seen).await;
    panel.later(24 * 60);
    panel.recheck().await;
    assert_eq!(panel.scores(&people).await, [0; 4]);
    panel.done().await;
}

#[tokio::test]
async fn пока_нет_справочника_сетей_устройства_не_сверяются() {
    let Some(panel) = panel().await else { return };
    let people = panel.crowd(2).await;
    let seen: Vec<(Person, &str)> = people.iter().map(|p| (*p, HOME)).collect();
    panel.seen_at(&seen).await;
    panel.share(&people);
    panel.core.book.store(false, Ordering::SeqCst);
    panel.check().await;
    assert_eq!(panel.core.asked.lock().unwrap().devices, 0);
    panel.core.book.store(true, Ordering::SeqCst);
    panel.check().await;
    assert_eq!(panel.scores(&people).await, [40; 2]);
    panel.done().await;
}

#[tokio::test]
async fn подозрение_уходит_когда_устройство_больше_не_общее() {
    let Some(panel) = panel().await else { return };
    let people = panel.crowd(3).await;
    let seen: Vec<(Person, &str)> = people.iter().map(|p| (*p, HOME)).collect();
    panel.seen_at(&seen).await;
    panel.share(&people);
    panel.check().await;
    assert_eq!(panel.scores(&people).await, [70; 3]);
    panel.devices(vec![device(people[0], LAPTOP)]);
    panel.recheck().await;
    assert_eq!(panel.scores(&people).await, [70; 3]);
    let details = panel.get(&format!("/cases/{}", people[0].id)).await;
    assert_eq!(details["devices"], json!([]));
    panel.later(24 * 60);
    panel.check().await;
    assert_eq!(panel.scores(&people).await, [0; 3]);
    assert!(panel.listed().await.is_empty());
    panel.done().await;
}

#[tokio::test]
async fn выключенный_модуль_устройства_не_спрашивает() {
    let Some(panel) = panel().await else { return };
    panel.core.enabled.store(false, Ordering::SeqCst);
    panel.check().await;
    let asked = {
        let asked = panel.core.asked.lock().unwrap();
        (asked.devices, asked.own)
    };
    assert_eq!(asked, (0, 0));
    panel.done().await;
}
