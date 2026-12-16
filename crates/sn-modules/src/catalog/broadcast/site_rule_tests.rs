use super::auto::{self, Rule, RuleDraft, Trigger};
use super::auto_promo::{Personal, RulePromo};
use super::auto_promo_tests::{
    code_of, exec, exec_at, lapse, module, now_of, paid_order, plain_draft, rule_draft, send,
};
use super::site::{self, Mark, RuleMarks, RuleShow};
use super::site_tests::{feed, news, rows, texts_for};
use super::tests::{
    FakeMail, FakeSender, admin, code, context_with, json_of, mail_client, owner, tg_client,
};
use super::*;
use crate::catalog::testing;
use crate::registry::ModuleRegistry;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_domain::access::AdminRole;
use sn_store::Store;
use sn_store::testing::test_store;
use tower::ServiceExt;

const CARD: RuleShow = RuleShow {
    shown: true,
    card: true,
    days: 3,
};

fn with_card(draft: RuleDraft) -> RuleDraft {
    RuleDraft {
        site: Some(CARD),
        ..draft
    }
}

async fn made(ctx: &ModuleContext, draft: &RuleDraft) -> Rule {
    create_rule(ctx, draft, None).await.unwrap()
}

async fn age(store: &Store, client: ClientId, days: i64) {
    exec(
        store,
        &format!(
            "UPDATE broadcast_recipients SET done_at = done_at - interval '{days} days' WHERE client_id = $1"
        ),
        client.0,
    )
    .await;
}

async fn order(store: &Store, client: ClientId, kind: &str, at: DateTime<Utc>) {
    paid_order(store, client, at).await;
    exec(
        store,
        &format!("UPDATE orders SET kind = '{kind}' WHERE client_id = $1"),
        client.0,
    )
    .await;
}

#[tokio::test]
async fn правило_повторяется_на_сайте_и_доходит_до_тех_кому_не_написать() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    site::switch(&ctx, true, None).await.unwrap();
    let now = now_of(store).await;
    let chat = tg_client(store, 5101).await;
    let stopped = tg_client(store, 5102).await;
    exec(
        store,
        "UPDATE clients SET bot_unreachable = true WHERE id = $1",
        stopped.0,
    )
    .await;
    let mail = mail_client(store, None, Some("only@example.com")).await;
    let plain = testing::client(store).await;
    for client in [chat, stopped, mail, plain] {
        lapse(store, client, 30, now).await;
    }
    let rule = made(&ctx, &plain_draft(Trigger::Lapsed, 30)).await;
    assert_eq!(rule.site, RuleShow::default());
    let report = auto::check(&ctx, now).await.unwrap();
    assert_eq!((report.cases, report.queued), (4, 1));
    assert_eq!(rows(store, "broadcast_site_clients").await, 3);
    for client in [stopped, mail, plain] {
        assert_eq!(texts_for(&ctx, client).await, vec!["Возвращайтесь"]);
        let seen = news(&ctx, client).await;
        assert_eq!((seen.unread, seen.card), (1, None));
    }
    assert!(texts_for(&ctx, chat).await.is_empty());
    send(&ctx, store, &sender).await;
    assert_eq!(sender.chats(), vec![5101]);
    assert_eq!(texts_for(&ctx, chat).await, vec!["Возвращайтесь"]);

    let twice = lapse(store, plain, 30, now - Span::minutes(5)).await;
    assert!(twice > 0);
    auto::check(&ctx, now).await.unwrap();
    assert_eq!(texts_for(&ctx, plain).await, vec!["Возвращайтесь"]);

    let rule = auto::rule(&ctx, rule.id).await.unwrap();
    assert_eq!(rule.stats.unreachable, 3);
    assert_eq!(rule.site_marks, RuleMarks::default());
    assert_eq!(site::read(&ctx, plain, None).await.unwrap(), Some(0));
    assert_eq!(
        auto::rule(&ctx, rule.id).await.unwrap().site_marks,
        RuleMarks {
            seen: 1,
            ..RuleMarks::default()
        }
    );
}

#[tokio::test]
async fn пока_показ_выключен_правило_на_сайт_ничего_не_пишет() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let chat = tg_client(store, 5201).await;
    let plain = testing::client(store).await;
    for client in [chat, plain] {
        lapse(store, client, 30, now).await;
    }
    made(&ctx, &with_card(plain_draft(Trigger::Lapsed, 30))).await;
    let report = auto::check(&ctx, now).await.unwrap();
    assert_eq!((report.cases, report.queued), (2, 1));
    send(&ctx, store, &sender).await;
    assert_eq!(rows(store, "broadcast_site_clients").await, 0);
    assert_eq!(site::news(&ctx, chat).await.unwrap(), None);

    site::switch(&ctx, true, None).await.unwrap();
    assert_eq!(texts_for(&ctx, chat).await, vec!["Возвращайтесь"]);
    let past = news(&ctx, chat).await;
    assert_eq!((past.unread, past.card), (0, None));
    assert!(texts_for(&ctx, plain).await.is_empty());
}

#[tokio::test]
async fn переключатель_правила_действует_и_на_отправленное() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    site::switch(&ctx, true, None).await.unwrap();
    let now = now_of(store).await;
    let chat = tg_client(store, 5301).await;
    let plain = testing::client(store).await;
    for client in [chat, plain] {
        lapse(store, client, 30, now).await;
    }
    let draft = plain_draft(Trigger::Lapsed, 30);
    let rule = made(&ctx, &draft).await;
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;

    let show = |site: Option<RuleShow>| RuleDraft {
        site,
        ..draft.clone()
    };
    let hidden = RuleShow {
        shown: false,
        card: true,
        days: 5,
    };
    let saved = auto::update_rule(&ctx, rule.id, &show(Some(hidden)), None)
        .await
        .unwrap();
    assert_eq!(
        saved.site,
        RuleShow {
            card: false,
            ..hidden
        }
    );
    for client in [chat, plain] {
        assert!(texts_for(&ctx, client).await.is_empty());
        assert_eq!(news(&ctx, client).await.unread, 0);
    }
    let late = testing::client(store).await;
    lapse(store, late, 30, now).await;
    auto::check(&ctx, now).await.unwrap();

    let kept = auto::update_rule(&ctx, rule.id, &show(None), None)
        .await
        .unwrap();
    assert_eq!(kept.site, saved.site);
    auto::update_rule(&ctx, rule.id, &show(Some(CARD)), None)
        .await
        .unwrap();
    for client in [chat, plain] {
        assert!(news(&ctx, client).await.card.is_some());
    }
    assert!(texts_for(&ctx, late).await.is_empty());
    assert_eq!(sender.chats(), vec![5301]);
}

#[tokio::test]
async fn карточка_правила_закрывается_и_гаснет_когда_устарела() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let long_ago = now_of(store).await - Span::days(60);
    site::switch(&ctx, true, None).await.unwrap();
    exec_at(
        store,
        "UPDATE settings SET value = jsonb_set(value, '{since}', to_jsonb($2::timestamptz)) \
         WHERE key = 'broadcast.site' AND $1 = 0",
        0,
        long_ago,
    )
    .await;
    let now = now_of(store).await;
    let mut clients = Vec::new();
    for chat in 5401..=5405 {
        let client = tg_client(store, chat).await;
        lapse(store, client, 30, now).await;
        clients.push(client);
    }
    let [closed, old, bought, topped, other] = clients[..] else {
        unreachable!()
    };
    let draft = with_card(plain_draft(Trigger::Lapsed, 30));
    let rule = made(&ctx, &draft).await;
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    for client in &clients {
        let news = news(&ctx, *client).await;
        assert_eq!(news.unread, 1);
        assert_eq!(news.card.unwrap().text, "Возвращайтесь");
    }

    let id = news(&ctx, closed).await.card.unwrap().id;
    site::mark(&ctx, closed, id, Mark::Seen).await.unwrap();
    assert!(news(&ctx, closed).await.card.is_some());
    assert_eq!(
        site::mark(&ctx, closed, id, Mark::Closed).await.unwrap(),
        Some(0)
    );
    assert_eq!(news(&ctx, closed).await.card, None);
    assert_eq!(texts_for(&ctx, closed).await, vec!["Возвращайтесь"]);
    assert_eq!(
        auto::rule(&ctx, rule.id).await.unwrap().site_marks,
        RuleMarks {
            seen: 1,
            closed: 1,
            clicked: 0
        }
    );

    age(store, old, 2).await;
    assert!(news(&ctx, old).await.card.is_some());
    age(store, old, 2).await;
    let aged = news(&ctx, old).await;
    assert_eq!((aged.unread, aged.card), (1, None));

    let later = now_of(store).await + Span::seconds(1);
    order(store, topped, "topup", later).await;
    assert!(news(&ctx, topped).await.card.is_some());
    order(store, topped, "module", later).await;
    assert!(news(&ctx, topped).await.card.is_some());
    order(store, bought, "renewal", later).await;
    assert_eq!(news(&ctx, bought).await.card, None);
    assert_eq!(feed(&ctx, bought).await.items.len(), 1);

    auto::switch_rule(&ctx, rule.id, false, None).await.unwrap();
    let after = news(&ctx, other).await;
    assert_eq!((after.unread, after.card), (1, None));
    auto::switch_rule(&ctx, rule.id, true, None).await.unwrap();
    assert!(news(&ctx, other).await.card.is_some());
    auto::delete_rule(&ctx, rule.id, None).await.unwrap();
    assert_eq!(news(&ctx, other).await.card, None);
    assert_eq!(texts_for(&ctx, other).await, vec!["Возвращайтесь"]);
}

#[tokio::test]
async fn личная_скидка_видна_на_сайте_а_карточка_живёт_пока_живёт_скидка() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    site::switch(&ctx, true, None).await.unwrap();
    let now = now_of(store).await;
    let first = tg_client(store, 5501).await;
    let second = tg_client(store, 5502).await;
    let plain = testing::client(store).await;
    for client in [first, second, plain] {
        lapse(store, client, 30, now).await;
    }
    let own = |once: bool, days: u16| RulePromo {
        percent: 15,
        days,
        personal: Some(Personal { once }),
        ..RulePromo::default()
    };
    made(
        &ctx,
        &with_card(RuleDraft {
            promo: Some(own(true, 7)),
            ..plain_draft(Trigger::Lapsed, 30)
        }),
    )
    .await;
    let report = auto::check(&ctx, now).await.unwrap();
    assert_eq!((report.cases, report.queued), (3, 2));
    assert!(texts_for(&ctx, first).await.is_empty());
    send(&ctx, store, &sender).await;

    for client in [first, second] {
        let text = texts_for(&ctx, client).await.remove(0);
        assert!(
            text.starts_with(
                "Возвращайтесь\n\nУ вас личная скидка 15% на одну оплату подписки, действует до "
            ) && text.ends_with(". Она применится сама."),
            "{text}"
        );
        assert_eq!(news(&ctx, client).await.card.unwrap().text, text);
    }
    assert!(texts_for(&ctx, plain).await.is_empty());

    exec(
        store,
        "UPDATE client_discounts SET revoked_at = now() WHERE client_id = $1",
        first.0,
    )
    .await;
    let revoked = news(&ctx, first).await;
    assert_eq!((revoked.unread, revoked.card), (1, None));
    assert_eq!(feed(&ctx, first).await.items.len(), 1);
    exec(
        store,
        "DELETE FROM client_discounts WHERE client_id = $1",
        second.0,
    )
    .await;
    assert!(texts_for(&ctx, second).await.is_empty());

    let third = tg_client(store, 5503).await;
    lapse(store, third, 40, now).await;
    made(
        &ctx,
        &RuleDraft {
            promo: Some(own(false, 0)),
            text: "Минус {discount}".into(),
            ..plain_draft(Trigger::Lapsed, 40)
        },
    )
    .await;
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    assert_eq!(texts_for(&ctx, third).await, vec!["Минус 15%"]);
}

#[tokio::test]
async fn карточка_с_промокодом_гаснет_вместе_с_кодом() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    site::switch(&ctx, true, None).await.unwrap();
    module(store, "promo", true).await;
    let now = now_of(store).await;
    let client = tg_client(store, 5601).await;
    lapse(store, client, 30, now).await;
    made(
        &ctx,
        &with_card(rule_draft(Trigger::Lapsed, 30, Channel::Bot)),
    )
    .await;
    auto::check(&ctx, now).await.unwrap();
    assert_eq!(news(&ctx, client).await, site::News::default());
    send(&ctx, store, &sender).await;
    let issued = code_of(store, client).await;
    let card = news(&ctx, client).await.card.unwrap();
    assert!(card.text.contains(&issued.code), "{}", card.text);
    exec(
        store,
        "UPDATE promo_codes SET valid_until = now() - interval '1 minute' WHERE id = $1",
        issued.id,
    )
    .await;
    let over = news(&ctx, client).await;
    assert_eq!((over.unread, over.card), (1, None));
    assert!(texts_for(&ctx, client).await[0].contains(&issued.code));
}

#[tokio::test]
async fn письмо_по_правилу_есть_в_ленте() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let mail = FakeMail::new();
    let ctx = context_with(store, None, Some(mail.clone()));
    site::switch(&ctx, true, None).await.unwrap();
    let now = now_of(store).await;
    let client = mail_client(store, None, Some("who@example.com")).await;
    let plain = testing::client(store).await;
    for client in [client, plain] {
        lapse(store, client, 30, now).await;
    }
    made(
        &ctx,
        &RuleDraft {
            channel: Channel::Email,
            subject: Some("Давно не виделись".into()),
            ..plain_draft(Trigger::Lapsed, 30)
        },
    )
    .await;
    let report = auto::check(&ctx, now).await.unwrap();
    assert_eq!((report.cases, report.queued), (2, 1));
    assert_eq!(texts_for(&ctx, plain).await, vec!["Возвращайтесь"]);
}

#[tokio::test]
async fn настройки_показа_правила_проверяются_и_приходят_в_ответе() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    owner(&db).await;
    module(store, "broadcast", true).await;
    let ctx = context_with(store, None, None);
    let panel =
        Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap()).admin_router(ctx.clone());
    let manage = |method: &str, uri: &str, body: serde_json::Value| {
        Request::builder()
            .method(method)
            .uri(format!("/broadcast{uri}"))
            .header("content-type", "application/json")
            .extension(admin(AdminRole::Admin))
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let body = |site: serde_json::Value| {
        serde_json::json!({
            "trigger": "lapsed", "amount": 30, "channel": "bot", "text": "Возвращайтесь", "site": site,
        })
    };
    let made = panel
        .clone()
        .oneshot(manage("POST", "/auto", body(serde_json::Value::Null)))
        .await
        .unwrap();
    assert_eq!(made.status(), StatusCode::OK);
    let made = json_of(made).await;
    assert_eq!(
        made["site"],
        serde_json::json!({ "shown": true, "card": false, "days": 3 })
    );
    assert_eq!(
        made["site_marks"],
        serde_json::json!({ "seen": 0, "closed": 0, "clicked": 0 })
    );
    let id = made["id"].as_i64().unwrap();
    let saved = panel
        .clone()
        .oneshot(manage(
            "PUT",
            &format!("/auto/{id}"),
            body(serde_json::json!({ "shown": true, "card": true, "days": 7 })),
        ))
        .await
        .unwrap();
    assert_eq!(
        json_of(saved).await["site"],
        serde_json::json!({ "shown": true, "card": true, "days": 7 })
    );
    for days in [0, 91] {
        let wrong = panel
            .clone()
            .oneshot(manage(
                "PUT",
                &format!("/auto/{id}"),
                body(serde_json::json!({ "shown": true, "card": true, "days": days })),
            ))
            .await
            .unwrap();
        assert_eq!(wrong.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
    let only = RuleDraft {
        channel: Channel::Site,
        ..plain_draft(Trigger::Lapsed, 30)
    };
    assert_eq!(
        code(create_rule(&ctx, &only, None).await.unwrap_err()),
        "broadcast.invalid"
    );
}
