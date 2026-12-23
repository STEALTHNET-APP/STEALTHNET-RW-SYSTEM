use crate::BotError;
use crate::handler::{Screen, Turn, id_arg, main_menu};
use crate::session::Awaiting;
use crate::telegram::Keyboard;
use crate::text;
use crate::ui::{self, Html, Lines, Text};
use sn_domain::access::ClientChannel;
use sn_domain::bot_content::Section;
use sn_domain::client::Client;
use sn_domain::ids::{PeriodId, SubscriptionId, TariffId};
use sn_domain::lang;
use sn_domain::module::ModuleId;
use sn_domain::money::Amount;
use sn_domain::payment::providers;
use sn_domain::plan::PlanKind;
use sn_domain::subscription::SubscriptionKind;
use sn_domain::tariff::PeriodOffer;
use sn_modules::GrantTarget;
use sn_modules::catalog::antibot;
use sn_modules::catalog::gifts::{
    self, GiftError, GiftOffer, GiftRejection, GiftRequest, GiftStatus, ITEM_GIFT, MyGift,
    RedeemPreview,
};
use sn_modules::catalog::promolinks::{self, Activated, LinkError, LinkRejection};
use sn_payments::Unavailable;
use sn_services::bot_content::BotContent;
use sn_services::checkout::{Channel, CheckoutResult, ItemCheckoutRequest, ItemRequest};
use sn_store::Db;

pub const PROMO_CONFIRM: &str = "plr";
pub const CANCEL: &str = "gx";
pub const CANCEL_DONE: &str = "gxy";

fn enabled(turn: &Turn<'_>) -> bool {
    turn.services().modules().is_enabled(ModuleId::Gifts)
}

fn home_button(c: &BotContent) -> Option<crate::telegram::Button> {
    ui::back(c, format!("x:{}", gifts::BOT_ENTRY))
}

fn item(request: GiftRequest, promo_code: Option<String>) -> ItemRequest {
    ItemRequest {
        module: ModuleId::Gifts,
        kind: ITEM_GIFT.into(),
        payload: request.payload(),
        subscription_id: None,
        promo_code,
    }
}

pub async fn home(turn: &mut Turn<'_>, client: &Client) -> Result<Screen, BotError> {
    if !enabled(turn) {
        return main_menu(turn.ctx, client).await;
    }
    let content = turn.content();
    let c = &*content;
    let has_gifts = !gifts::mine(&turn.services().module_context(), client.id)
        .await?
        .is_empty();
    let mut keyboard = Keyboard::new().push(ui::button(c, "gift.btn.buy", &[], "gb"));
    if has_gifts {
        keyboard = keyboard.push(ui::button(c, "gift.btn.mine", &[], "gl"));
    }
    Ok(Screen::new(ui::text(c, "gift.intro", &[]))
        .keyboard(
            keyboard
                .push(ui::button(c, "gift.btn.redeem", &[], "ga"))
                .push(ui::menu(c)),
        )
        .section(Section::Gifts))
}

pub async fn tariffs(turn: &mut Turn<'_>, client: &Client) -> Result<Screen, BotError> {
    if !enabled(turn) {
        return main_menu(turn.ctx, client).await;
    }
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let offers = {
        let mut conn = services.store().conn().await?;
        gifts::offers(
            &mut conn,
            services.settings().currency,
            services.now(),
            services.settings().remna_offset(),
        )
        .await?
    };
    if offers.is_empty() {
        return Ok(Screen::new(ui::text(c, "gift.no_tariffs", &[]))
            .keyboard(Keyboard::new().pair(home_button(c), ui::menu(c)))
            .section(Section::Gifts));
    }
    let mut keyboard = Keyboard::new();
    for offer in &offers {
        keyboard = keyboard.push(ui::button(
            c,
            "buy.btn.tariff",
            &[("tariff", Text(&offer.tariff.name))],
            format!("gt:{}", offer.tariff.id),
        ));
    }
    Ok(Screen::new(ui::text(c, "gift.choose_tariff", &[]))
        .keyboard(keyboard.pair(home_button(c), ui::menu(c)))
        .section(Section::Gifts))
}

pub async fn periods(
    turn: &mut Turn<'_>,
    client: &Client,
    tariff_id: TariffId,
) -> Result<Screen, BotError> {
    if !enabled(turn) {
        return main_menu(turn.ctx, client).await;
    }
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let offers = {
        let mut conn = services.store().conn().await?;
        gifts::offers(
            &mut conn,
            services.settings().currency,
            services.now(),
            services.settings().remna_offset(),
        )
        .await?
    };
    let Some(offer) = offers.into_iter().find(|o| o.tariff.id == tariff_id) else {
        return tariffs(turn, client).await;
    };
    if let [only] = offer.periods.as_slice() {
        let request = GiftRequest {
            tariff_id,
            period_id: only.period_id,
        };
        return quote(turn, client, request, Some(&offer)).await;
    }
    let mut keyboard = Keyboard::new();
    for period in &offer.periods {
        let term = crate::buy::term_label(
            &offer.periods,
            period,
            offer.tariff.traffic.limit_bytes,
            gifts::term(period.days),
        );
        let price = text::money(period.price);
        let data = format!("gp:{}:{}", tariff_id, period.period_id);
        keyboard = keyboard.push(match &period.promotion {
            Some(promotion) => ui::button(
                c,
                "gift.btn.period_promo",
                &[
                    ("term", Text(&term)),
                    ("price", Text(&price)),
                    ("percent", Text(&promotion.percent.to_string())),
                ],
                data,
            ),
            None => ui::button(
                c,
                "gift.btn.period",
                &[("term", Text(&term)), ("price", Text(&price))],
                data,
            ),
        });
    }
    let mut lines = Lines::new();
    lines.add(ui::text(
        c,
        "gift.choose_period",
        &[("tariff", Text(&offer.tariff.name))],
    ));
    crate::buy::promotion_lines(c, &mut lines, &gift_terms(&offer));
    Ok(Screen::new(lines.text())
        .keyboard(keyboard.pair(ui::back(c, "gb"), ui::menu(c)))
        .section(Section::Gifts))
}

fn gift_terms(offer: &GiftOffer) -> Vec<(String, &PeriodOffer)> {
    offer
        .periods
        .iter()
        .map(|p| {
            (
                crate::buy::term_label(
                    &offer.periods,
                    p,
                    offer.tariff.traffic.limit_bytes,
                    text::days(p.days),
                ),
                p,
            )
        })
        .collect()
}

pub(crate) fn picked(rest: &str) -> Option<GiftRequest> {
    parse_pick(rest).map(|(request, _)| request)
}

fn parse_pick(rest: &str) -> Option<(GiftRequest, &str)> {
    let mut parts = rest.splitn(3, ':');
    let tariff = parts.next().and_then(id_arg)?;
    let period = parts.next().and_then(id_arg)?;
    Some((
        GiftRequest {
            tariff_id: TariffId(tariff),
            period_id: PeriodId(period),
        },
        parts.next().unwrap_or(""),
    ))
}

pub async fn summary(turn: &mut Turn<'_>, client: &Client, rest: &str) -> Result<Screen, BotError> {
    let Some((request, _)) = parse_pick(rest) else {
        return tariffs(turn, client).await;
    };
    if !enabled(turn) {
        return main_menu(turn.ctx, client).await;
    }
    let services = turn.services().clone();
    let offers = {
        let mut conn = services.store().conn().await?;
        gifts::offers(
            &mut conn,
            services.settings().currency,
            services.now(),
            services.settings().remna_offset(),
        )
        .await?
    };
    let offer = offers.iter().find(|o| o.tariff.id == request.tariff_id);
    quote(turn, client, request, offer).await
}

async fn quote(
    turn: &mut Turn<'_>,
    client: &Client,
    request: GiftRequest,
    offer: Option<&GiftOffer>,
) -> Result<Screen, BotError> {
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let checkout = &services.checkout().asks_phone();
    let ask = |code| async move {
        checkout
            .quote_item_in(client.id, &item(request, code), Some(ClientChannel::Bot))
            .await
    };
    let code = turn.session.gift_promo.clone();
    let mut removed = None;
    let view = match ask(code.clone()).await {
        Err(err) if code.is_some() => {
            removed = Some(ui::text(
                c,
                "buy.promo_removed",
                &[("error", Text(&text::user_error(&err)))],
            ));
            turn.session.gift_promo = None;
            ask(None).await
        }
        view => view,
    };
    let view = match view {
        Ok(view) => view,
        Err(err) => return Ok(Screen::notice(text::user_error(&err)).section(Section::Gifts)),
    };
    let single = offer
        .filter(|o| matches!(o.periods.as_slice(), [only] if only.period_id == request.period_id));
    let traffic = offer
        .and_then(|o| {
            let period = o
                .periods
                .iter()
                .find(|p| p.period_id == request.period_id)?;
            Some(text::volume(
                period.traffic_limit_bytes.or(o.tariff.traffic.limit_bytes),
            ))
        })
        .unwrap_or_default();
    let quote = &view.quote;
    let stars = quote
        .stars
        .map(|s| ui::text(c, "gift.stars", &[("stars", Text(&text::stars(s.total)))]))
        .unwrap_or_default();
    let label = quote
        .lines
        .first()
        .map(|line| line.shown_label())
        .unwrap_or_default();
    let mut lines = Lines::new();
    if let Some(offer) = single {
        let mut promotion = Lines::new();
        crate::buy::promotion_lines(c, &mut promotion, &gift_terms(offer));
        let promotion = promotion.text();
        let promotion = promotion.trim_start_matches('\n');
        if !promotion.is_empty() {
            lines.add(promotion.to_string());
            lines.blank();
        }
    }
    let coded = turn.session.gift_promo.is_some();
    let priced = coded
        .then(|| crate::gift_promo::quote_text(c, quote, &traffic, &stars))
        .flatten();
    lines.add(priced.unwrap_or_else(|| {
        ui::text(
            c,
            "gift.quote",
            &[
                ("label", Text(&label)),
                ("traffic", Text(&traffic)),
                ("total", Text(&text::money_exact(quote.total))),
                ("stars", Html(&stars)),
            ],
        )
    }));
    crate::gift_promo::notes(c, &view, &mut lines);
    if let Some(removed) = removed {
        lines.add(removed);
    }
    let pay = if coded { crate::gift_promo::PAY } else { "gy" };
    let mut keyboard = Keyboard::new();
    for method in &view.methods {
        match (&method.unavailable, method.amount) {
            (None, Some(amount)) => {
                keyboard = keyboard.push(ui::button(
                    c,
                    "buy.btn.method",
                    &[
                        ("method", Text(&method.title)),
                        ("amount", Text(&text::amount(amount))),
                    ],
                    format!(
                        "{pay}:{}:{}:{}",
                        request.tariff_id,
                        request.period_id,
                        crate::buy::pay_target(method.provider, method.method.as_deref())
                    ),
                ));
            }
            (Some(Unavailable::InsufficientBalance { balance, missing }), _) => {
                lines.add(ui::text(
                    c,
                    "buy.balance_short",
                    &[
                        ("missing", Text(&text::money_exact(*missing))),
                        ("balance", Text(&text::money_exact(*balance))),
                    ],
                ));
            }
            _ => {}
        }
    }
    if view.methods.iter().all(|m| m.unavailable.is_some()) {
        lines.add(ui::text(c, "buy.no_methods", &[]));
    }
    let pick = format!("{}:{}", request.tariff_id, request.period_id);
    keyboard = keyboard.push(crate::gift_promo::button(turn, c, &pick).await?);
    let back = match single {
        Some(_) => "gb".to_string(),
        None => format!("gt:{}", request.tariff_id),
    };
    Ok(Screen::new(lines.text())
        .keyboard(keyboard.pair(ui::back(c, back), ui::menu(c)))
        .section(Section::Gifts))
}

pub async fn pay(
    turn: &mut Turn<'_>,
    client: &Client,
    rest: &str,
    coded: bool,
) -> Result<Screen, BotError> {
    let Some((request, target)) = parse_pick(rest) else {
        return tariffs(turn, client).await;
    };
    let code = turn.session.gift_promo.clone().filter(|_| coded);
    if coded && code.is_none() {
        return summary(turn, client, rest).await;
    }
    let (provider, method) = crate::buy::split_target(target);
    if !provider.is_empty() {
        let back = crate::buy::back_from(turn, target);
        if let Some(screen) =
            crate::buy::receipt_gate(turn, client, provider, method, &back).await?
        {
            return Ok(screen);
        }
    }
    if provider.is_empty() {
        return summary(turn, client, rest).await;
    }
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let result = services
        .checkout()
        .no_receipt(turn.no_receipt)
        .payer_phone(turn.payer_phone.clone())
        .start_item_with_amount(
            client.id,
            &ItemCheckoutRequest {
                item: item(request, code),
                provider: provider.to_string(),
                method: method.map(str::to_string),
                channel: Channel::Bot,
                return_url: None,
            },
        )
        .await;
    let (result, amount) = match result {
        Ok(pair) => pair,
        Err(err) => return Ok(Screen::notice(text::user_error(&err))),
    };
    if coded {
        turn.session.gift_promo_spent();
    }
    let mut details = crate::payment::Details::new(amount);
    let what = what(&services, request, &mut details).await;
    if let CheckoutResult::Redirect { payment_id, .. } = &result
        && provider == providers::GRAM
        && crate::buy::send_gram_widget(turn, *payment_id, &what).await?
    {
        return Ok(
            Screen::new(details.render(c, "pay.gram_ready", &[("what", Html(&what))]))
                .keyboard(Keyboard::new().push(ui::menu(c)))
                .section(Section::Payment),
        );
    }
    Ok(match result {
        CheckoutResult::Completed { .. } => {
            Screen::new(details.render(c, "gift.paid_balance", &[]))
                .keyboard(
                    Keyboard::new()
                        .push(ui::button(c, "gift.btn.mine", &[], "gl"))
                        .push(ui::menu(c)),
                )
                .section(Section::Gifts)
                .in_app()
        }
        other => details.screen(c, &other, &what),
    })
}

async fn what(
    services: &sn_services::Services,
    request: GiftRequest,
    details: &mut crate::payment::Details,
) -> String {
    let content = services.bot_content_in(lang::current());
    let found = match services.store().conn().await {
        Ok(mut conn) => conn.tariffs().get(request.tariff_id).await.ok(),
        Err(_) => None,
    };
    let (tariff, days) = match found {
        Some(tariff) => {
            let period = tariff.period(request.period_id);
            details.traffic = period.map(|p| text::volume(tariff.period_traffic(p).limit_bytes));
            let days = period.map_or(0, |p| p.days);
            (tariff.name, days)
        }
        None => ("Подписка".to_string(), 0),
    };
    details.render(
        &content,
        "pay.what_gift",
        &[
            ("tariff", Text(&tariff)),
            ("term", Text(&gifts::term(days.max(1)))),
        ],
    )
}

pub async fn mine(turn: &mut Turn<'_>, client: &Client) -> Result<Screen, BotError> {
    if !enabled(turn) {
        return main_menu(turn.ctx, client).await;
    }
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let offset = services.settings().remna_offset();
    let list = gifts::mine(&services.module_context(), client.id).await?;
    let mut lines = Lines::new();
    lines.add(ui::text(c, "gift.mine_title", &[]));
    if list.is_empty() {
        lines.add(ui::text(c, "gift.mine_empty", &[]));
    }
    let mut keyboard = Keyboard::new();
    for entry in list.iter().take(10) {
        let gift = &entry.gift;
        let status = match gift.status {
            GiftStatus::Active => match gift.expires_at {
                Some(at) => ui::text(
                    c,
                    "gift.state_active",
                    &[("date", Text(&text::date(at, offset)))],
                ),
                None => ui::text(c, "gift.state_active_open", &[]),
            },
            GiftStatus::Redeemed => ui::text(
                c,
                "gift.state_redeemed",
                &[(
                    "date",
                    Text(
                        &gift
                            .redeemed_at
                            .map(|at| text::date(at, offset))
                            .unwrap_or_default(),
                    ),
                )],
            ),
            GiftStatus::Expired => ui::text(
                c,
                "gift.state_expired",
                &[(
                    "date",
                    Text(
                        &gift
                            .expires_at
                            .map(|at| text::date(at, offset))
                            .unwrap_or_default(),
                    ),
                )],
            ),
            GiftStatus::Canceled if !gift.returned => ui::text(c, "gift.state_withdrawn", &[]),
            GiftStatus::Canceled => ui::text(c, "gift.state_canceled", &[]),
        };
        lines.blank();
        lines.add(ui::text(
            c,
            "gift.mine_item",
            &[
                ("code", Text(&gift.code)),
                ("tariff", Text(&gift.tariff_name)),
                ("term", Text(&entry.term)),
                ("traffic", Text(&text::gift_volume(gift.package_bytes))),
                ("status", Html(&status)),
            ],
        ));
        if let Some(link) = &entry.links.bot {
            lines.add(ui::text(c, "gift.mine_link", &[("link", Text(link))]));
        }
        if entry.refund.is_some() {
            keyboard = keyboard.push(ui::button(
                c,
                "gift.btn.cancel",
                &[("code", Text(&gift.code))],
                format!("{CANCEL}:{}", gift.id),
            ));
        }
    }
    Ok(Screen::new(lines.text())
        .keyboard(keyboard.pair(home_button(c), ui::menu(c)))
        .section(Section::Gifts))
}

async fn cancelable(
    turn: &Turn<'_>,
    client: &Client,
    id: i64,
) -> Result<Option<(MyGift, Amount)>, BotError> {
    Ok(gifts::mine(&turn.services().module_context(), client.id)
        .await?
        .into_iter()
        .find(|entry| entry.gift.id == id)
        .and_then(|entry| {
            let amount = entry.refund?;
            Some((entry, amount))
        }))
}

pub async fn cancel_confirm(
    turn: &mut Turn<'_>,
    client: &Client,
    rest: &str,
) -> Result<Screen, BotError> {
    if !enabled(turn) {
        return main_menu(turn.ctx, client).await;
    }
    let found = match id_arg(rest) {
        Some(id) => cancelable(turn, client, id).await?,
        None => None,
    };
    let Some((entry, amount)) = found else {
        return mine(turn, client).await;
    };
    let content = turn.content();
    let c = &*content;
    Ok(Screen::new(ui::text(
        c,
        "gift.cancel_confirm",
        &[
            ("code", Text(&entry.gift.code)),
            ("tariff", Text(&entry.gift.tariff_name)),
            ("term", Text(&entry.term)),
            ("amount", Text(&text::amount(amount))),
        ],
    ))
    .keyboard(
        Keyboard::new()
            .push(ui::button(
                c,
                "gift.btn.cancel_yes",
                &[("amount", Text(&text::amount(amount)))],
                format!("{CANCEL_DONE}:{}:{}", entry.gift.id, amount.minor),
            ))
            .push(ui::button(c, "gift.btn.cancel_no", &[], "gl")),
    )
    .section(Section::Gifts))
}

pub async fn cancel(turn: &mut Turn<'_>, client: &Client, rest: &str) -> Result<Screen, BotError> {
    if !enabled(turn) {
        return main_menu(turn.ctx, client).await;
    }
    let Some((id, minor)) = rest
        .split_once(':')
        .and_then(|(id, minor)| Some((id_arg(id)?, minor.parse::<i64>().ok()?)))
    else {
        return mine(turn, client).await;
    };
    let ctx = turn.services().module_context();
    let Some(entry) = gifts::mine(&ctx, client.id)
        .await?
        .into_iter()
        .find(|entry| entry.gift.id == id)
    else {
        return mine(turn, client).await;
    };
    let expected = Amount::new(minor, turn.services().settings().currency.into());
    let content = turn.content();
    let c = &*content;
    let keyboard = Keyboard::new()
        .push(ui::button(c, "gift.btn.mine", &[], "gl"))
        .push(ui::menu(c));
    match gifts::cancel_own(&ctx, client.id, &entry.gift.code, expected).await {
        Ok(done) => Ok(Screen::new(ui::text(
            c,
            "gift.cancel_done",
            &[
                ("code", Text(&entry.gift.code)),
                (
                    "amount",
                    Text(&text::amount(done.amount.unwrap_or(expected))),
                ),
            ],
        ))
        .keyboard(keyboard)
        .section(Section::Gifts)),
        Err(GiftError::Rejected(rejection)) => Ok(Screen::new(rejection.message())
            .keyboard(keyboard)
            .section(Section::Gifts)),
        Err(GiftError::Module(err)) => Ok(Screen::notice(text::user_error(
            &sn_services::ServiceError::Module(err),
        ))),
    }
}

pub fn ask_code(turn: &mut Turn<'_>) -> Screen {
    turn.session.wait_for(Awaiting::GiftCode);
    let content = turn.content();
    Screen::new(ui::text(&content, "gift.ask_code", &[]))
        .keyboard(Keyboard::new().push(ui::cancel(&content, "m")))
        .section(Section::Gifts)
}

fn rejection_screen(c: &BotContent, rejection: &GiftRejection, retry: bool) -> Screen {
    let mut keyboard = Keyboard::new();
    if retry {
        keyboard = keyboard.push(ui::button(c, "gift.btn.redeem", &[], "ga"));
    }
    Screen::new(rejection.message())
        .keyboard(keyboard.push(ui::menu(c)))
        .section(Section::Gifts)
}

fn current_name(current: &sn_modules::GrantCurrent) -> String {
    current
        .tariff
        .clone()
        .unwrap_or_else(|| lang::pick("Подписка", "Subscription").to_string())
}

fn extend_button(
    c: &BotContent,
    choice: &sn_modules::GrantCurrent,
    offset: chrono::FixedOffset,
) -> Option<crate::telegram::Button> {
    let tariff = current_name(choice);
    let data = format!("gr:{}", choice.subscription_id);
    let Some(index) = choice.number else {
        return ui::button(c, "gift.btn.extend", &[("tariff", Text(&tariff))], data);
    };
    let number = index.to_string();
    let date = choice
        .expire_at
        .map(|at| text::date(at, offset))
        .unwrap_or_default();
    let mut subscription = format!("{tariff} · {number}");
    if let Some(at) = choice.expire_at {
        let when = if choice.active {
            lang::pick("до", "until")
        } else {
            lang::pick("истекла", "expired")
        };
        subscription.push_str(&format!(" · {when} {}", text::day_month(at, offset)));
    }
    ui::button(
        c,
        "gift.btn.extend_numbered",
        &[
            ("subscription", Text(&subscription)),
            ("tariff", Text(&tariff)),
            ("sub_index", Text(&number)),
            ("date", Text(&date)),
        ],
        data,
    )
}

fn preview_screen(c: &BotContent, preview: &RedeemPreview, offset: chrono::FixedOffset) -> Screen {
    let gift = &preview.gift;
    let mut lines = Lines::new();
    lines.add(ui::text(
        c,
        "gift.preview",
        &[
            ("tariff", Text(&gift.tariff)),
            ("term", Text(&gift.term)),
            ("traffic", Text(&text::gift_volume(gift.package_bytes))),
        ],
    ));
    let trial = preview
        .current
        .as_ref()
        .is_some_and(|cur| cur.kind == SubscriptionKind::Trial);
    let plan = match (preview.plan, &preview.current) {
        (PlanKind::Change, Some(_)) if trial => {
            ui::text(c, "gift.plan_trial", &[("tariff", Text(&gift.tariff))])
        }
        (PlanKind::Change, Some(current)) => ui::text(
            c,
            "gift.plan_change",
            &[
                ("tariff", Text(&gift.tariff)),
                ("current", Text(&current_name(current))),
            ],
        ),
        (PlanKind::Renewal, Some(current)) => ui::text(
            c,
            "gift.plan_renewal",
            &[("current", Text(&current_name(current)))],
        ),
        _ if !preview.new_allowed => ui::text(c, "gift.plan_limit", &[]),
        _ if preview.multi && !preview.choices.is_empty() => ui::text(c, "gift.plan_separate", &[]),
        _ => ui::text(c, "gift.plan_new", &[]),
    };
    lines.add(plan);
    if gift.own {
        lines.add(ui::text(c, "gift.own", &[]));
    }
    let mut keyboard = Keyboard::new();
    if preview.multi && !preview.choices.is_empty() && preview.current.is_none() {
        lines.add(ui::text(
            c,
            if preview.new_allowed {
                "gift.choose_target"
            } else {
                "gift.choose_existing"
            },
            &[],
        ));
        for choice in &preview.choices {
            keyboard = keyboard.push(extend_button(c, choice, offset));
        }
        if preview.new_allowed {
            keyboard = keyboard.push(ui::button(c, "gift.btn.new", &[], "gr:n"));
        }
    } else {
        keyboard = keyboard.push(ui::button(c, "gift.btn.activate", &[], "gr"));
    }
    Screen::new(lines.text())
        .keyboard(keyboard.push(ui::menu(c)))
        .section(Section::Gifts)
}

pub async fn open_code(
    turn: &mut Turn<'_>,
    client: &Client,
    raw: &str,
) -> Result<Screen, BotError> {
    if !enabled(turn) {
        return main_menu(turn.ctx, client).await;
    }
    let content = turn.content();
    let c = &*content;
    let ctx = turn.services().module_context();
    match gifts::preview(&ctx, client.id, raw, GrantTarget::Auto).await {
        Ok(preview) => {
            turn.session.gift_code = Some(preview.gift.code.clone());
            Ok(preview_screen(
                c,
                &preview,
                turn.services().settings().remna_offset(),
            ))
        }
        Err(GiftError::Rejected(rejection)) => {
            let retry = matches!(rejection, GiftRejection::NotFound);
            Ok(rejection_screen(c, &rejection, retry))
        }
        Err(GiftError::Module(err)) => Ok(Screen::notice(text::user_error(
            &sn_services::ServiceError::Module(err),
        ))),
    }
}

pub async fn code_entered(
    turn: &mut Turn<'_>,
    client: &Client,
    raw: &str,
) -> Result<Screen, BotError> {
    open_code(turn, client, raw).await
}

pub async fn redeem(turn: &mut Turn<'_>, client: &Client, rest: &str) -> Result<Screen, BotError> {
    if !enabled(turn) {
        return main_menu(turn.ctx, client).await;
    }
    let Some(code) = turn.session.gift_code.take() else {
        return Ok(ask_code(turn));
    };
    let target = match rest {
        "n" => GrantTarget::New,
        other => match id_arg(other) {
            Some(id) => GrantTarget::Subscription(SubscriptionId(id)),
            None => GrantTarget::Auto,
        },
    };
    let content = turn.content();
    let c = &*content;
    let ctx = turn.services().module_context();
    match gifts::redeem(&ctx, client.id, &code, target).await {
        Ok(done) => Ok(Screen::new(ui::text(
            c,
            "gift.redeemed",
            &[
                ("tariff", Text(&done.gift.tariff)),
                ("term", Text(&done.gift.term)),
                ("traffic", Text(&text::gift_volume(done.gift.package_bytes))),
            ],
        ))
        .keyboard(
            Keyboard::new()
                .push(ui::button(c, "common.btn.subscription", &[], "subs"))
                .push(ui::menu(c)),
        )
        .section(Section::Gifts)
        .in_app()),
        Err(GiftError::Rejected(rejection)) => Ok(rejection_screen(c, &rejection, false)),
        Err(GiftError::Module(err)) => Ok(Screen::notice(text::user_error(
            &sn_services::ServiceError::Module(err),
        ))),
    }
}

fn link_rejection(c: &BotContent, rejection: &LinkRejection) -> String {
    let key = match rejection {
        LinkRejection::NotFound => "pl.not_found",
        LinkRejection::Disabled => "pl.disabled",
        LinkRejection::Expired => "pl.expired",
        LinkRejection::Exhausted => "pl.exhausted",
        LinkRejection::AlreadyUsed => "pl.already_used",
        LinkRejection::Confirm => "pl.again",
        LinkRejection::Denied => "pl.denied",
        LinkRejection::Grant(refusal) if refusal.code == "grant.has_subscription" => {
            "pl.has_subscription"
        }
        LinkRejection::Grant(refusal) => return refusal.message.clone(),
    };
    ui::text(c, key, &[])
}

pub async fn promo_link(
    turn: &mut Turn<'_>,
    client: &Client,
    code: &str,
) -> Result<Screen, BotError> {
    if !turn.services().modules().is_enabled(ModuleId::Promolinks) {
        return main_menu(turn.ctx, client).await;
    }
    let ctx = turn.services().module_context();
    let outcome = promolinks::activate(&ctx, client.id, code).await;
    promo_link_outcome(turn, client, code, outcome).await
}

pub async fn promo_link_confirmed(
    turn: &mut Turn<'_>,
    client: &Client,
    token: &str,
) -> Result<Screen, BotError> {
    if !turn.services().modules().is_enabled(ModuleId::Promolinks) {
        return main_menu(turn.ctx, client).await;
    }
    let Some(code) = turn.session.promo_link.take() else {
        let content = turn.content();
        return Ok(Screen::new(ui::text(&content, "pl.again", &[]))
            .keyboard(Keyboard::new().push(ui::menu(&content)))
            .section(Section::PromoLinks));
    };
    let ctx = turn.services().module_context();
    let outcome = promolinks::activate_confirmed(&ctx, client.id, &code, token).await;
    promo_link_outcome(turn, client, &code, outcome).await
}

async fn promo_link_check(
    turn: &mut Turn<'_>,
    client: &Client,
    code: &str,
) -> Result<Screen, BotError> {
    let token = antibot::challenge(
        &turn.services().module_context(),
        client.id,
        antibot::PROMO_LINK,
        antibot::Surface::Bot,
    )
    .await?
    .token;
    turn.session.promo_link = Some(code.to_string());
    let content = turn.content();
    let c = &*content;
    Ok(Screen::new(ui::text(c, "pl.confirm", &[]))
        .keyboard(
            Keyboard::new()
                .push(ui::button(
                    c,
                    "pl.btn.confirm",
                    &[],
                    format!("{PROMO_CONFIRM}:{token}"),
                ))
                .push(ui::menu(c)),
        )
        .section(Section::PromoLinks))
}

async fn promo_link_outcome(
    turn: &mut Turn<'_>,
    client: &Client,
    code: &str,
    outcome: Result<Activated, LinkError>,
) -> Result<Screen, BotError> {
    if matches!(outcome, Err(LinkError::Rejected(LinkRejection::Confirm))) {
        return promo_link_check(turn, client, code).await;
    }
    turn.session.promo_link = None;
    let content = turn.content();
    let c = &*content;
    match outcome {
        Ok(done) => Ok(Screen::new(ui::text(
            c,
            "pl.done",
            &[("days", Text(&text::days(done.days)))],
        ))
        .keyboard(
            Keyboard::new()
                .push(ui::button(c, "common.btn.subscription", &[], "subs"))
                .push(ui::menu(c)),
        )
        .section(Section::PromoLinks)
        .in_app()),
        Err(LinkError::Rejected(rejection)) => Ok(Screen::new(link_rejection(c, &rejection))
            .keyboard(Keyboard::new().push(ui::menu(c)))
            .section(Section::PromoLinks)),
        Err(LinkError::Module(err)) => Ok(Screen::notice(text::user_error(
            &sn_services::ServiceError::Module(err),
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, TimeZone, Utc};
    use sn_domain::bot_content::{ButtonOverride, Content, ContentConfig};
    use sn_domain::client::Locale;
    use sn_modules::GrantCurrent;

    #[test]
    fn одинаковые_подписки_различимы_даже_в_один_день() {
        let offset = FixedOffset::east_opt(3 * 3600).unwrap();
        let mut choice = GrantCurrent {
            subscription_id: SubscriptionId(42),
            number: None,
            tariff: Some("Стандарт".into()),
            kind: SubscriptionKind::Gift,
            expire_at: Some(Utc.with_ymd_and_hms(2027, 2, 13, 22, 0, 0).unwrap()),
            active: true,
        };
        let c = BotContent::default();
        assert_eq!(
            extend_button(&c, &choice, offset).unwrap().text,
            "Продлить «Стандарт»"
        );
        choice.number = Some(1);
        let first = extend_button(&c, &choice, offset).unwrap();
        assert_eq!(
            first.text.replace('\u{a0}', " "),
            "Продлить Стандарт · 1 · до 14 февраля"
        );
        assert_eq!(first.callback_data.as_deref(), Some("gr:42"));
        choice.subscription_id = SubscriptionId(307);
        choice.number = Some(3);
        let third = extend_button(&c, &choice, offset).unwrap();
        assert!(third.text.starts_with("Продлить Стандарт · 3 · "));
        assert_eq!(third.callback_data.as_deref(), Some("gr:307"));

        let mut config = ContentConfig::default();
        config.buttons.insert(
            "gift.btn.extend_numbered".into(),
            ButtonOverride {
                text: Some("{tariff} №{sub_index} до {date}".into()),
                ..Default::default()
            },
        );
        let custom = BotContent {
            content: Content::new(config),
            ..Default::default()
        };
        assert_eq!(
            extend_button(&custom, &choice, offset)
                .unwrap()
                .text
                .replace('\u{a0}', " "),
            "Стандарт №3 до 14 февраля 2027"
        );

        let en = BotContent {
            content: Content::default().in_locale(Locale::En),
            ..Default::default()
        };
        lang::sync_scope(Locale::En, || {
            choice.active = false;
            assert!(
                extend_button(&en, &choice, offset)
                    .unwrap()
                    .text
                    .starts_with("Renew Стандарт · 3 · expired ")
            );
            choice.expire_at = None;
            assert_eq!(
                extend_button(&en, &choice, offset).unwrap().text,
                "Renew Стандарт · 3"
            );
        });
    }
}
