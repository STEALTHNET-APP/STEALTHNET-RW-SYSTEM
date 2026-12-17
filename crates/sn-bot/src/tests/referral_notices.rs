use super::reference::{Bench, bench, person, say};
use super::*;
use sn_domain::client::{Languages, Locale};
use sn_domain::ids::ClientId;
use sn_domain::lang;
use sn_domain::module::ModuleId;
use sn_services::bot_content::{ContentUpdate, TranslationUpdate};
use sn_services::settings::ModuleConfigUpdate;

const CREDIT: &str = "notify.referral_credit";
const JOINED: &str = "notify.referral_joined";
const FIRST: &str = "notify.referral_level1";
const SECOND: &str = "notify.referral_level2";
const STANDARD: &str = "Начислено $1.50 за оплату приглашённого друга.";

fn list(texts: &[(&str, &str)]) -> std::collections::BTreeMap<String, Option<String>> {
    texts
        .iter()
        .map(|(key, text)| (key.to_string(), Some(text.to_string())))
        .collect()
}

async fn texts(bench: &Bench, russian: &[(&str, &str)], english: &[(&str, &str)]) {
    bench
        .services
        .bot_content_ops()
        .update_content(
            &ContentUpdate {
                texts: list(russian),
                en: Some(TranslationUpdate {
                    texts: list(english),
                    ..TranslationUpdate::default()
                }),
                ..ContentUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
}

async fn joined_on(bench: &Bench) {
    let on = serde_json::json!({ "notify_joined": true });
    bench
        .services
        .settings_ops()
        .update_module_config(
            ModuleId::Referral,
            &ModuleConfigUpdate {
                config: on.as_object().cloned().unwrap(),
                clear: Vec::new(),
            },
            bench.admin,
        )
        .await
        .unwrap();
}

async fn arrive(bench: &Bench, chat: i64, locale: &str, nick: Option<&str>) -> ClientId {
    handle_update(&bench.ctx, say(chat, &person(chat, locale, nick), "/start")).await;
    client_of(&bench.services, chat).await.unwrap().id
}

async fn code(bench: &Bench, client: ClientId) -> String {
    let mut conn = bench.db.store.conn().await.unwrap();
    referral::ensure_code(&mut conn, client).await.unwrap()
}

async fn queued(bench: &Bench, template: &str) -> Vec<(i64, serde_json::Value)> {
    sqlx::query_as(
        "SELECT (payload ->> 'client_id')::bigint, payload -> 'params' FROM jobs \
         WHERE payload ->> 'template' = $1 ORDER BY id",
    )
    .bind(template)
    .fetch_all(bench.db.store.pool())
    .await
    .unwrap()
}

fn handler(bench: &Bench) -> NotifyHandler {
    NotifyHandler::new(&BotConfig {
        api_base: bench.server.uri(),
        ..BotConfig::default()
    })
}

async fn delivered(
    bench: &Bench,
    to: ClientId,
    template: &str,
    params: serde_json::Value,
) -> String {
    let done = notify(&bench.services, &handler(bench), to, template, params).await;
    assert_eq!(done, JobResult::Done);
    last_text(&bench.server).await
}

fn paid(friend: ClientId, level: i64) -> serde_json::Value {
    serde_json::json!({
        "amount": "$1.50", "level": level, "referral_id": friend.0,
        "payment": "$5.00", "percent": 30
    })
}

#[tokio::test]
async fn без_своих_текстов_об_оплате_пишут_как_раньше_на_любом_уровне() {
    let Some(bench) = bench().await else { return };
    let host = arrive(&bench, 5601, "ru", Some("host")).await;
    let friend = arrive(&bench, 5602, "ru", Some("lena_k")).await;
    let credit = referral::TEMPLATE_CREDIT;
    for level in 1..=3 {
        assert_eq!(
            delivered(&bench, host, credit, paid(friend, level)).await,
            STANDARD
        );
        assert_eq!(last_buttons(&bench.server).await, ["x:referral"]);
    }
    texts(&bench, &[(CREDIT, "Ура, <b>{amount}</b>!")], &[]).await;
    for level in 1..=3 {
        assert_eq!(
            delivered(&bench, host, credit, paid(friend, level)).await,
            "Ура, <b>$1.50</b>!"
        );
    }
    for old in [
        serde_json::json!({ "amount": "$1.50", "level": 1 }),
        serde_json::json!({ "amount": "$1.50" }),
    ] {
        assert_eq!(
            delivered(&bench, host, credit, old).await,
            "Ура, <b>$1.50</b>!"
        );
    }
    assert!(matches!(
        notify(
            &bench.services,
            &handler(&bench),
            host,
            credit,
            serde_json::json!({ "level": 1 })
        )
        .await,
        JobResult::Fail(_)
    ));
    bench.db.cleanup().await;
}

#[tokio::test]
async fn у_каждого_уровня_свой_текст_со_всеми_подстановками_на_двух_языках() {
    let Some(bench) = bench().await else { return };
    bench
        .services
        .settings_ops()
        .update_languages(
            &Languages {
                english: true,
                default: Locale::Ru,
            },
            bench.admin,
        )
        .await
        .unwrap();
    let host = arrive(&bench, 5611, "ru", Some("host")).await;
    let abroad = arrive(&bench, 5612, "en", Some("abroad")).await;
    let friend = arrive(&bench, 5613, "ru", Some("lena_k")).await;
    let all = "{referral}|{payment}|{percent}|{level}|{amount}";
    let first = format!("Первый {all}");
    let second = format!("Второй {all}");
    let one = format!("First {all}");
    let two = format!("Second {all}");
    texts(
        &bench,
        &[
            (JOINED, "Пришёл {referral}|{percent}|{level}"),
            (FIRST, &first),
            (SECOND, &second),
            (CREDIT, "Общий {amount} {level}"),
        ],
        &[
            (JOINED, "Joined {referral}|{percent}|{level}"),
            (FIRST, &one),
            (SECOND, &two),
        ],
    )
    .await;
    let credit = referral::TEMPLATE_CREDIT;
    let tail = |level: i64| format!("@lena_k|$5.00|30|{level}|$1.50");
    for (who, level, expected) in [
        (host, 1, format!("Первый {}", tail(1))),
        (host, 2, format!("Второй {}", tail(2))),
        (host, 3, "Общий $1.50 3".to_string()),
        (abroad, 1, format!("First {}", tail(1))),
        (abroad, 2, format!("Second {}", tail(2))),
        (
            abroad,
            3,
            "You earned $1.50 from a friend's payment.".to_string(),
        ),
    ] {
        assert_eq!(
            delivered(&bench, who, credit, paid(friend, level)).await,
            expected
        );
    }
    let joined = serde_json::json!({ "referral_id": friend.0, "level": 1, "percent": 30 });
    for (who, expected) in [
        (host, "Пришёл @lena_k|30|1"),
        (abroad, "Joined @lena_k|30|1"),
    ] {
        assert_eq!(
            delivered(&bench, who, referral::TEMPLATE_JOINED, joined.clone()).await,
            expected
        );
    }
    bench.db.cleanup().await;
}

#[tokio::test]
async fn имя_друга_в_сообщении_и_строки_без_значений() {
    let Some(bench) = bench().await else { return };
    let host = arrive(&bench, 5621, "ru", Some("host")).await;
    let friend = arrive(&bench, 5622, "ru", Some("a_b_c")).await;
    let joined = |id: i64, percent: Option<i32>| serde_json::json!({ "referral_id": id, "level": 1, "percent": percent });
    let template = referral::TEMPLATE_JOINED;
    assert_eq!(
        delivered(&bench, host, template, joined(friend.0, Some(30))).await,
        "Новый друг по вашей ссылке: @a_b_c."
    );
    sqlx::query(
        "UPDATE client_identities SET meta = '{\"first_name\": \"Аня <3\"}' WHERE client_id = $1",
    )
    .bind(friend.0)
    .execute(bench.db.store.pool())
    .await
    .unwrap();
    assert_eq!(
        delivered(&bench, host, template, joined(friend.0, Some(30))).await,
        "Новый друг по вашей ссылке: Аня &lt;3."
    );
    assert_eq!(
        delivered(&bench, host, template, joined(987_654, Some(30))).await,
        "Новый друг по вашей ссылке: Клиент 987654."
    );
    texts(
        &bench,
        &[
            (JOINED, "Пришёл {referral}.\nВаш процент: {percent}%."),
            (FIRST, "{referral} купил на {payment}"),
        ],
        &[],
    )
    .await;
    assert_eq!(
        delivered(&bench, host, template, joined(friend.0, None)).await,
        "Пришёл Аня &lt;3."
    );
    assert_eq!(
        delivered(
            &bench,
            host,
            referral::TEMPLATE_CREDIT,
            serde_json::json!({ "amount": "$1.50", "level": 1 })
        )
        .await,
        STANDARD
    );
    bench.db.cleanup().await;
}

#[tokio::test]
async fn регистрация_по_ссылке_из_бота_и_сайта_доходит_до_пригласившего() {
    let Some(bench) = bench().await else { return };
    {
        let mut conn = bench.db.store.conn().await.unwrap();
        conn.settings()
            .set(
                sn_domain::settings::keys::BOT_USERNAME,
                &serde_json::json!("stealth_test_bot"),
                None,
            )
            .await
            .unwrap();
    }
    let host = arrive(&bench, 5631, "ru", Some("host")).await;
    let code = code(&bench, host).await;
    let join = |chat: i64, nick: &'static str| {
        let param = format!("/start ref_{code}");
        let bench = &bench;
        async move {
            handle_update(
                &bench.ctx,
                say(chat, &person(chat, "ru", Some(nick)), &param),
            )
            .await;
            bench.services.events().dispatch_pending(50).await.unwrap();
        }
    };
    join(5632, "quiet").await;
    assert_eq!(queued(&bench, referral::TEMPLATE_JOINED).await, []);

    joined_on(&bench).await;
    join(5632, "quiet").await;
    assert_eq!(queued(&bench, referral::TEMPLATE_JOINED).await, []);
    join(5633, "from_bot").await;
    join(5633, "from_bot").await;

    let start = bench
        .services
        .auth()
        .telegram_login_start_with(
            &sn_services::auth::RequestMeta {
                ip: Some("203.0.113.71".into()),
                user_agent: None,
            },
            Some(&code),
        )
        .await
        .unwrap();
    let param = start.link.rsplit_once("?start=").unwrap().1.to_string();
    let visitor = person(5634, "ru", Some("from_site"));
    handle_update(&bench.ctx, say(5634, &visitor, &format!("/start {param}"))).await;
    handle_update(
        &bench.ctx,
        super::reference::press(5635, &visitor, "auth:ok"),
    )
    .await;
    bench.services.events().dispatch_pending(50).await.unwrap();

    let by_hand = arrive(&bench, 5636, "ru", Some("by_hand")).await;
    bench
        .services
        .referral_links()
        .set_referrer(by_hand, host, sn_services::Actor::Admin(bench.admin))
        .await
        .unwrap();
    bench.services.events().dispatch_pending(50).await.unwrap();

    let jobs = queued(&bench, referral::TEMPLATE_JOINED).await;
    assert_eq!(jobs.len(), 2, "{jobs:?}");
    for ((to, params), nick) in jobs.into_iter().zip(["@from_bot", "@from_site"]) {
        assert_eq!(to, host.0);
        assert_eq!(
            delivered(&bench, host, referral::TEMPLATE_JOINED, params).await,
            format!("Новый друг по вашей ссылке: {nick}.")
        );
        assert_eq!(last_buttons(&bench.server).await, ["x:referral"]);
    }
    bench.db.cleanup().await;
}

#[tokio::test]
async fn английское_сообщение_без_имени_друга_показывает_номер() {
    let content = sn_domain::bot_content::Content::default().in_locale(Locale::En);
    let utc = chrono::FixedOffset::east_opt(0).unwrap();
    let shown = lang::scope(Locale::En, async {
        notify::render(
            &content,
            referral::TEMPLATE_JOINED,
            &serde_json::json!({ "referral_id": 17, "level": 1 }),
            utc,
        )
        .unwrap()
        .text
    })
    .await;
    assert_eq!(shown, "A new friend joined with your link: Client 17.");
}
