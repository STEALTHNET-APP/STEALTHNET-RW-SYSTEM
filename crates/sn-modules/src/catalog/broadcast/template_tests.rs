use super::tests::{FakeSender, admin, code, context_with, draft, json_of, owner, png, tg_client};
use super::*;
use crate::registry::ModuleRegistry;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_domain::access::AdminRole;
use sn_store::Store;
use sn_store::testing::test_store;
use tower::ServiceExt;

fn named(name: &str, text: &str, audience: Audience) -> TemplateDraft {
    TemplateDraft {
        name: name.into(),
        draft: draft(text, audience),
    }
}

async fn run(store: &Store, sql: &str, id: i64) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(sql)
        .bind(id)
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn put_key(store: &Store, key: &str) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query("INSERT INTO settings (key, value) VALUES ($1, '{\"name\": \"Старое\"}'::jsonb)")
        .bind(key)
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn keys(store: &Store) -> Vec<String> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT key FROM settings WHERE starts_with(key, 'broadcast.template.') ORDER BY key",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn once_ids(ctx: &ModuleContext) -> Vec<i64> {
    list(ctx, PageRequest::default())
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.id)
        .collect()
}

async fn template_names(ctx: &ModuleContext) -> Vec<String> {
    templates(ctx)
        .await
        .unwrap()
        .into_iter()
        .map(|item| item.name)
        .collect()
}

#[test]
fn название_шаблона_чистится_и_проверяется() {
    assert_eq!(
        clean_template_name("  Плановые \t работы\n ").unwrap(),
        "Плановые работы"
    );
    assert_eq!(
        code(clean_template_name("   ").unwrap_err()),
        "broadcast.invalid"
    );
    assert!(clean_template_name(&"ш".repeat(TEMPLATE_NAME_MAX)).is_ok());
    assert_eq!(
        code(clean_template_name(&"ш".repeat(TEMPLATE_NAME_MAX + 1)).unwrap_err()),
        "broadcast.invalid"
    );
    assert_eq!(
        code(clean_template_name("Скидка\u{7}").unwrap_err()),
        "broadcast.invalid"
    );
    let body: TemplateDraft = serde_json::from_value(serde_json::json!({
        "name": "Новые серверы",
        "text": "Подключили серверы",
        "audience": { "kind": "all" }
    }))
    .unwrap();
    assert_eq!(body.name, "Новые серверы");
    assert_eq!(body.draft.text, "Подключили серверы");
    assert_eq!(body.draft.channel, Channel::Bot);
}

#[tokio::test]
async fn шаблон_создаётся_правится_и_не_попадает_в_разовые() {
    let Some(db) = test_store().await else {
        return;
    };
    let ctx = context_with(&db.store, None, None);
    let made = create_template(
        &ctx,
        &named(
            "  Плановые   работы ",
            "Работы в ночь на субботу",
            Audience::Active,
        ),
        None,
    )
    .await
    .unwrap();
    assert_eq!(made.status, Status::Draft);
    assert_eq!(made.template.as_deref(), Some("Плановые работы"));
    assert_eq!(
        code(
            create_template(&ctx, &named(" ", "Текст", Audience::All), None)
                .await
                .unwrap_err()
        ),
        "broadcast.invalid"
    );
    assert_eq!(
        code(
            create_template(&ctx, &named("Пусто", "<b>оборвано", Audience::All), None)
                .await
                .unwrap_err()
        ),
        "broadcast.invalid"
    );
    let regular = create(&ctx, &draft("Обычный черновик", Audience::All), None)
        .await
        .unwrap();
    assert_eq!(regular.template, None);
    assert_eq!(once_ids(&ctx).await, vec![regular.id]);
    let listed = templates(&ctx).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, made.id);
    assert_eq!(listed[0].name, "Плановые работы");
    assert_eq!(listed[0].preview, "Работы в ночь на субботу");
    assert_eq!(listed[0].audience_label, "С активной подпиской");

    let mut changed = named(
        "Ночные работы",
        "Работы в ночь на воскресенье",
        Audience::All,
    );
    changed.draft.buttons = vec![ButtonSpec {
        text: "Статус".into(),
        url: Some("t.me/status".into()),
        section: None,
        style: None,
        emoji_id: None,
    }];
    let updated = update_template(&ctx, made.id, &changed, None)
        .await
        .unwrap();
    assert_eq!(updated.template.as_deref(), Some("Ночные работы"));
    assert_eq!(updated.text, "Работы в ночь на воскресенье");
    assert_eq!(
        updated.buttons[0].url.as_deref(),
        Some("https://t.me/status")
    );
    assert_eq!(
        code(
            update_template(&ctx, regular.id, &changed, None)
                .await
                .unwrap_err()
        ),
        "broadcast.state"
    );
    let plain = update(&ctx, made.id, &draft("Правка без названия", Audience::All))
        .await
        .unwrap();
    assert_eq!(plain.template.as_deref(), Some("Ночные работы"));
    assert_eq!(once_ids(&ctx).await, vec![regular.id]);

    for name in ["ёлка", "Елена", "абв"] {
        create_template(&ctx, &named(name, "Текст", Audience::All), None)
            .await
            .unwrap();
    }
    assert_eq!(
        template_names(&ctx).await,
        vec!["абв", "Елена", "ёлка", "Ночные работы"]
    );

    delete(&ctx, made.id).await.unwrap();
    assert_eq!(template_names(&ctx).await, vec!["абв", "Елена", "ёлка"]);
    assert_eq!(keys(&db.store).await.len(), 3);
    db.cleanup().await;
}

#[tokio::test]
async fn из_шаблона_создаётся_черновик_а_сам_шаблон_не_отправляется() {
    let Some(db) = test_store().await else {
        return;
    };
    let ctx = context_with(&db.store, Some(FakeSender::new()), None);
    tg_client(&db.store, 9301).await;
    let made = create_template(
        &ctx,
        &named("Новости", "Новые серверы", Audience::All),
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        code(start(&ctx, made.id, None, None).await.unwrap_err()),
        "broadcast.template"
    );
    let now = {
        let mut conn = db.store.conn().await.unwrap();
        crate::catalog::db_now(&mut conn).await.unwrap()
    };
    assert_eq!(
        code(
            start(&ctx, made.id, Some(now + Span::hours(2)), None)
                .await
                .unwrap_err()
        ),
        "broadcast.template"
    );
    assert_eq!(view(&ctx, made.id).await.unwrap().status, Status::Draft);

    let fresh = copy(&ctx, made.id, None).await.unwrap();
    assert_ne!(fresh.id, made.id);
    assert_eq!(fresh.status, Status::Draft);
    assert_eq!(fresh.template, None);
    assert_eq!(fresh.text, "Новые серверы");
    assert_eq!(once_ids(&ctx).await, vec![fresh.id]);
    assert_eq!(template_names(&ctx).await, vec!["Новости"]);

    let scheduled = start(&ctx, fresh.id, Some(now + Span::hours(2)), None)
        .await
        .unwrap();
    assert_eq!(scheduled.status, Status::Scheduled);
    put_key(&db.store, &format!("broadcast.template.{}", fresh.id)).await;
    assert_eq!(view(&ctx, fresh.id).await.unwrap().template, None);
    let back = cancel(&ctx, fresh.id, None).await.unwrap();
    assert_eq!(back.status, Status::Draft);
    assert_eq!(back.template, None);
    assert_eq!(once_ids(&ctx).await, vec![fresh.id]);
    assert_eq!(template_names(&ctx).await, vec!["Новости"]);

    let sent = start(&ctx, fresh.id, None, None).await.unwrap();
    assert_eq!(sent.status, Status::Sending);
    db.cleanup().await;
}

#[tokio::test]
async fn рассылка_сохраняется_шаблоном_копией_и_шаблонов_не_больше_предела() {
    let Some(db) = test_store().await else {
        return;
    };
    let ctx = context_with(&db.store, None, None);
    let image = upload_image(&ctx, &png(640, 480), None).await.unwrap();
    let mut source = draft("Скидка 20% до воскресенья", Audience::Expiring { days: 3 });
    source.image_id = Some(image.id);
    source.buttons = vec![ButtonSpec {
        text: "Продлить".into(),
        url: None,
        section: Some(BotSection::Buy),
        style: Some(ButtonStyle::Success),
        emoji_id: None,
    }];
    let original = create(&ctx, &source, None).await.unwrap();
    run(
        &db.store,
        "UPDATE broadcasts SET status = 'done', started_at = now(), finished_at = now() WHERE id = $1",
        original.id,
    )
    .await;
    assert_eq!(
        code(
            save_template(&ctx, original.id, "  ", None)
                .await
                .unwrap_err()
        ),
        "broadcast.invalid"
    );
    let saved = save_template(&ctx, original.id, "Скидка  на продление", None)
        .await
        .unwrap();
    assert_ne!(saved.id, original.id);
    assert_eq!(saved.status, Status::Draft);
    assert_eq!(saved.template.as_deref(), Some("Скидка на продление"));
    assert_eq!(saved.text, original.text);
    assert_eq!(saved.image.map(|i| i.id), Some(image.id));
    assert_eq!(saved.buttons, original.buttons);
    assert_eq!(saved.audience, original.audience);
    let kept = view(&ctx, original.id).await.unwrap();
    assert_eq!(kept.status, Status::Done);
    assert_eq!(kept.template, None);
    assert_eq!(once_ids(&ctx).await, vec![original.id]);
    let listed = templates(&ctx).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].image.as_ref().map(|i| i.id), Some(image.id));
    assert_eq!(listed[0].buttons.len(), 1);

    for n in 1..TEMPLATES_MAX {
        create_template(
            &ctx,
            &named(&format!("Шаблон {n}"), "Текст", Audience::All),
            None,
        )
        .await
        .unwrap();
    }
    assert_eq!(templates(&ctx).await.unwrap().len(), TEMPLATES_MAX);
    assert_eq!(
        code(
            create_template(&ctx, &named("Лишний", "Текст", Audience::All), None)
                .await
                .unwrap_err()
        ),
        "broadcast.templates_full"
    );
    assert_eq!(
        code(
            save_template(&ctx, original.id, "Лишний", None)
                .await
                .unwrap_err()
        ),
        "broadcast.templates_full"
    );
    delete(&ctx, saved.id).await.unwrap();
    assert!(
        create_template(
            &ctx,
            &named("Снова есть место", "Текст", Audience::All),
            None
        )
        .await
        .is_ok()
    );
    db.cleanup().await;
}

#[tokio::test]
async fn картинка_шаблона_не_удаляется_уборкой() {
    let Some(db) = test_store().await else {
        return;
    };
    let ctx = context_with(&db.store, None, None);
    let image = upload_image(&ctx, &png(640, 480), None).await.unwrap();
    let mut body = named("С картинкой", "Скидка 20%", Audience::All);
    body.draft.image_id = Some(image.id);
    let made = create_template(&ctx, &body, None).await.unwrap();
    run(
        &db.store,
        "UPDATE broadcast_images SET created_at = now() - interval '30 days' WHERE id = $1",
        image.id,
    )
    .await;
    assert_eq!(cleanup(&ctx).await.unwrap(), 0);
    assert_eq!(
        view(&ctx, made.id).await.unwrap().image.map(|i| i.id),
        Some(image.id)
    );
    delete(&ctx, made.id).await.unwrap();
    assert_eq!(cleanup(&ctx).await.unwrap(), 1);
    db.cleanup().await;
}

#[tokio::test]
async fn уборка_забывает_названия_без_живого_черновика() {
    let Some(db) = test_store().await else {
        return;
    };
    let ctx = context_with(&db.store, None, None);
    let made = create_template(&ctx, &named("Живой", "Текст", Audience::All), None)
        .await
        .unwrap();
    let sent = create(&ctx, &draft("Отправленная", Audience::All), None)
        .await
        .unwrap();
    run(
        &db.store,
        "UPDATE broadcasts SET status = 'done', started_at = now(), finished_at = now() WHERE id = $1",
        sent.id,
    )
    .await;
    put_key(&db.store, &format!("broadcast.template.{}", sent.id)).await;
    put_key(&db.store, "broadcast.template.999999").await;
    put_key(&db.store, "broadcast.template.junk").await;
    put_key(&db.store, "broadcast.templates.other").await;
    assert_eq!(view(&ctx, sent.id).await.unwrap().template, None);
    assert_eq!(once_ids(&ctx).await, vec![sent.id]);
    assert_eq!(template_names(&ctx).await, vec!["Живой"]);
    assert_eq!(forget_stale_templates(&ctx).await.unwrap(), 3);
    assert_eq!(
        keys(&db.store).await,
        vec![format!("broadcast.template.{}", made.id)]
    );
    assert_eq!(forget_stale_templates(&ctx).await.unwrap(), 0);
    let mut conn = db.store.conn().await.unwrap();
    let other: Option<String> =
        sqlx::query_scalar("SELECT key FROM settings WHERE key = 'broadcast.templates.other'")
            .fetch_optional(conn.conn())
            .await
            .unwrap();
    assert!(other.is_some());
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn после_отката_шаблон_это_обычный_черновик() {
    let Some(db) = test_store().await else {
        return;
    };
    let ctx = context_with(&db.store, Some(FakeSender::new()), None);
    tg_client(&db.store, 9311).await;
    let made = create_template(&ctx, &named("Акция", "Скидка 20%", Audience::All), None)
        .await
        .unwrap();
    let mut conn = db.store.conn().await.unwrap();
    let row: (String, Option<i64>, Option<i64>) =
        sqlx::query_as("SELECT status, rule_id, contest_message_id FROM broadcasts WHERE id = $1")
            .bind(made.id)
            .fetch_one(conn.conn())
            .await
            .unwrap();
    drop(conn);
    assert_eq!(row, ("draft".to_string(), None, None));
    let key = format!("broadcast.template.{}", made.id);
    assert_eq!(keys(&db.store).await, vec![key.clone()]);

    let mut conn = db.store.conn().await.unwrap();
    let removed = conn.settings().delete(&key).await.unwrap();
    drop(conn);
    assert!(removed);
    assert_eq!(view(&ctx, made.id).await.unwrap().template, None);
    assert_eq!(once_ids(&ctx).await, vec![made.id]);
    assert!(templates(&ctx).await.unwrap().is_empty());
    assert_eq!(
        start(&ctx, made.id, None, None).await.unwrap().status,
        Status::Sending
    );
    db.cleanup().await;
}

#[tokio::test]
async fn шаблоны_через_админку() {
    let Some(db) = test_store().await else {
        return;
    };
    owner(&db).await;
    let ctx = context_with(&db.store, Some(FakeSender::new()), None);
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.admin_router(ctx.clone());
    let call = |method: &str, uri: &str, role: AdminRole, body: Option<serde_json::Value>| {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("/broadcast{uri}"))
            .extension(admin(role));
        if body.is_some() {
            request = request.header("content-type", "application/json");
        }
        request
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap()
    };
    let denied = router
        .clone()
        .oneshot(call("GET", "/templates", AdminRole::Support, None))
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let options = json_of(
        router
            .clone()
            .oneshot(call("GET", "/options", AdminRole::Admin, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(options["limits"]["template_name"], TEMPLATE_NAME_MAX);
    assert_eq!(options["limits"]["templates"], TEMPLATES_MAX);
    let unnamed = router
        .clone()
        .oneshot(call(
            "POST",
            "/templates",
            AdminRole::Admin,
            Some(serde_json::json!({ "text": "Текст", "audience": { "kind": "all" } })),
        ))
        .await
        .unwrap();
    assert_eq!(unnamed.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json_of(unnamed).await["error"]["code"], "broadcast.invalid");
    let created = router
        .clone()
        .oneshot(call(
            "POST",
            "/templates",
            AdminRole::Admin,
            Some(serde_json::json!({
                "name": "Плановые работы",
                "text": "Работы в ночь на субботу",
                "audience": { "kind": "all" }
            })),
        ))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::OK);
    let created = json_of(created).await;
    assert_eq!(created["template"], "Плановые работы");
    assert_eq!(created["status"], "draft");
    let id = created["id"].as_i64().unwrap();
    let updated = json_of(
        router
            .clone()
            .oneshot(call(
                "PUT",
                &format!("/templates/{id}"),
                AdminRole::Admin,
                Some(serde_json::json!({
                    "name": "Ночные работы",
                    "text": "Работы в ночь на воскресенье",
                    "audience": { "kind": "all" }
                })),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(updated["template"], "Ночные работы");
    let send = router
        .clone()
        .oneshot(call(
            "POST",
            &format!("/broadcasts/{id}/send"),
            AdminRole::Admin,
            Some(serde_json::json!({})),
        ))
        .await
        .unwrap();
    assert_eq!(send.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json_of(send).await["error"]["code"], "broadcast.template");
    let fresh = json_of(
        router
            .clone()
            .oneshot(call(
                "POST",
                &format!("/broadcasts/{id}/copy"),
                AdminRole::Admin,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(fresh["template"], serde_json::Value::Null);
    let fresh_id = fresh["id"].as_i64().unwrap();
    let saved = router
        .clone()
        .oneshot(call(
            "POST",
            &format!("/broadcasts/{fresh_id}/template"),
            AdminRole::Admin,
            Some(serde_json::json!({ "name": "Копия" })),
        ))
        .await
        .unwrap();
    assert_eq!(saved.status(), StatusCode::OK);
    assert_eq!(json_of(saved).await["template"], "Копия");
    let listed = json_of(
        router
            .clone()
            .oneshot(call("GET", "/templates", AdminRole::Admin, None))
            .await
            .unwrap(),
    )
    .await;
    let names: Vec<&str> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["Копия", "Ночные работы"]);
    let once = json_of(
        router
            .clone()
            .oneshot(call("GET", "/broadcasts", AdminRole::Admin, None))
            .await
            .unwrap(),
    )
    .await;
    let once: Vec<i64> = once["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_i64().unwrap())
        .collect();
    assert_eq!(once, vec![fresh_id]);
    let not_template = router
        .clone()
        .oneshot(call(
            "PUT",
            &format!("/templates/{fresh_id}"),
            AdminRole::Admin,
            Some(serde_json::json!({
                "name": "Так нельзя",
                "text": "Текст",
                "audience": { "kind": "all" }
            })),
        ))
        .await
        .unwrap();
    assert_eq!(not_template.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        json_of(not_template).await["error"]["code"],
        "broadcast.state"
    );
    let removed = router
        .clone()
        .oneshot(call(
            "DELETE",
            &format!("/broadcasts/{id}"),
            AdminRole::Admin,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(removed.status(), StatusCode::OK);
    let listed = json_of(
        router
            .clone()
            .oneshot(call("GET", "/templates", AdminRole::Admin, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);
    db.cleanup().await;
}
