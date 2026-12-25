use super::*;
use sn_domain::access::{AdminPrincipal, AdminRole, Permission};
use sn_domain::ids::AdminId;
use sn_domain::money::Money;
use sn_domain::order::{NewOrder, OrderKind, PurchaseIntent};
use sn_domain::payment::{NewPayment, ProviderId, providers};
use sn_domain::pricing::topup_quote;
use sn_domain::settings::keys;
use sn_services::admin_bot::AdminBotUpdate;
use sn_services::admin_link::LinkConfirm;
use sn_services::auth::RequestMeta;

const PASSWORD: &str = "пароль-владельца-меню";
const EMAIL: &str = "owner@example.com";
const USER: i64 = 9_501;

async fn prepare(services: &Services, enabled: bool) -> AdminId {
    {
        let mut conn = services.store().conn().await.unwrap();
        for (key, value) in [
            (keys::BOT_USERNAME, serde_json::json!("stealth_test_bot")),
            (
                keys::PUBLIC_URL,
                serde_json::json!("https://vpn.example.com"),
            ),
        ] {
            conn.settings().set(key, &value, None).await.unwrap();
        }
    }
    services.reload().await.unwrap();
    let owner = services
        .auth()
        .upsert_owner(EMAIL, PASSWORD)
        .await
        .unwrap()
        .0;
    switch(services, owner, enabled).await;
    owner
}

async fn switch(services: &Services, owner: AdminId, enabled: bool) {
    services
        .admin_bot()
        .update(&AdminBotUpdate { enabled }, owner)
        .await
        .unwrap();
}

async fn login(services: &Services, email: &str) -> AdminPrincipal {
    services
        .auth()
        .admin_login(email, PASSWORD, None, &RequestMeta::default())
        .await
        .unwrap()
        .principal
}

async fn issue(services: &Services, actor: &AdminPrincipal) -> String {
    services
        .admin_bot()
        .start(
            actor,
            &LinkConfirm {
                password: PASSWORD.into(),
                code: None,
            },
        )
        .await
        .unwrap()
        .link
        .rsplit_once("?start=")
        .unwrap()
        .1
        .to_string()
}

async fn allowed(services: &Services, user: i64) -> bool {
    services
        .admin_bot()
        .principal(user)
        .await
        .unwrap()
        .is_some()
}

#[tokio::test]
async fn администратор_привязывает_telegram_по_ссылке() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    prepare(&services, true).await;
    let param = issue(&services, &login(&services, EMAIL).await).await;
    handle_update(&ctx, text_update(1, USER, &format!("/start {param}"))).await;
    let text = last_text(&server).await;
    for part in [
        "Привязка Telegram к админке",
        "Администратор на vpn.example.com: o***@example.com",
        "Ваш Telegram: Алексей (@morozov_a, Telegram 9501)",
        "Если привязку начинали не вы",
    ] {
        assert!(text.contains(part), "{text}");
    }
    assert!(!text.contains("owner@"), "{text}");
    assert_eq!(last_labels(&server).await, ["Привязать", "Отменить"]);
    let buttons = last_buttons(&server).await;
    assert!(buttons.iter().all(|b| b.len() <= 64));
    assert!(!allowed(&services, USER).await);
    handle_update(&ctx, callback_update(2, USER, &buttons[0])).await;
    assert!(
        last_text(&server)
            .await
            .contains("Telegram привязан к админке")
    );
    assert_eq!(last_labels(&server).await, ["Открыть сводку"]);
    assert_eq!(last_buttons(&server).await, ["adm"]);
    assert!(allowed(&services, USER).await);
    assert!(
        client_of(&services, USER).await.is_none(),
        "привязка не заводит клиента"
    );
    handle_update(&ctx, callback_update(3, USER, &buttons[0])).await;
    assert!(
        last_text(&server)
            .await
            .contains("Telegram привязан к админке")
    );
    handle_update(&ctx, callback_update(4, USER + 1, &buttons[0])).await;
    assert!(last_text(&server).await.contains("уже использована"));
    assert!(!allowed(&services, USER + 1).await);
    db.cleanup().await;
}

#[tokio::test]
async fn отменённая_и_подделанная_привязка_ничего_не_открывает() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let owner = prepare(&services, true).await;
    let actor = login(&services, EMAIL).await;
    let param = issue(&services, &actor).await;
    handle_update(&ctx, text_update(1, USER, &format!("/start {param}"))).await;
    let buttons = last_buttons(&server).await;
    handle_update(&ctx, callback_update(2, USER, &buttons[1])).await;
    assert!(last_text(&server).await.contains("Привязка отменена"));
    handle_update(&ctx, callback_update(3, USER, &buttons[0])).await;
    assert!(last_text(&server).await.contains("уже использована"));
    for (n, data) in ["adl:ok:", "adl:", "adl:ok:zz", "adl:ok:0123"]
        .into_iter()
        .enumerate()
    {
        handle_update(&ctx, callback_update(10 + n as i64, USER, data)).await;
        assert!(!allowed(&services, USER).await, "{data}");
    }
    let param = issue(&services, &actor).await;
    switch(&services, owner, false).await;
    handle_update(&ctx, text_update(20, USER, &format!("/start {param}"))).await;
    let text = last_text(&server).await;
    assert!(text.contains("устарела"), "{text}");
    assert!(!text.contains("example.com"), "{text}");
    db.cleanup().await;
}

struct Desk {
    db: TestDb,
    services: Services,
    server: MockServer,
    ctx: BotCtx,
    owner: AdminId,
    buyer: ClientId,
}

async fn profile_client(services: &Services, id: i64, first: &str, username: &str) -> ClientId {
    services
        .clients()
        .ensure_telegram(
            &TelegramProfile {
                id,
                username: Some(username.into()),
                first_name: Some(first.into()),
                last_name: None,
                language_code: Some("ru".into()),
                is_premium: false,
            },
            RegistrationSource::Bot,
            None,
        )
        .await
        .unwrap()
        .0
        .id
}

async fn pay(services: &Services, client: ClientId, minor: i64, paid: bool) {
    let amount = Money::new(minor, services.settings().currency);
    let mut tx = services.store().begin().await.unwrap();
    let order = tx
        .orders()
        .create(&NewOrder {
            client_id: client,
            subscription_id: None,
            kind: OrderKind::TopUp,
            intent: PurchaseIntent::TopUp { amount },
            quote: topup_quote(amount, services.settings().topup_limits()).unwrap(),
            snapshot: None,
        })
        .await
        .unwrap();
    let payment = tx
        .payments()
        .create(&NewPayment {
            order_id: order.id,
            client_id: client,
            provider: ProviderId::from(providers::CRYPTOPAY),
            till: Default::default(),
            method: None,
            amount: amount.into(),
            expires_at: None,
        })
        .await
        .unwrap();
    if paid {
        sqlx::query("UPDATE payments SET status = 'paid', paid_at = now() WHERE id = $1")
            .bind(payment.id.0)
            .execute(tx.conn())
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
}

async fn desk() -> Option<Desk> {
    let (db, services, server, ctx) = setup().await?;
    let owner = prepare(&services, true).await;
    let param = issue(&services, &login(&services, EMAIL).await).await;
    services
        .admin_bot()
        .confirm(
            &param,
            &TelegramProfile {
                id: USER,
                username: None,
                first_name: Some("Алексей".into()),
                last_name: None,
                language_code: None,
                is_premium: false,
            },
        )
        .await
        .unwrap();
    let buyer = profile_client(&services, 9_601, "Анна <Север>", "anna_demo").await;
    pay(&services, buyer, 1_900, true).await;
    pay(&services, buyer, 1_700, false).await;
    Some(Desk {
        db,
        services,
        server,
        ctx,
        owner,
        buyer,
    })
}

impl Desk {
    async fn press(&self, n: i64, from: i64, data: &str) -> String {
        handle_update(&self.ctx, callback_update(n, from, data)).await;
        last_text(&self.server).await
    }

    async fn write(&self, n: i64, from: i64, text: &str) -> String {
        handle_update(&self.ctx, text_update(n, from, text)).await;
        last_text(&self.server).await
    }

    async fn labels(&self) -> Vec<String> {
        last_labels(&self.server).await
    }

    async fn role(&self, role: AdminRole, permissions: &[Permission]) {
        let mut conn = self.services.store().conn().await.unwrap();
        conn.admins()
            .set_role(self.owner, role, permissions)
            .await
            .unwrap();
    }

    fn card(&self) -> String {
        format!("adm:c:{}", self.buyer.0)
    }

    fn paid(&self) -> String {
        sn_domain::format::money_exact(Money::new(1_900, self.services.settings().currency))
    }
}

#[tokio::test]
async fn кнопку_админка_видит_только_привязанный_администратор() {
    let Some(desk) = desk().await else { return };
    let menu = |labels: &[String]| labels.iter().any(|label| label == "Админка");
    desk.write(1, USER, "/start").await;
    let mut own = desk.labels().await;
    assert!(menu(&own), "{own:?}");
    desk.write(2, 9_601, "/start").await;
    assert!(!menu(&desk.labels().await));
    switch(&desk.services, desk.owner, false).await;
    desk.press(3, USER, "m").await;
    let off = desk.labels().await;
    assert!(!menu(&off));
    own.retain(|label| label != "Админка");
    assert_eq!(own, off, "остальное меню не меняется");
    desk.db.cleanup().await;
}

#[tokio::test]
async fn в_дополнительном_боте_админки_нет() {
    let Some(desk) = desk().await else { return };
    assert!(desk.press(1, USER, "adm").await.contains("Выручка"));
    let extra = sn_services::ExtraBot {
        bot_id: 777_001,
        token: ["777001", "EXTRA-secret-token"].join(":"),
    };
    let ctx = BotCtx {
        services: desk.services.scoped_to(&extra),
        ..desk.ctx.clone()
    };
    handle_update(&ctx, text_update(2, USER, "/start")).await;
    assert!(!desk.labels().await.iter().any(|label| label == "Админка"));
    for (n, data) in ["adm", "adm:p", &desk.card()].into_iter().enumerate() {
        handle_update(&ctx, callback_update(3 + n as i64, USER, data)).await;
        let text = last_text(&desk.server).await;
        assert!(!text.contains("Выручка"), "{data}: {text}");
        assert!(!text.contains("платежи"), "{data}: {text}");
        assert!(!text.contains("Анна"), "{data}: {text}");
    }
    desk.db.cleanup().await;
}

#[tokio::test]
async fn сводка_карточка_и_платежи_владельца() {
    let Some(desk) = desk().await else { return };
    let text = desk.press(1, USER, "adm").await;
    for part in [
        "<b>Админка</b> · сегодня, ",
        &format!("Выручка: <b>{}</b>, 1 оплата", desk.paid()),
        "Вчера к этому времени",
        "Новые клиенты: <b>1</b>, уже с оплатой 1",
        "Ждут ответа в поддержке: <b>0</b>",
        "Активные подписки: 0",
        "Закончатся в ближайшие 3\u{a0}дня: 0",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert_eq!(
        desk.labels().await,
        [
            "Найти клиента",
            "Платежи",
            "Обновить",
            "Открыть в админке",
            "‹ В главное меню"
        ]
    );
    let raw = sent(&desk.server).await.last().unwrap().to_string();
    assert!(raw.contains("\"url\":\"https://vpn.example.com/admin\""));
    assert!(!raw.contains("web_app"), "{raw}");

    let text = desk.press(2, USER, "adm:p").await;
    assert!(text.contains("Последние платежи"), "{text}");
    assert!(text.contains("1. <b>"), "{text}");
    assert!(text.contains("ждёт оплаты"), "{text}");
    assert!(text.contains("оплачен"), "{text}");
    assert!(text.contains("Анна &lt;Север&gt;"), "{text}");
    assert!(text.contains("пополнение баланса"), "{text}");
    let labels = desk.labels().await;
    assert_eq!(labels, ["1", "2", "‹ Админка", "Открыть в админке"]);
    assert!(last_buttons(&desk.server).await.contains(&desk.card()));

    let text = desk.press(3, USER, &desk.card()).await;
    for part in [
        "<b>Анна &lt;Север&gt;</b>",
        "@anna_demo",
        "<code>9601</code>",
        "Подписки нет",
        "Баланс: ",
        "1 платёж",
    ] {
        assert!(
            text.contains(part) || text.contains(&part.replace(' ', "\u{a0}")),
            "{part}: {text}"
        );
    }
    let raw = sent(&desk.server).await.last().unwrap().to_string();
    assert!(raw.contains(&format!(
        "https://vpn.example.com/admin/clients/{}",
        desk.buyer.0
    )));

    for _ in 0..5 {
        pay(&desk.services, desk.buyer, 1_800, true).await;
    }
    let text = desk
        .press(4, USER, &format!("adm:cp:{}", desk.buyer.0))
        .await;
    assert!(text.contains("Платежи клиента"), "{text}");
    assert!(!text.contains("Анна"), "{text}");
    assert_eq!(
        desk.labels().await,
        ["Ещё", "‹ К клиенту", "Открыть в админке"]
    );
    let more = last_buttons(&desk.server).await[0].clone();
    let text = desk.press(5, USER, &more).await;
    assert!(
        text.contains("2. <b>") && !text.contains("3. <b>"),
        "{text}"
    );
    assert_eq!(
        desk.labels().await,
        ["К новым", "‹ К клиенту", "Открыть в админке"]
    );
    let text = desk.press(6, USER, "adm:c:999999999").await;
    assert_eq!(text, "Такого клиента больше нет.");
    desk.db.cleanup().await;
}

#[tokio::test]
async fn поиск_ждёт_запрос_и_гаснет_сам() {
    let Some(desk) = desk().await else { return };
    let text = desk.press(1, USER, "adm:f").await;
    assert!(text.contains("Пришлите ник, имя, почту"), "{text}");
    let text = desk.write(2, USER, "anna_demo").await;
    assert!(text.contains("Анна &lt;Север&gt;"), "{text}");
    let text = desk.write(3, USER, "anna_demo").await;
    assert!(
        !text.contains("Анна"),
        "после карточки поиск закрыт: {text}"
    );

    for n in 0..10 {
        profile_client(
            &desk.services,
            9_700 + n,
            &format!("Борис {n}"),
            &format!("boris_demo_{n}"),
        )
        .await;
    }
    desk.press(4, USER, "adm:f").await;
    let text = desk.write(5, USER, "<boris_demo>").await;
    assert!(text.contains("никого не нашлось"), "{text}");
    assert!(text.contains("&lt;boris_demo&gt;"), "{text}");
    let text = desk.write(6, USER, "boris_demo").await;
    assert!(text.contains("здесь первые 8"), "{text}");
    assert!(text.contains("Уточните запрос"), "{text}");
    let labels = desk.labels().await;
    assert_eq!(labels.len(), 10, "{labels:?}");
    assert_eq!(labels[8..], ["Искать ещё", "‹ Админка"]);
    assert!(labels[0].ends_with(" · нет подписки"), "{labels:?}");
    let text = desk.write(7, USER, "boris_demo_3").await;
    assert!(text.contains("<b>Борис 3</b>"), "{text}");

    for (n, leave) in [(10, "/start"), (20, "/language")] {
        desk.press(n, USER, "adm:f").await;
        desk.write(n + 1, USER, leave).await;
        let text = desk.write(n + 2, USER, "anna_demo").await;
        assert!(!text.contains("Анна"), "{leave}: {text}");
    }
    desk.press(30, USER, "adm:f").await;
    desk.press(31, USER, "m").await;
    let text = desk.write(32, USER, "anna_demo").await;
    assert!(!text.contains("Анна"), "{text}");

    desk.press(40, USER, "adm:f").await;
    let mut session = Session::load(&desk.services, USER).await.unwrap();
    session.admin_search = Some(chrono::Utc::now() - chrono::Duration::minutes(1));
    session.save(&desk.services, USER).await.unwrap();
    let text = desk.write(41, USER, "anna_demo").await;
    assert!(!text.contains("Анна"), "{text}");
    desk.db.cleanup().await;
}

#[tokio::test]
async fn чужому_клиенту_подделанная_кнопка_открывает_обычное_меню() {
    let Some(desk) = desk().await else { return };
    let stranger = 9_650;
    desk.write(1, stranger, "/start").await;
    let menu = desk.press(2, stranger, "m").await;
    let card = desk.card();
    let payments = format!("adm:cp:{}", desk.buyer.0);
    let forged = ["adm", "adm:f", "adm:p", card.as_str(), payments.as_str()];
    for (n, data) in forged.iter().enumerate() {
        let n = i64::try_from(n).unwrap();
        assert_eq!(desk.press(10 + n, stranger, data).await, menu, "{data}");
    }
    let mut session = Session::load(&desk.services, stranger).await.unwrap();
    session.admin_search = Some(chrono::Utc::now() + chrono::Duration::minutes(5));
    session.save(&desk.services, stranger).await.unwrap();
    let text = desk.write(20, stranger, "anna_demo").await;
    assert!(!text.contains("Анна"), "{text}");

    switch(&desk.services, desk.owner, false).await;
    for (n, data) in forged.iter().enumerate() {
        let n = i64::try_from(n).unwrap();
        let text = desk.press(30 + n, USER, data).await;
        assert!(
            !text.contains("Анна") && !text.contains("Админка") && !text.contains("платежи"),
            "{data}: {text}"
        );
    }
    switch(&desk.services, desk.owner, true).await;
    let mut conn = desk.services.store().conn().await.unwrap();
    sqlx::query("UPDATE admins SET disabled_at = now() WHERE id = $1")
        .bind(desk.owner.0)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    for (n, data) in forged.iter().enumerate() {
        let n = i64::try_from(n).unwrap();
        let text = desk.press(40 + n, USER, data).await;
        assert!(
            !text.contains("Анна") && !text.contains("Выручка"),
            "{data}: {text}"
        );
    }
    desk.db.cleanup().await;
}

#[tokio::test]
async fn каждая_роль_видит_только_своё() {
    let Some(desk) = desk().await else { return };
    let closed = "Этот раздел вам не открыт";
    let reads: &[Permission] = &[Permission::ClientsRead];
    let only_money: &[Permission] = &[Permission::Money];
    for (index, (role, extra, clients, money, support, balance)) in [
        (AdminRole::Owner, &[][..], true, true, true, true),
        (AdminRole::Admin, &[][..], true, true, true, true),
        (AdminRole::Support, &[][..], true, false, true, true),
        (AdminRole::ReadOnly, &[][..], true, false, false, false),
        (AdminRole::Custom, &[][..], false, false, false, false),
        (AdminRole::Custom, reads, true, false, false, false),
        (AdminRole::Custom, only_money, false, true, false, true),
    ]
    .into_iter()
    .enumerate()
    {
        let n = 100 * (i64::try_from(index).unwrap() + 1);
        desk.role(role, extra).await;
        let who = format!("{role:?} {extra:?}");
        let home = desk.press(n, USER, "adm").await;
        assert_eq!(home.contains("Новые клиенты"), clients, "{who}: {home}");
        assert_eq!(home.contains("Выручка"), clients && money, "{who}: {home}");
        assert_eq!(home.contains("с оплатой"), clients && money, "{who}");
        assert_eq!(home.contains("поддержке"), clients && support, "{who}");
        let labels = desk.labels().await;
        let shown = |name: &str| labels.iter().any(|label| label == name);
        assert_eq!(shown("Найти клиента"), clients, "{who}");
        assert_eq!(shown("Платежи"), money, "{who}");
        let list = desk.press(n + 1, USER, "adm:p").await;
        assert_eq!(list.contains(closed), !money, "{who}: {list}");
        assert_eq!(list.contains("пополнение"), money, "{who}: {list}");
        let opens = last_buttons(&desk.server).await.contains(&desk.card());
        assert_eq!(opens, clients && money, "{who}");
        let card = desk.press(n + 2, USER, &desk.card()).await;
        assert_eq!(card.contains(closed), !clients, "{who}: {card}");
        assert_eq!(card.contains("Баланс"), clients && balance, "{who}: {card}");
        assert_eq!(card.contains("Оплачено"), clients && money, "{who}: {card}");
        let own = desk
            .press(n + 3, USER, &format!("adm:cp:{}", desk.buyer.0))
            .await;
        assert_eq!(own.contains(closed), !(clients && money), "{who}: {own}");
        let search = desk.press(n + 4, USER, "adm:f").await;
        assert_eq!(search.contains(closed), !clients, "{who}: {search}");
    }
    desk.role(AdminRole::Owner, &[]).await;
    desk.press(900, USER, "adm:f").await;
    desk.role(AdminRole::Custom, &[]).await;
    let text = desk.write(901, USER, "anna_demo").await;
    assert!(text.contains(closed), "{text}");
    desk.db.cleanup().await;
}

#[tokio::test]
async fn без_адреса_панели_ссылок_в_админку_нет() {
    let Some(desk) = desk().await else { return };
    let mut conn = desk.services.store().conn().await.unwrap();
    conn.settings()
        .set(keys::PUBLIC_URL, &serde_json::json!(null), None)
        .await
        .unwrap();
    drop(conn);
    desk.services.reload().await.unwrap();
    desk.press(1, USER, "adm").await;
    assert!(!desk.labels().await.contains(&"Открыть в админке".into()));
    desk.db.cleanup().await;
}
