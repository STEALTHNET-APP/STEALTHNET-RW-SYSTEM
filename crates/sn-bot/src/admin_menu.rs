use crate::BotError;
use crate::handler::{Action, Picture, Screen, Turn, profile, who};
use crate::telegram::{Button, Keyboard};
use crate::text::{self, escape};
use chrono::{DateTime, Duration, FixedOffset, Utc};
use sn_domain::access::{AdminPrincipal, Permission};
use sn_domain::client::{Client, IdentityKind, Locale};
use sn_domain::format::{group_digits, plural_ru};
use sn_domain::ids::ClientId;
use sn_domain::lang;
use sn_domain::paging::PageRequest;
use sn_domain::payment::PaymentStatus;
use sn_domain::subscription::{EXPIRING_SOON_DAYS, Subscription, admin_status};
use sn_services::admin_bot::{
    AdminBotPayment, AdminBotPrompt, AdminBotSummary, EXPIRED, START_PREFIX,
};
use sn_services::clients::ClientCard;
use sn_services::{ServiceError, Services};
use sn_store::{ClientConditions, ClientFilter, ClientListItem, ClientSort, Db, StoreError};

const PANEL: &str = "adm";
const SEARCH: &str = "f";
const CLIENT: &str = "c";
const PAYMENTS: &str = "p";
const CLIENT_PAYMENTS: &str = "cp";
const MAIN_MENU: &str = "m";
const SEARCH_MINUTES: i64 = 5;
const FOUND_MAX: u32 = 8;
const PAYMENTS_PAGE: u32 = 5;
const SUBSCRIPTIONS_MAX: usize = 3;
const QUERY_MAX: usize = 200;
const LABEL_MAX: usize = 40;
const CLIENTS_PATH: &str = "/admin/clients";
const MONEY_PATH: &str = "/admin/money";
const HOME_PATH: &str = "/admin";
const LINK_CALLBACK: &str = "adl:";
const CONFIRM: &str = "ok";
const CANCEL: &str = "no";

pub(crate) async fn entry(
    services: &Services,
    client: &Client,
) -> Result<Option<Button>, BotError> {
    Ok(services
        .admin_bot()
        .shown_to(client.id)
        .await?
        .then(|| Button::callback("Админка", PANEL)))
}

pub(crate) async fn before(
    turn: &mut Turn<'_>,
    action: &Action,
) -> Result<Option<Screen>, BotError> {
    let searching = turn
        .session
        .admin_search
        .take()
        .is_some_and(|until| until > turn.services().now());
    match action {
        Action::Start(Some(param)) => {
            let Some(code) = link_code(param) else {
                return Ok(None);
            };
            lang::scope(Locale::Ru, opened(turn, code)).await.map(Some)
        }
        Action::Callback(data) => {
            if let Some(rest) = data.strip_prefix(LINK_CALLBACK) {
                return lang::scope(Locale::Ru, decided(turn, rest)).await.map(Some);
            }
            let rest = match data.strip_prefix(PANEL) {
                Some("") => "",
                Some(rest) if rest.starts_with(':') => &rest[1..],
                _ => return Ok(None),
            };
            let Some(admin) = turn.services().admin_bot().principal(turn.user.id).await? else {
                return Ok(None);
            };
            turn.session.awaiting = None;
            lang::scope(Locale::Ru, guarded(turn, &admin, Section::parse(rest)))
                .await
                .map(Some)
        }
        Action::Text(query) if searching => {
            let Some(admin) = turn.services().admin_bot().principal(turn.user.id).await? else {
                return Ok(None);
            };
            lang::scope(Locale::Ru, guarded(turn, &admin, Section::Found(query)))
                .await
                .map(Some)
        }
        _ => Ok(None),
    }
}

enum Section<'a> {
    Home,
    Search,
    Found(&'a str),
    Card(ClientId),
    Payments {
        client: Option<ClientId>,
        after: Option<i64>,
    },
}

impl Section<'_> {
    fn parse(rest: &str) -> Self {
        let mut parts = rest.split(':');
        let name = parts.next().unwrap_or_default();
        let mut number = || {
            parts
                .next()
                .and_then(|part| part.parse::<i64>().ok())
                .filter(|n| *n > 0)
        };
        match name {
            SEARCH => Section::Search,
            CLIENT => number().map_or(Section::Home, |id| Section::Card(ClientId(id))),
            PAYMENTS => Section::Payments {
                client: None,
                after: number(),
            },
            CLIENT_PAYMENTS => number().map_or(Section::Home, |id| Section::Payments {
                client: Some(ClientId(id)),
                after: number(),
            }),
            _ => Section::Home,
        }
    }

    fn needs(&self) -> &'static [Permission] {
        match self {
            Section::Home => &[],
            Section::Search | Section::Found(_) | Section::Card(_) => &[Permission::ClientsRead],
            Section::Payments { client: None, .. } => &[Permission::Money],
            Section::Payments { .. } => &[Permission::Money, Permission::ClientsRead],
        }
    }
}

async fn guarded(
    turn: &mut Turn<'_>,
    admin: &AdminPrincipal,
    section: Section<'_>,
) -> Result<Screen, BotError> {
    if !section.needs().iter().all(|needed| admin.can(*needed)) {
        return Ok(
            page("Этот раздел вам не открыт. Доступ меняет владелец панели.".into())
                .keyboard(Keyboard::new().row(vec![home_button()])),
        );
    }
    match section {
        Section::Home => home(turn, admin).await,
        Section::Search => {
            wait_for_query(turn);
            Ok(page(SEARCH_PROMPT.into()).keyboard(Keyboard::new().row(vec![home_button()])))
        }
        Section::Found(query) => found(turn, admin, query).await,
        Section::Card(id) => card(turn, admin, id).await,
        Section::Payments { client, after } => payments(turn, admin, client, after).await,
    }
}

const SEARCH_PROMPT: &str = "Пришлите ник, имя, почту, номер клиента или Telegram ID.";

fn wait_for_query(turn: &mut Turn<'_>) {
    turn.session.awaiting = None;
    turn.session.admin_search = Some(turn.services().now() + Duration::minutes(SEARCH_MINUTES));
}

fn home_button() -> Button {
    Button::callback("‹ Админка", PANEL)
}

fn search_again() -> Button {
    Button::callback("Искать ещё", format!("{PANEL}:{SEARCH}"))
}

fn open_button(turn: &Turn<'_>, path: &str) -> Option<Button> {
    turn.services()
        .admin_bot()
        .page(path)
        .map(|url| Button::url("Открыть в админке", url))
}

fn cut(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_string();
    }
    let mut out: String = value.chars().take(max).collect();
    out.push('…');
    out
}

fn person(id: ClientId, name: Option<&str>, username: Option<&str>, email: Option<&str>) -> String {
    let filled = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    filled(name)
        .or_else(|| filled(username).map(|name| format!("@{name}")))
        .or_else(|| filled(email))
        .unwrap_or_else(|| format!("Клиент №{}", id.0))
}

fn count(n: i64) -> String {
    group_digits(u64::try_from(n).unwrap_or(0))
}

fn counted(n: i64, one: &str, few: &str, many: &str) -> String {
    let n = u64::try_from(n).unwrap_or(0);
    format!("{} {}", group_digits(n), plural_ru(n, one, few, many))
}

fn summary_text(summary: &AdminBotSummary) -> String {
    let mut today = Vec::new();
    if let Some(money) = &summary.money {
        today.push(format!(
            "Выручка: <b>{}</b>, {}",
            escape(&text::money_exact(money.revenue)),
            match money.payments {
                0 => "оплат пока нет".to_string(),
                n => counted(n, "оплата", "оплаты", "оплат"),
            }
        ));
        today.push(format!(
            "Вчера к этому времени: {}",
            escape(&text::money_exact(money.yesterday_same_time))
        ));
    }
    let paid = summary
        .money
        .as_ref()
        .filter(|money| money.new_clients_paid > 0)
        .map(|money| format!(", уже с оплатой {}", count(money.new_clients_paid)))
        .unwrap_or_default();
    today.push(format!(
        "Новые клиенты: <b>{}</b>{paid}",
        count(summary.new_clients)
    ));
    if let Some(waiting) = summary.support_waiting {
        today.push(format!(
            "Ждут ответа в поддержке: <b>{}</b>",
            count(waiting)
        ));
    }
    let soon = u32::try_from(EXPIRING_SOON_DAYS).unwrap_or_default();
    let now = [
        format!("Активные подписки: {}", count(summary.active_paid)),
        format!("Пробные: {}", count(summary.trials)),
        format!(
            "Закончатся в ближайшие {}: {}",
            text::days(soon),
            count(summary.expiring_soon)
        ),
    ];
    format!("{}\n\n{}", today.join("\n"), now.join("\n"))
}

async fn home(turn: &mut Turn<'_>, admin: &AdminPrincipal) -> Result<Screen, BotError> {
    let services = turn.services();
    let reads = admin.can(Permission::ClientsRead);
    let text = if reads {
        let summary = services.admin_bot().summary(admin).await?;
        format!(
            "<b>Админка</b> · сегодня, {}\n\n{}",
            text::day_month(services.now(), services.settings().remna_offset()),
            summary_text(&summary)
        )
    } else {
        "<b>Админка</b>\n\nСводка открывается с правом «Клиенты».".to_string()
    };
    let keyboard = Keyboard::new()
        .pair(
            reads.then(|| Button::callback("Найти клиента", format!("{PANEL}:{SEARCH}"))),
            admin
                .can(Permission::Money)
                .then(|| Button::callback("Платежи", format!("{PANEL}:{PAYMENTS}"))),
        )
        .pair(
            reads.then(|| Button::callback("Обновить", PANEL)),
            open_button(turn, HOME_PATH),
        )
        .button("‹ В главное меню", MAIN_MENU);
    Ok(page(text).keyboard(keyboard))
}

fn status_of(subscription: Option<&Subscription>, blocked: bool, now: DateTime<Utc>) -> String {
    text::lowercase_first(admin_status(subscription, blocked, now).title_ru())
}

fn found_label(item: &ClientListItem, now: DateTime<Utc>) -> String {
    let name = person(
        item.client.id,
        item.name.as_deref(),
        item.telegram_username.as_deref(),
        item.email.as_deref(),
    );
    format!(
        "{} · {}",
        cut(&name, LABEL_MAX),
        status_of(item.subscription.as_ref(), item.client.is_blocked(), now)
    )
}

async fn found(
    turn: &mut Turn<'_>,
    admin: &AdminPrincipal,
    query: &str,
) -> Result<Screen, BotError> {
    let query: String = query.trim().chars().take(QUERY_MAX).collect();
    let filter = ClientFilter {
        conditions: ClientConditions::default(),
        query: Some(query.clone()),
    };
    let list = turn
        .services()
        .clients()
        .search_sorted(
            &filter,
            ClientSort::default(),
            PageRequest::new(Some(FOUND_MAX), None),
            None,
        )
        .await?
        .page;
    if let ([only], None) = (list.items.as_slice(), list.next) {
        return card(turn, admin, only.client.id).await;
    }
    wait_for_query(turn);
    let shown = escape(&cut(&query, LABEL_MAX));
    let total = i64::try_from(list.items.len()).unwrap_or(0);
    let text = match (total, list.next) {
        (0, _) => format!("По запросу «{shown}» никого не нашлось.\n\n{SEARCH_PROMPT}"),
        (_, None) => format!(
            "По запросу «{shown}» нашлось {}.",
            counted(total, "клиент", "клиента", "клиентов")
        ),
        (_, Some(_)) => format!(
            "По запросу «{shown}» нашлось много клиентов, здесь первые {total}.\n\nУточните запрос: пришлите ник, почту, номер или Telegram ID."
        ),
    };
    let now = turn.services().now();
    let rows = list
        .items
        .iter()
        .map(|item| {
            vec![Button::callback(
                found_label(item, now),
                format!("{PANEL}:{CLIENT}:{}", item.client.id.0),
            )]
        })
        .collect();
    Ok(page(text).keyboard(
        Keyboard::new()
            .rows(rows)
            .row(vec![search_again(), home_button()]),
    ))
}

fn subscription_text(
    card: &ClientCard,
    subscription: &Subscription,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> String {
    let tariff = card
        .tariffs
        .iter()
        .find(|tariff| Some(tariff.id) == subscription.tariff_id)
        .map_or("Подписка", |tariff| tariff.name.as_str());
    let mut lines = vec![format!(
        "<b>{}</b> · {}",
        escape(tariff),
        status_of(Some(subscription), false, now)
    )];
    let mirror = &subscription.mirror;
    match mirror.expire_at {
        Some(at) if at > now => lines.push(format!(
            "До {} ({})",
            text::date(at, offset),
            text::days(text::days_left(at, now))
        )),
        Some(at) => lines.push(format!("Срок вышел {}", text::date(at, offset))),
        None => {}
    }
    let used = text::traffic(mirror.traffic_used_bytes.unwrap_or(0));
    lines.push(
        match mirror.traffic_limit_bytes.filter(|limit| *limit > 0) {
            Some(limit) => format!("Трафик: {used} из {}", text::traffic(limit)),
            None => format!("Трафик: {used}, без лимита"),
        },
    );
    match (
        mirror.devices_count,
        mirror.hwid_limit.filter(|limit| *limit > 0),
    ) {
        (Some(count), Some(limit)) => lines.push(format!("Устройства: {count} из {limit}")),
        (None, Some(limit)) => lines.push(format!("Устройства: до {limit}")),
        _ => {}
    }
    lines.join("\n")
}

fn card_text(
    card: &ClientCard,
    admin: &AdminPrincipal,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> String {
    let id = card.client.id;
    let telegram = card
        .identities
        .iter()
        .find(|identity| identity.kind == IdentityKind::Telegram);
    let email = card
        .identities
        .iter()
        .find(|identity| identity.kind == IdentityKind::Email)
        .map(|identity| identity.value.as_str());
    let field = |key: &str| {
        telegram
            .and_then(|identity| identity.meta.get(key))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let username = field("username");
    let name = [field("first_name"), field("last_name")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    let name = if name.is_empty() {
        card.login_name.as_deref()
    } else {
        Some(name.as_str())
    };
    let mut ids = vec![format!("№ {}", id.0)];
    if let Some(username) = username {
        ids.push(format!("@{}", escape(username)));
    }
    if let Some(telegram) = telegram {
        ids.push(format!("ID <code>{}</code>", escape(&telegram.value)));
    }
    let mut head = vec![
        format!("<b>{}</b>", escape(&person(id, name, username, email))),
        ids.join(" · "),
    ];
    if let Some(email) = email {
        head.push(escape(email));
    }
    head.push(format!(
        "Клиент с {}",
        text::date(card.client.created_at, offset)
    ));
    if card.client.is_blocked() {
        head.push("<b>Заблокирован</b>".to_string());
    }
    let mut blocks = vec![head.join("\n")];
    let live: Vec<&Subscription> = card
        .subscriptions
        .iter()
        .filter(|subscription| subscription.ended_at.is_none())
        .collect();
    if live.is_empty() {
        blocks.push("Подписки нет".to_string());
    }
    blocks.extend(
        live.iter()
            .take(SUBSCRIPTIONS_MAX)
            .map(|subscription| subscription_text(card, subscription, now, offset)),
    );
    if live.len() > SUBSCRIPTIONS_MAX {
        blocks.push(format!(
            "Других подписок: {}",
            live.len() - SUBSCRIPTIONS_MAX
        ));
    }
    let mut money = Vec::new();
    if admin.sees_client_balance() {
        money.push(format!(
            "Баланс: {}",
            escape(&text::money_exact(card.balance))
        ));
    }
    if admin.can(Permission::Money) {
        money.push(match card.stats.payments_count {
            0 => "Оплат пока нет".to_string(),
            n => format!(
                "Оплачено: {}, {}",
                escape(&text::money_exact(card.stats.paid_total)),
                counted(n, "платёж", "платежа", "платежей")
            ),
        });
    }
    if !money.is_empty() {
        blocks.push(money.join("\n"));
    }
    blocks.join("\n\n")
}

fn missing(err: &ServiceError) -> bool {
    matches!(
        err,
        ServiceError::NotFound(_) | ServiceError::Store(StoreError::NotFound(_))
    )
}

async fn card(
    turn: &mut Turn<'_>,
    admin: &AdminPrincipal,
    id: ClientId,
) -> Result<Screen, BotError> {
    let services = turn.services();
    let back = vec![search_again(), home_button()];
    let card = match services.clients().card(id).await {
        Ok(card) => card,
        Err(err) if missing(&err) => {
            return Ok(
                page("Такого клиента больше нет.".into()).keyboard(Keyboard::new().row(back))
            );
        }
        Err(err) => return Err(err.into()),
    };
    let text = card_text(
        &card,
        admin,
        services.now(),
        services.settings().remna_offset(),
    );
    Ok(page(text).keyboard(
        Keyboard::new()
            .push(open_button(turn, &format!("{CLIENTS_PATH}/{}", id.0)))
            .push(admin.can(Permission::Money).then(|| {
                Button::callback(
                    "Платежи клиента",
                    format!("{PANEL}:{CLIENT_PAYMENTS}:{}", id.0),
                )
            }))
            .row(back),
    ))
}

fn payment_status(payment: &AdminBotPayment) -> &'static str {
    match payment.status {
        PaymentStatus::Paid => "оплачен",
        PaymentStatus::PartiallyRefunded => "оплачен, часть возвращена",
        PaymentStatus::Pending if payment.in_review => "задержан проверкой",
        PaymentStatus::Pending => "ждёт оплаты",
        PaymentStatus::Failed => "не прошёл",
        PaymentStatus::Canceled => "истёк или отменён",
        PaymentStatus::Refunded => "возвращён",
    }
}

fn moment(at: DateTime<Utc>, now: DateTime<Utc>, offset: FixedOffset) -> String {
    let local = at.with_timezone(&offset);
    let time = local.format("%H:%M");
    if local.date_naive() == now.with_timezone(&offset).date_naive() {
        time.to_string()
    } else {
        format!("{}, {time}", text::day_month(at, offset))
    }
}

fn payment_text(
    number: usize,
    payment: &AdminBotPayment,
    with_person: bool,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> String {
    let mut details = Vec::new();
    if with_person {
        let face = payment.person.as_ref();
        details.push(escape(&cut(
            &person(
                payment.client_id,
                face.and_then(|p| p.name.as_deref()),
                face.and_then(|p| p.telegram_username.as_deref()),
                face.and_then(|p| p.email.as_deref()),
            ),
            LABEL_MAX,
        )));
    }
    details.extend(payment.bought_html.clone());
    details.push(escape(&payment.method));
    format!(
        "{number}. <b>{}</b> · {} · {}\n{}",
        escape(&text::amount(payment.amount)),
        payment_status(payment),
        moment(payment.at, now, offset),
        details.join(" · ")
    )
}

async fn payments(
    turn: &mut Turn<'_>,
    admin: &AdminPrincipal,
    client: Option<ClientId>,
    after: Option<i64>,
) -> Result<Screen, BotError> {
    let services = turn.services();
    let list = services
        .admin_bot()
        .payments(admin, client, PageRequest::new(Some(PAYMENTS_PAGE), after))
        .await?;
    let now = services.now();
    let offset = services.settings().remna_offset();
    let title = match client {
        Some(id) => format!("<b>Платежи клиента №{}</b>", id.0),
        None => "<b>Последние платежи</b>".to_string(),
    };
    let mut blocks = vec![title];
    blocks.extend(
        list.items.iter().enumerate().map(|(index, payment)| {
            payment_text(index + 1, payment, client.is_none(), now, offset)
        }),
    );
    if list.items.is_empty() {
        blocks.push("Платежей нет.".to_string());
    }
    let base = match client {
        Some(id) => format!("{PANEL}:{CLIENT_PAYMENTS}:{}", id.0),
        None => format!("{PANEL}:{PAYMENTS}"),
    };
    let cards = match client {
        None if admin.can(Permission::ClientsRead) => list
            .items
            .iter()
            .enumerate()
            .map(|(index, payment)| {
                Button::callback(
                    (index + 1).to_string(),
                    format!("{PANEL}:{CLIENT}:{}", payment.client_id.0),
                )
            })
            .collect(),
        _ => Vec::new(),
    };
    let back = match client {
        Some(id) => Button::callback("‹ К клиенту", format!("{PANEL}:{CLIENT}:{}", id.0)),
        None => home_button(),
    };
    let path = match client {
        Some(id) => format!("{CLIENTS_PATH}/{}", id.0),
        None => MONEY_PATH.to_string(),
    };
    Ok(page(blocks.join("\n\n")).keyboard(
        Keyboard::new()
            .row(cards)
            .row(
                after
                    .map(|_| Button::callback("К новым", base.clone()))
                    .into_iter()
                    .chain(
                        list.next
                            .map(|next| Button::callback("Ещё", format!("{base}:{next}"))),
                    )
                    .chain([back])
                    .collect(),
            )
            .push(open_button(turn, &path)),
    ))
}

fn link_code(param: &str) -> Option<&str> {
    param
        .split("__")
        .next()
        .and_then(|first| first.strip_prefix(START_PREFIX))
}

fn page(text: String) -> Screen {
    Screen {
        picture: Picture::Off,
        ..Screen::new(text)
    }
}

async fn reply(turn: &Turn<'_>, text: String) -> Result<Screen, BotError> {
    let mut conn = turn.services().store().conn().await?;
    let known = conn
        .clients()
        .find_by_identity(IdentityKind::Telegram, &turn.user.id.to_string())
        .await?
        .is_some();
    let screen = page(text);
    Ok(if known { screen.with_menu() } else { screen })
}

async fn refused(turn: &Turn<'_>, err: &ServiceError) -> Result<Screen, BotError> {
    reply(turn, escape(&text::user_error(err))).await
}

async fn linked(turn: &Turn<'_>) -> Result<Screen, BotError> {
    let text = "<b>Telegram привязан к админке</b>\n\nОтвязать его можно в админке, в разделе «Безопасность».";
    let mut screen = reply(turn, text.to_string()).await?;
    screen.keyboard = Keyboard::new().button("Открыть сводку", PANEL);
    Ok(screen)
}

async fn opened(turn: &mut Turn<'_>, code: &str) -> Result<Screen, BotError> {
    turn.session.awaiting = None;
    let prompt = turn
        .services()
        .admin_bot()
        .prompt(code, &profile(turn.user))
        .await;
    let (account, site) = match prompt {
        Ok(AdminBotPrompt::Ask { account, site }) => (account, site),
        Ok(AdminBotPrompt::Linked) => return linked(turn).await,
        Err(err) => return refused(turn, &err).await,
    };
    let text = format!(
        "<b>Привязка Telegram к админке</b>\n\n\
         Администратор на {}: {}\n\
         Ваш Telegram: {}\n\n\
         После привязки из этого Telegram будут видны данные панели, доступные этому администратору. \
         Если привязку начинали не вы, нажмите «Отменить».",
        escape(&site),
        escape(&account),
        escape(&who(turn.user)),
    );
    Ok(page(text).keyboard(
        Keyboard::new()
            .button("Привязать", format!("{LINK_CALLBACK}{CONFIRM}:{code}"))
            .button("Отменить", format!("{LINK_CALLBACK}{CANCEL}:{code}")),
    ))
}

async fn decided(turn: &mut Turn<'_>, rest: &str) -> Result<Screen, BotError> {
    turn.session.awaiting = None;
    let (choice, code) = rest.split_once(':').unwrap_or((rest, ""));
    let ops = turn.services().admin_bot();
    if choice != CONFIRM {
        return match ops.reject(code).await {
            Ok(()) => {
                reply(
                    turn,
                    "Привязка отменена. Ссылка больше не работает.".to_string(),
                )
                .await
            }
            Err(err) => refused(turn, &err).await,
        };
    }
    match ops.confirm(code, &profile(turn.user)).await {
        Ok(()) => linked(turn).await,
        Err(err) if err.code() == EXPIRED && ops.principal(turn.user.id).await?.is_some() => {
            linked(turn).await
        }
        Err(err) => refused(turn, &err).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sn_domain::access::AdminRole;
    use sn_domain::client::{ClientStatus, Identity, RegistrationSource};
    use sn_domain::ids::AdminId;
    use sn_domain::money::{Currency, Money};
    use sn_services::clients::CardStats;
    use sn_services::two_factor::TwoFactor;

    #[test]
    fn ссылка_привязки_узнаётся_по_своей_приставке() {
        assert_eq!(link_code("admlink_abc"), Some("abc"));
        assert_eq!(link_code("admlink_abc__ref_X"), Some("abc"));
        assert_eq!(link_code("tglink_abc"), None);
        assert_eq!(link_code("ref_admlink_1"), None);
        assert_eq!(link_code(""), None);
    }

    #[test]
    fn разделы_разбираются_из_данных_кнопки() {
        assert!(matches!(Section::parse(""), Section::Home));
        assert!(matches!(Section::parse("f"), Section::Search));
        assert!(matches!(
            Section::parse("c:42"),
            Section::Card(ClientId(42))
        ));
        assert!(matches!(
            Section::parse("p"),
            Section::Payments {
                client: None,
                after: None
            }
        ));
        assert!(matches!(
            Section::parse("cp:42:7"),
            Section::Payments {
                client: Some(ClientId(42)),
                after: Some(7)
            }
        ));
        for junk in ["c", "c:", "c:-1", "c:x", "cp", "zz", "::::"] {
            assert!(matches!(Section::parse(junk), Section::Home), "{junk}");
        }
    }

    #[test]
    fn имя_клиента_берётся_из_того_что_есть() {
        let id = ClientId(7);
        assert_eq!(person(id, Some(" Анна "), Some("anna"), None), "Анна");
        assert_eq!(person(id, Some(" "), Some("anna"), None), "@anna");
        assert_eq!(person(id, None, None, Some("a@b.example")), "a@b.example");
        assert_eq!(person(id, None, None, None), "Клиент №7");
        assert_eq!(cut("абвг", 3), "абв…");
    }

    #[test]
    fn карточка_вошедшего_через_сервис_названа_именем_из_сервиса() {
        let now = DateTime::from_timestamp(1_790_000_000, 0).unwrap();
        let identity = |kind, value: &str, meta| Identity {
            kind,
            value: value.to_string(),
            verified: true,
            meta,
            created_at: now,
        };
        let mut card = ClientCard {
            bots: None,
            client: Client {
                id: ClientId(47),
                public_id: uuid::Uuid::nil(),
                status: ClientStatus::Active,
                block_reason: None,
                locale: Locale::Ru,
                note: None,
                registration_source: RegistrationSource::Web,
                bot_unreachable: false,
                created_at: now,
                blocked_at: None,
            },
            identities: vec![identity(
                IdentityKind::Yandex,
                "id:77001",
                serde_json::json!({"email": "ivan.petrov@example.com"}),
            )],
            login_name: Some("ivan.petrov".to_string()),
            balance: Money::zero(Currency::Rub),
            balance_held: Money::zero(Currency::Rub),
            referral_balance: Money::zero(Currency::Rub),
            subscriptions: Vec::new(),
            tariffs: Vec::new(),
            stats: CardStats {
                paid_total: Money::zero(Currency::Rub),
                payments_count: 0,
                all_payments_count: 0,
                referrals_count: 0,
                referrer: None,
                referrer_manual: false,
                cabinet_seen_at: None,
                miniapp_seen_at: None,
            },
            bot_available: false,
            two_factor: TwoFactor::of(None),
            access_code: false,
            multi_subscriptions: false,
            receipt_email: None,
            free: None,
        };
        let admin = AdminPrincipal {
            admin_id: AdminId(1),
            role: AdminRole::Owner,
            permissions: Vec::new(),
            session_id: 1,
            api_key: None,
            utm_links: None,
            utm_sums: false,
            utm_sources: None,
            module_pages: Default::default(),
        };
        let offset = FixedOffset::east_opt(0).unwrap();
        let text = card_text(&card, &admin, now, offset);
        assert!(text.starts_with("<b>ivan.petrov</b>\n№ 47"), "{text}");
        assert!(!text.contains("ivan.petrov@example.com"), "{text}");

        card.identities.push(identity(
            IdentityKind::Telegram,
            "9501",
            serde_json::json!({"first_name": "Анна"}),
        ));
        let text = card_text(&card, &admin, now, offset);
        assert!(text.starts_with("<b>Анна</b>\n№ 47"), "{text}");
    }
}
