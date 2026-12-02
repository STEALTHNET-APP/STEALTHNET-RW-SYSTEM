use super::model::Source;
use super::tests::{copy, env, import, owner, scalar, seed_stealthnet_remna, stealthnet_dump};
use super::*;
use crate::access_code::code_hash;
use crate::two_factor::CabinetLogin;
use sn_domain::client::{IdentityKind, NewIdentity, RegistrationSource};
use sn_domain::ids::ClientId;
use sn_domain::money::Currency;
use sn_domain::subscription::{AutoRenewState, SubscriptionKind};
use sn_store::{Db, NewSubscription};
use std::io::Read;

const TG_CODE: &str = "SN-7K4M-Q2XD-9HPA-RT6W-ZC3B";
const MAIL_CODE: &str = "SN-2B8C-NDXY-5QKV-T9WE-H4MR";
const LINK_CODE: &str = "SN-9QWE-RTYP-ASDF-GHJK-ZXCV";
const SPLIT_CODE: &str = "SN-1111-2222-3333-4444-5555";
const LOST_CODE: &str = "SN-6666-7777-8888-9999-AAAA";
const GONE_CODE: &str = "SN-BBBB-CCCC-DDDD-EEEE-FFFF";
const NO_CLIENT_CODE: &str = "SN-GGGG-HHHH-JJJJ-KKKK-MMMM";

fn stored(code: &str) -> String {
    format!("\\x{}", hex::encode(code_hash(code).unwrap()))
}

fn software_copy() -> Vec<u8> {
    let mut sql =
        String::from("--\n-- PostgreSQL database dump\n--\n\nSET statement_timeout = 0;\n\n");
    sql += &copy(
        "clients",
        &[
            "id",
            "public_id",
            "username",
            "vpn_uuid",
            "short_id",
            "status",
            "deleted_at",
        ],
        &[
            &[
                Some("11"),
                Some("3a4c7a52-6f43-4bb4-9e44-2f0b3c4ad001"),
                Some("client-1a2b3c4d"),
                Some("6f1c2d3e-0000-4000-8000-000000000011"),
                Some("aQ1bW2cE"),
                Some("active"),
                None,
            ],
            &[
                Some("12"),
                Some("3a4c7a52-6f43-4bb4-9e44-2f0b3c4ad002"),
                Some("client-5e6f7a8b"),
                Some("6f1c2d3e-0000-4000-8000-000000000012"),
                Some("dR3fT4gY"),
                Some("active"),
                None,
            ],
            &[
                Some("13"),
                Some("3a4c7a52-6f43-4bb4-9e44-2f0b3c4ad003"),
                Some("client-9c0d1e2f"),
                Some("6f1c2d3e-0000-4000-8000-000000000013"),
                Some("fQ8yKk2c"),
                Some("expired"),
                None,
            ],
            &[
                Some("14"),
                Some("3a4c7a52-6f43-4bb4-9e44-2f0b3c4ad004"),
                Some("client-3a4b5c6d"),
                Some("6f1c2d3e-0000-4000-8000-000000000014"),
                Some("zZ9xY8wV"),
                Some("active"),
                None,
            ],
            &[
                Some("15"),
                Some("3a4c7a52-6f43-4bb4-9e44-2f0b3c4ad005"),
                Some("client-7e8f9a0b"),
                Some("6f1c2d3e-0000-4000-8000-000000000015"),
                Some("hH7jJ6kK"),
                Some("active"),
                None,
            ],
            &[
                Some("16"),
                Some("3a4c7a52-6f43-4bb4-9e44-2f0b3c4ad006"),
                Some("client-1c2d3e4f"),
                Some("6f1c2d3e-0000-4000-8000-000000000016"),
                Some("mM5nN4pP"),
                Some("active"),
                Some("2026-10-01 10:00:00+00"),
            ],
        ],
    );
    sql += &copy(
        "client_identities",
        &[
            "id",
            "client_id",
            "kind",
            "value",
            "is_verified",
            "created_at",
        ],
        &[
            &[
                Some("1"),
                Some("11"),
                Some("telegram"),
                Some("7001"),
                Some("t"),
                Some("2026-05-01 10:00:00+00"),
            ],
            &[
                Some("2"),
                Some("12"),
                Some("email"),
                Some("Olga@Example.com"),
                Some("t"),
                Some("2026-05-02 10:00:00+00"),
            ],
            &[
                Some("3"),
                Some("14"),
                Some("telegram"),
                Some("7005"),
                Some("t"),
                Some("2026-05-03 10:00:00+00"),
            ],
        ],
    );
    let codes = [
        ("11", stored(TG_CODE)),
        ("12", stored(MAIL_CODE)),
        ("13", stored(LINK_CODE)),
        ("14", stored(SPLIT_CODE)),
        ("15", stored(LOST_CODE)),
        ("16", stored(GONE_CODE)),
        ("99", stored(NO_CLIENT_CODE)),
        ("17", "\\x00ff".to_string()),
    ];
    let sealed = format!("\\x01{}", "ab".repeat(55));
    let rows: Vec<[Option<&str>; 5]> = codes
        .iter()
        .map(|(client, hash)| {
            [
                Some(*client),
                Some(hash.as_str()),
                Some(sealed.as_str()),
                Some("2026-05-01 10:00:00+00"),
                Some("2026-05-01 10:00:00+00"),
            ]
        })
        .collect();
    let rows: Vec<&[Option<&str>]> = rows.iter().map(|r| r.as_slice()).collect();
    sql += &copy(
        "cabinet_credentials",
        &[
            "client_id",
            "code_hash",
            "code_sealed",
            "saved_at",
            "rotated_at",
        ],
        &rows,
    );
    sql.into_bytes()
}

async fn panel_client(services: &Services, identity: Option<NewIdentity>) -> ClientId {
    let mut tx = services.store().begin().await.unwrap();
    let client = tx
        .clients()
        .create(&sn_store::NewClient {
            locale: sn_domain::client::Locale::Ru,
            registration_source: RegistrationSource::Web,
            note: None,
        })
        .await
        .unwrap();
    if let Some(identity) = identity {
        tx.clients()
            .add_identity(client.id, &identity)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    client.id
}

async fn with_subscription(
    services: &Services,
    client: ClientId,
    short: &str,
    name: &str,
    remna_id: i64,
) {
    let mut tx = services.store().begin().await.unwrap();
    let sub = tx
        .subscriptions()
        .create(&NewSubscription {
            client_id: client,
            tariff_id: None,
            kind: SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap();
    sqlx::query(
        "UPDATE subscriptions SET short_uuid = $2, remna_username = $3, remna_user_id = $4 WHERE id = $1",
    )
    .bind(sub.id.0)
    .bind(short)
    .bind(name)
    .bind(remna_id)
    .execute(tx.conn())
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

async fn holder(services: &Services, code: &str) -> Option<i64> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT client_id FROM client_access_codes WHERE code_hash = $1")
        .bind(&code_hash(code).unwrap()[..])
        .fetch_optional(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn коды_из_копии_software_привязываются_к_уже_перенесённым_клиентам() {
    let Some(env) = env().await else { return };
    let s = &env.services;
    let admin = owner(s).await;
    {
        let mut conn = s.store().conn().await.unwrap();
        conn.settings()
            .set_as(sn_domain::settings::keys::CURRENCY, &Currency::Usd, None)
            .await
            .unwrap();
    }
    s.reload().await.unwrap();
    let by_tg = panel_client(
        s,
        Some(NewIdentity::new(IdentityKind::Telegram, "7001", true).unwrap()),
    )
    .await;
    let by_mail = panel_client(
        s,
        Some(NewIdentity::new(IdentityKind::Email, "olga@example.com", true).unwrap()),
    )
    .await;
    let by_link = panel_client(s, None).await;
    with_subscription(s, by_link, "fQ8yKk2c", "client-9c0d1e2f", 801).await;
    let split_tg = panel_client(
        s,
        Some(NewIdentity::new(IdentityKind::Telegram, "7005", true).unwrap()),
    )
    .await;
    let split_link = panel_client(s, None).await;
    with_subscription(s, split_link, "zZ9xY8wV", "other-user", 802).await;

    let bytes = software_copy();
    let dump = archive::open_bytes(&bytes, &wanted).unwrap();
    let legacy = map_dump(&dump).unwrap();
    assert_eq!(legacy.source, Source::StealthnetSoftware);
    assert_eq!(legacy.access_codes.len(), 5);
    assert!(legacy.clients.is_empty());
    let skipped: Vec<(&str, u64)> = legacy
        .skipped
        .iter()
        .map(|s| (s.code.as_str(), s.count))
        .collect();
    assert!(skipped.contains(&("access_code_broken", 2)));
    assert!(skipped.contains(&("access_code_deleted", 1)));

    let (preview, outcome) = import(&env, &bytes, Some(admin)).await;
    assert_eq!(preview.detected, Source::StealthnetSoftware);
    assert_eq!(preview.counts.access_codes, 5);
    let plan = preview.codes.unwrap();
    assert_eq!(
        (
            plan.total,
            plan.found,
            plan.known,
            plan.missing,
            plan.conflicts
        ),
        (5, 3, 0, 1, 1)
    );
    assert!(!preview.currency.switch);
    assert_eq!(outcome.counts.access_codes, 3);
    assert_eq!(outcome.created, 0);
    assert_eq!(s.settings().currency, Currency::Usd);
    assert_eq!(holder(s, TG_CODE).await, Some(by_tg.0));
    assert_eq!(holder(s, MAIL_CODE).await, Some(by_mail.0));
    assert_eq!(holder(s, LINK_CODE).await, Some(by_link.0));
    assert_eq!(holder(s, SPLIT_CODE).await, None);
    assert_eq!(holder(s, LOST_CODE).await, None);
    assert_eq!(holder(s, GONE_CODE).await, None);
    assert_ne!(split_tg, split_link);
    assert_eq!(
        scalar(s, "SELECT count(*) FROM client_access_codes WHERE source = 'stealthnet_software' AND run_id IS NOT NULL").await,
        3
    );
    assert_eq!(
        scalar(s, "SELECT count(*) FROM import_issues WHERE code IN ('access_code_missing', 'access_code_conflict')").await,
        4
    );
    let report: String = {
        let mut conn = s.store().conn().await.unwrap();
        sqlx::query_scalar("SELECT coalesce(string_agg(details || ' ' || coalesce(who, ''), ' '), '') FROM import_issues")
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    for code in [SPLIT_CODE, LOST_CODE] {
        assert!(!report.contains(&hex::encode(code_hash(code).unwrap())));
        assert!(!report.contains(&code[3..7]));
    }

    s.settings_ops()
        .update_client_access(
            &sn_domain::settings::ClientAccess {
                access_codes: true,
                ..sn_domain::settings::ClientAccess::default()
            },
            admin,
        )
        .await
        .unwrap();
    let CabinetLogin::Session(login) = s
        .auth()
        .access_code_login(LINK_CODE, &crate::auth::RequestMeta::default())
        .await
        .unwrap()
    else {
        panic!("ждали сессию");
    };
    assert_eq!(login.principal.client_id, by_link);
    assert!(!login.principal.full_access);
    {
        let mut conn = s.store().conn().await.unwrap();
        sqlx::query("UPDATE client_access_codes SET used_at = now() WHERE client_id = $1")
            .bind(by_link.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let (again, repeat) = import(&env, &bytes, Some(admin)).await;
    let plan = again.codes.unwrap();
    assert_eq!((plan.found, plan.known), (0, 3));
    assert_eq!(repeat.counts.access_codes, 0);
    assert_eq!(
        scalar(
            s,
            "SELECT count(*) FROM client_access_codes WHERE used_at IS NOT NULL"
        )
        .await,
        1
    );
    assert_eq!(
        scalar(s, "SELECT count(*) FROM client_access_codes").await,
        3
    );
}

fn stealthnet_with_codes() -> Vec<u8> {
    let mut sql = String::new();
    flate2::read::GzDecoder::new(&stealthnet_dump(true)[..])
        .read_to_string(&mut sql)
        .unwrap();
    sql += &copy(
        "cabinet_credentials",
        &["client_id", "code_hash"],
        &[
            &[Some("c3"), Some(&stored(MAIL_CODE))],
            &[Some("c404"), Some(&stored(LOST_CODE))],
        ],
    );
    sql.into_bytes()
}

#[tokio::test]
async fn коды_в_копии_stealthnet_переносятся_вместе_с_клиентами() {
    let Some(env) = env().await else { return };
    seed_stealthnet_remna(&env.remna);
    let s = &env.services;
    let admin = owner(s).await;
    let (preview, outcome) = import(&env, &stealthnet_with_codes(), Some(admin)).await;
    assert_eq!(preview.detected, Source::Stealthnet);
    let plan = preview.codes.unwrap();
    assert_eq!((plan.total, plan.found, plan.missing), (1, 1, 0));
    assert_eq!(outcome.counts.access_codes, 1);
    let boris = scalar(
        s,
        "SELECT client_id FROM client_identities WHERE kind = 'email' AND value = 'boris@example.com'",
    )
    .await;
    assert_eq!(holder(s, MAIL_CODE).await, Some(boris));
    assert_eq!(holder(s, LOST_CODE).await, None);
    let (_, again) = import(&env, &stealthnet_with_codes(), Some(admin)).await;
    assert_eq!(again.counts.access_codes, 0);
    assert_eq!(
        scalar(s, "SELECT count(*) FROM client_access_codes").await,
        1
    );
}

const SOFTWARE_DUMP: &[u8] = include_bytes!("testdata/stealthnet_software.dump");

#[test]
fn копия_pg_dump_старой_панели_читается_как_коды_доступа() {
    let dump = archive::open_bytes(SOFTWARE_DUMP, &wanted).unwrap();
    let legacy = map_dump(&dump).unwrap();
    assert_eq!(legacy.source, Source::StealthnetSoftware);
    assert!(legacy.skipped.is_empty(), "{:?}", legacy.skipped);
    let mut got: Vec<_> = legacy.access_codes.iter().collect();
    got.sort_by(|a, b| a.username.cmp(&b.username));
    let keys: Vec<_> = got
        .iter()
        .map(|c| {
            (
                c.telegram_id,
                c.email.as_deref(),
                c.short_link.as_deref(),
                c.username.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        keys,
        [
            (Some(7001), None, Some("aQ1bW2cE"), Some("client-1a2b3c4d")),
            (
                None,
                Some("olga@example.com"),
                Some("dR3fT4gY"),
                Some("client-5e6f7a8b")
            ),
            (None, None, Some("fQ8yKk2c"), Some("client-9c0d1e2f")),
        ]
    );
    let hashes: Vec<Vec<u8>> = [TG_CODE, MAIL_CODE, LINK_CODE]
        .iter()
        .map(|c| code_hash(c).unwrap().to_vec())
        .collect();
    assert_eq!(
        got.iter().map(|c| c.hash.clone()).collect::<Vec<_>>(),
        hashes
    );
}

#[test]
fn имя_источника_в_ответах_совпадает_с_записью_в_базе() {
    for source in [
        Source::Stealthnet,
        Source::Bedolaga,
        Source::TelegramShop,
        Source::Chill,
        Source::Remnashop,
        Source::Minishop,
        Source::StealthnetSoftware,
    ] {
        assert_eq!(
            serde_json::to_value(source).unwrap(),
            serde_json::json!(source.as_str())
        );
        assert_eq!(Source::parse(source.as_str()), Some(source));
    }
}
