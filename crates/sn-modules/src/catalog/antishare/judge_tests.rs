use super::judge::*;
use crate::ip_networks::{IpNetwork, NetworkKind};
use chrono::{DateTime, Duration, FixedOffset, TimeZone, Utc};
use std::collections::BTreeSet;

fn at(minutes: i64) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap() + Duration::minutes(minutes)
}

fn utc() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap()
}

fn network(name: &str, country: Option<&str>, kind: NetworkKind) -> IpNetwork {
    IpNetwork {
        asn: None,
        name: Some(name.to_string()),
        country: country.map(str::to_string),
        kind,
    }
}

fn seen(ip: &str, network: IpNetwork, clients: u32) -> Presence {
    Presence {
        ip: ip.parse().unwrap(),
        network,
        clients,
    }
}

fn home(ip: &str, name: &str) -> Presence {
    seen(ip, network(name, Some("RU"), NetworkKind::Home), 1)
}

fn abroad(ip: &str, name: &str, country: &str) -> Presence {
    seen(ip, network(name, Some(country), NetworkKind::Home), 1)
}

fn mobile(ip: &str, name: &str) -> Presence {
    seen(ip, network(name, Some("RU"), NetworkKind::Mobile), 1)
}

fn unknown(ip: &str) -> Presence {
    seen(ip, IpNetwork::default(), 1)
}

fn moment(minutes: i64, complete: bool) -> Moment {
    Moment {
        now: at(minutes),
        complete,
        window: Duration::minutes(12),
    }
}

fn run(rounds: &[&[Presence]], limit: Option<u32>) -> Vec<Vec<Found>> {
    let mut watch = Watch::default();
    rounds
        .iter()
        .enumerate()
        .map(|(index, presences)| {
            let (next, found) = step(
                watch.clone(),
                &picture(presences),
                limit,
                moment(index as i64 * 5, true),
            );
            watch = next;
            found
        })
        .collect()
}

fn kinds(found: &[Vec<Found>]) -> Vec<Kind> {
    found.iter().flatten().map(|f| f.kind).collect()
}

fn episode(kind: Kind, details: Details, from: i64, to: i64) -> Episode {
    Episode {
        kind,
        details,
        started_at: at(from),
        ended_at: at(to),
    }
}

fn over(places: u32, limit: u32) -> Details {
    Details {
        places: Some(places),
        limit: Some(limit),
        ..Details::default()
    }
}

fn device(clients: u32) -> Details {
    Details {
        clients: Some(clients),
        model: Some("Xiaomi 14".into()),
        ..Details::default()
    }
}

fn scored(episodes: &[Episode], minutes: i64) -> Assessment {
    assess(episodes, at(minutes), at(minutes - 12), utc())
}

#[test]
fn телефон_на_ходу_между_домом_и_мобильной_сетью_не_нарушение() {
    let both = [
        home("192.0.2.10", "Ростелеком"),
        mobile("198.51.100.20", "МТС"),
    ];
    assert_eq!(picture(&both).places, 1);
    assert_eq!(picture(&both).marks, [Mark::Counted, Mark::Mobile]);
    assert!(kinds(&run(&[&both, &both, &both, &both, &both], Some(1))).is_empty());
}

#[test]
fn два_адреса_одного_оператора_по_ipv4_и_ipv6_один_источник() {
    let pair = [
        home("192.0.2.10", "Ростелеком"),
        home("2001:db8:1::10", "Ростелеком"),
    ];
    assert_eq!(picture(&pair).places, 1);
    let pair = [mobile("192.0.2.10", "МТС"), mobile("2001:db8:2::10", "МТС")];
    assert_eq!(picture(&pair).places, 1);
    let pair = [unknown("192.0.2.10"), unknown("2001:db8:1::10")];
    assert_eq!(picture(&pair).places, 1);
}

#[test]
fn мобильный_оператор_с_общими_адресами_один_телефон() {
    let phone = [
        mobile("192.0.2.1", "МТС"),
        mobile("192.0.2.200", "МТС"),
        mobile("198.51.100.5", "МТС"),
        mobile("203.0.113.9", "МТС"),
    ];
    assert_eq!(picture(&phone).places, 1);
    assert!(kinds(&run(&[&phone, &phone, &phone, &phone], Some(1))).is_empty());
    let two_operators = [mobile("192.0.2.1", "МТС"), mobile("198.51.100.5", "Билайн")];
    assert_eq!(picture(&two_operators).places, 2);
    assert_eq!(
        picture(&two_operators).marks,
        [Mark::Counted, Mark::Counted]
    );
}

#[test]
fn соседние_адреса_одного_оператора_один_дом() {
    let reconnected = [
        home("192.0.2.10", "Ростелеком"),
        home("192.0.2.11", "Ростелеком"),
        home("192.0.2.200", "Ростелеком"),
    ];
    assert_eq!(picture(&reconnected).places, 1);
    let apart = [
        home("192.0.2.10", "Ростелеком"),
        home("198.51.100.10", "Ростелеком"),
    ];
    assert_eq!(picture(&apart).places, 2);
}

#[test]
fn общий_адрес_хостинг_и_cdn_уликой_не_считаются() {
    let presences = [
        home("192.0.2.10", "Ростелеком"),
        seen(
            "198.51.100.7",
            network("Дом.ру", Some("KZ"), NetworkKind::Home),
            5,
        ),
        seen(
            "203.0.113.5",
            network("Hetzner", Some("DE"), NetworkKind::Hosting),
            1,
        ),
        seen(
            "203.0.113.200",
            network("Cloudflare", None, NetworkKind::Cdn),
            1,
        ),
    ];
    let picture = picture(&presences);
    assert_eq!(picture.places, 1);
    assert_eq!(picture.countries, BTreeSet::from(["RU".to_string()]));
    assert!(picture.hosting);
    assert_eq!(
        picture.marks,
        [Mark::Counted, Mark::Shared, Mark::Hosting, Mark::Cdn]
    );
    assert!(
        kinds(&run(
            &[&presences, &presences, &presences, &presences],
            Some(1)
        ))
        .is_empty()
    );
}

#[test]
fn семья_в_пределах_лимита_устройств_не_нарушение() {
    let family = [
        home("192.0.2.10", "Ростелеком"),
        home("198.51.100.10", "Дом.ру"),
        mobile("203.0.113.10", "МТС"),
    ];
    assert_eq!(picture(&family).places, 2);
    assert!(kinds(&run(&[&family, &family, &family, &family], Some(2))).is_empty());
    assert!(kinds(&run(&[&family, &family, &family, &family], None)).is_empty());
}

#[test]
fn разовое_совпадение_не_нарушение() {
    let one = [home("192.0.2.10", "Ростелеком")];
    let two = [
        home("192.0.2.10", "Ростелеком"),
        home("198.51.100.10", "Дом.ру"),
    ];
    assert!(kinds(&run(&[&two, &one, &two, &two, &one, &two], Some(1))).is_empty());
}

#[test]
fn больше_сетей_чем_устройств_несколько_опросов_подряд_нарушение() {
    let two = [
        home("192.0.2.10", "Ростелеком"),
        home("198.51.100.10", "Дом.ру"),
        home("203.0.113.10", "ТТК"),
    ];
    let found = run(&[&two, &two, &two, &two], Some(1));
    assert!(found[0].is_empty() && found[1].is_empty());
    assert_eq!(kinds(&found), [Kind::Networks, Kind::Networks]);
    assert_eq!(found[2][0].since, at(0));
    assert_eq!(found[3][0].since, at(0));
    assert_eq!(found[2][0].details, over(3, 1));
    assert_eq!(
        text(Kind::Networks, &found[2][0].details),
        "3 сети одновременно, а устройство в тарифе одно"
    );
}

#[test]
fn в_улику_идёт_меньшее_из_последних_опросов() {
    let two = [
        home("192.0.2.10", "Ростелеком"),
        home("198.51.100.10", "Дом.ру"),
    ];
    let four = [
        home("192.0.2.10", "Ростелеком"),
        home("198.51.100.10", "Дом.ру"),
        home("203.0.113.10", "ТТК"),
        abroad("203.0.113.200", "Казахтелеком", "RU"),
    ];
    let found = run(&[&four, &two, &four], Some(1));
    assert_eq!(found[2][0].details, over(2, 1));
}

#[test]
fn три_опроса_за_короткое_время_ещё_не_нарушение() {
    let two = [
        home("192.0.2.10", "Ростелеком"),
        home("198.51.100.10", "Дом.ру"),
    ];
    let mut watch = Watch::default();
    for (minute, expected) in [(0, 0), (3, 0), (6, 0), (9, 1)] {
        let (next, found) = step(watch, &picture(&two), Some(1), moment(minute, true));
        watch = next;
        assert_eq!(found.len(), expected, "минута {minute}");
    }
}

#[test]
fn неполный_опрос_не_обрывает_и_не_продлевает_серию() {
    let one = [home("192.0.2.10", "Ростелеком")];
    let two = [
        home("192.0.2.10", "Ростелеком"),
        home("198.51.100.10", "Дом.ру"),
    ];
    let mut watch = Watch::default();
    let mut found = Vec::new();
    for (minute, presences, complete) in [
        (0, two.as_slice(), true),
        (5, two.as_slice(), true),
        (10, one.as_slice(), false),
        (15, two.as_slice(), true),
    ] {
        let (next, now) = step(
            watch,
            &picture(presences),
            Some(1),
            moment(minute, complete),
        );
        watch = next;
        found.push(now.len());
    }
    assert_eq!(found, [0, 0, 0, 1]);

    let mut watch = Watch::default();
    for (minute, presences, complete) in [
        (0, two.as_slice(), true),
        (5, two.as_slice(), true),
        (10, one.as_slice(), false),
        (15, one.as_slice(), false),
        (20, one.as_slice(), false),
        (25, two.as_slice(), true),
    ] {
        let (next, now) = step(
            watch,
            &picture(presences),
            Some(1),
            moment(minute, complete),
        );
        watch = next;
        assert!(now.is_empty(), "минута {minute}");
    }
    assert_eq!(watch.places.values, [2]);
}

#[test]
fn полный_опрос_без_превышения_обрывает_серию() {
    let one = [home("192.0.2.10", "Ростелеком")];
    let two = [
        home("192.0.2.10", "Ростелеком"),
        home("198.51.100.10", "Дом.ру"),
    ];
    let (watch, _) = step(Watch::default(), &picture(&two), Some(1), moment(0, true));
    assert!(!watch.is_empty());
    let (watch, _) = step(watch, &picture(&one), Some(1), moment(5, true));
    assert!(watch.is_empty());
}

#[test]
fn две_страны_в_одно_время_сильный_признак_только_сверх_лимита() {
    let pair = [
        home("192.0.2.10", "Ростелеком"),
        abroad("198.51.100.10", "Türk Telekom", "TR"),
    ];
    let found = run(&[&pair, &pair, &pair], Some(1));
    assert_eq!(kinds(&found), [Kind::Networks, Kind::Countries]);
    let countries = &found[2][1].details;
    assert_eq!(countries.countries, ["RU", "TR"]);
    assert_eq!(countries.over, Some(true));
    let found = run(&[&pair, &pair, &pair], Some(3));
    assert_eq!(kinds(&found), [Kind::Countries]);
    assert_eq!(found[2][0].details.over, Some(false));
    let score = scored(&[episode(Kind::Countries, countries.clone(), 0, 10)], 10);
    assert_eq!(score.score, 70);
    let score = scored(
        &[episode(Kind::Countries, found[2][0].details.clone(), 0, 10)],
        10,
    );
    assert_eq!(score.score, 25);
}

#[test]
fn страны_считаются_только_по_домашним_сетям() {
    let roaming = [
        home("192.0.2.10", "Ростелеком"),
        seen(
            "198.51.100.10",
            network("Turkcell", Some("TR"), NetworkKind::Mobile),
            1,
        ),
        seen(
            "203.0.113.10",
            network("Hetzner", Some("DE"), NetworkKind::Hosting),
            1,
        ),
    ];
    assert_eq!(
        picture(&roaming).countries,
        BTreeSet::from(["RU".to_string()])
    );
    assert!(kinds(&run(&[&roaming, &roaming, &roaming], Some(1))).is_empty());
}

#[test]
fn меняющаяся_пара_стран_не_улика() {
    let turkey = [
        home("192.0.2.10", "Ростелеком"),
        abroad("198.51.100.10", "Türk Telekom", "TR"),
    ];
    let germany = [
        home("192.0.2.10", "Ростелеком"),
        abroad("203.0.113.10", "Deutsche Telekom", "DE"),
    ];
    let found = run(&[&turkey, &germany, &turkey], Some(5));
    assert!(kinds(&found).is_empty());
}

#[test]
fn хостинг_добавляется_только_к_другой_причине() {
    let presences = [
        home("192.0.2.10", "Ростелеком"),
        home("198.51.100.10", "Дом.ру"),
        seen(
            "203.0.113.5",
            network("Hetzner", Some("DE"), NetworkKind::Hosting),
            1,
        ),
    ];
    let found = run(&[&presences, &presences, &presences], Some(1));
    assert_eq!(kinds(&found), [Kind::Networks, Kind::Hosting]);
    let alone = scored(&[episode(Kind::Hosting, Details::default(), 0, 10)], 10);
    assert_eq!((alone.score, alone.reasons.len()), (0, 0));
    let both = scored(
        &[
            episode(Kind::Networks, over(2, 1), 0, 10),
            episode(Kind::Hosting, Details::default(), 0, 10),
        ],
        10,
    );
    assert_eq!(both.score, 49);
}

#[test]
fn без_справочника_сетей_счёт_осторожнее() {
    let presences = [
        unknown("192.0.2.1"),
        unknown("198.51.100.1"),
        unknown("203.0.113.1"),
    ];
    let picture = picture(&presences);
    assert_eq!(picture.places, 2);
    assert!(picture.countries.is_empty());
}

#[test]
fn быстрый_переезд_в_другую_страну() {
    let home = Place {
        country: "KZ".into(),
        at: at(0),
    };
    let turkey = BTreeSet::from(["TR".to_string()]);
    let found = travel(Some(&home), &turkey, Some(1), at(25)).unwrap();
    assert_eq!(found.kind, Kind::Travel);
    assert_eq!(found.details.countries, ["KZ", "TR"]);
    assert_eq!(found.details.minutes, Some(25));
    assert!(travel(Some(&home), &turkey, Some(1), at(61)).is_none());
    assert!(travel(None, &turkey, Some(1), at(25)).is_none());
    assert!(travel(Some(&home), &BTreeSet::new(), Some(1), at(25)).is_none());
    let both = BTreeSet::from(["KZ".to_string(), "TR".to_string()]);
    assert!(travel(Some(&home), &both, Some(1), at(25)).is_none());
    let one = scored(&[episode(Kind::Travel, found.details.clone(), 25, 25)], 30);
    assert_eq!(one.score, 40);
    let several = Details {
        limit: Some(3),
        ..found.details
    };
    assert_eq!(
        scored(&[episode(Kind::Travel, several, 25, 25)], 30).score,
        15
    );
}

#[test]
fn балл_растёт_с_превышением_и_повторами() {
    for (places, limit, expected) in [(2, 1, 45), (3, 1, 65), (4, 1, 85), (9, 1, 85), (4, 2, 65)] {
        let found = scored(&[episode(Kind::Networks, over(places, limit), 0, 10)], 10);
        assert_eq!(found.score, expected, "{places} при {limit}");
    }
    let day = 24 * 60;
    let habit = [
        episode(Kind::Networks, over(2, 1), 0, 30),
        episode(Kind::Networks, over(2, 1), day, day + 30),
        episode(Kind::Networks, over(2, 1), 2 * day, 2 * day + 30),
    ];
    assert_eq!(scored(&habit[..2], 2 * day).score, 45);
    let found = scored(&habit, 2 * day + 30);
    assert_eq!(found.score, 62);
    assert_eq!(found.times, 3);
    assert_eq!(found.reasons[0].kind, "networks");
    assert_eq!(found.reasons[1].kind, REPEATS);
    assert_eq!(found.reasons[1].text, "Повторяется третий день");
    assert_eq!(found.first_at, Some(at(0)));
    assert_eq!(found.last_at, Some(at(2 * day + 30)));
}

#[test]
fn старые_случаи_в_балл_не_входят() {
    let day = 24 * 60;
    let old = [episode(Kind::Networks, over(5, 1), 0, 30)];
    assert_eq!(scored(&old, 13 * day).score, 85);
    let later = scored(&old, 15 * day);
    assert_eq!((later.score, later.reasons.len()), (0, 0));
    assert_eq!(later.first_at, Some(at(0)));
}

#[test]
fn одно_устройство_у_нескольких_клиентов() {
    for (clients, expected) in [(1, 40), (2, 70), (3, 70), (4, 90), (19, 90)] {
        let found = scored(&[episode(Kind::Device, device(clients), 0, 0)], 10);
        assert_eq!(found.score, expected, "{clients}");
    }
    assert_eq!(
        text(Kind::Device, &device(3)),
        "Устройство Xiaomi 14 есть ещё у 3 клиентов: совпали HWID и IP"
    );
    assert_eq!(
        text(Kind::Device, &device(1)),
        "Устройство Xiaomi 14 есть ещё у 1 клиента: совпали HWID и IP"
    );
    let gone = scored(&[episode(Kind::Device, device(3), 0, 0)], 25 * 60);
    assert_eq!(gone.score, 0);
}

#[test]
fn причины_усиливают_друг_друга_но_не_больше_ста() {
    let found = scored(
        &[
            episode(Kind::Networks, over(6, 1), 0, 10),
            episode(
                Kind::Countries,
                Details {
                    countries: vec!["RU".into(), "TR".into()],
                    over: Some(true),
                    ..Details::default()
                },
                0,
                10,
            ),
            episode(Kind::Device, device(5), 0, 0),
        ],
        10,
    );
    assert_eq!(found.score, 100);
    let points: Vec<i32> = found.reasons.iter().map(|r| r.points).collect();
    assert_eq!(points, [90, 85, 70]);
    assert!(found.current_since.is_some());
}

#[test]
fn идёт_сейчас_только_свежий_случай() {
    let list = [episode(Kind::Networks, over(2, 1), 0, 30)];
    assert_eq!(scored(&list, 35).current_since, Some(at(0)));
    assert_eq!(scored(&list, 60).current_since, None);
    let only_device = [episode(Kind::Device, device(2), 0, 30)];
    assert_eq!(scored(&only_device, 30).current_since, None);
}

#[test]
fn лучший_балл_за_период_видит_пики() {
    let day = 24 * 60;
    let list = [
        episode(Kind::Networks, over(4, 1), 0, 30),
        episode(Kind::Networks, over(2, 1), 20 * day, 20 * day + 30),
    ];
    let now = 25 * day;
    assert_eq!(best_score(&list, at(now - 7 * day), at(now), utc()), 45);
    assert_eq!(best_score(&list, at(now - 30 * day), at(now), utc()), 85);
    assert_eq!(best_score(&[], at(0), at(now), utc()), 0);
}

#[test]
fn состояние_серии_читается_из_базы_и_без_полей() {
    let two = [
        home("192.0.2.10", "Ростелеком"),
        abroad("198.51.100.10", "Türk Telekom", "TR"),
    ];
    let (watch, _) = step(Watch::default(), &picture(&two), Some(1), moment(0, true));
    let saved = serde_json::to_string(&watch).unwrap();
    assert!(!saved.contains("192.0.2") && !saved.contains("198.51"));
    assert_eq!(serde_json::from_str::<Watch>(&saved).unwrap(), watch);
    assert_eq!(
        serde_json::from_str::<Watch>("{}").unwrap(),
        Watch::default()
    );
}
