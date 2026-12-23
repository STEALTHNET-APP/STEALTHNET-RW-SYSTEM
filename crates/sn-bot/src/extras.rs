use crate::BotError;
use crate::handler::{Screen, Turn, id_arg, live, main_menu};
use crate::session::{Awaiting, WithdrawalDraft};
use crate::telegram::{Button, Keyboard, strip_tags};
use crate::text;
use crate::ui::{self, Html, Lines, Text};
use chrono::FixedOffset;
use sn_domain::access::ClientChannel;
use sn_domain::bot_content::Section;
use sn_domain::bot_layout::{Screen as LayoutScreen, stack};
use sn_domain::client::Client;
use sn_domain::ids::SubscriptionId;
use sn_domain::lang;
use sn_domain::module::ModuleId;
use sn_domain::money::Money;
use sn_domain::payment::providers;
use sn_domain::pricing::QuoteLineKind;
use sn_domain::tariff::TrafficLeftover;
use sn_domain::traffic::TrafficReset;
use sn_modules::catalog::contests;
use sn_modules::catalog::options::{
    self, AddonsOffer, DevicesOffer, DevicesRemoval, DevicesRequest, ITEM_DEVICES, ITEM_TRAFFIC,
    OptionsError, TrafficOffer, TrafficRequest,
};
use sn_modules::catalog::promo::{self, PromoCode, PromoError, PromoRejection, Purpose};
use sn_modules::catalog::referral::{
    self, PayoutOption, ReferralDetails, ReferralError, ReferralOverview, ReferralRejection,
    TransferRequest, Withdrawal, WithdrawalRequest, WithdrawalStatus,
};
use sn_modules::{HeldLimit, ModuleError};
use sn_payments::Unavailable;
use sn_services::ServiceError;
use sn_services::bot_content::BotContent;
use sn_services::checkout::{Channel, CheckoutResult, ItemCheckoutRequest, ItemRequest};
use sn_services::referral_links;
use sn_store::ReferralLevel;
use uuid::Uuid;

fn module_error(err: ModuleError) -> String {
    text::user_error(&ServiceError::Module(err))
}

pub async fn entry(turn: &mut Turn<'_>, client: &Client, key: &str) -> Result<Screen, BotError> {
    let modules = turn.services().modules().clone();
    match key {
        promo::BOT_ENTRY if modules.is_enabled(ModuleId::Promo) => Ok(promo_prompt(turn)),
        referral::BOT_ENTRY if modules.is_enabled(ModuleId::Referral) => {
            referral_screen(turn, client).await
        }
        options::BOT_ENTRY if modules.is_enabled(ModuleId::Options) => {
            options_start(turn, client).await
        }
        sn_modules::catalog::gifts::BOT_ENTRY if modules.is_enabled(ModuleId::Gifts) => {
            crate::gifts::home(turn, client).await
        }
        contests::BOT_ENTRY if modules.is_enabled(ModuleId::Contests) => {
            crate::contests::entry(turn, client).await
        }
        _ => main_menu(turn.ctx, client).await,
    }
}

fn promo_prompt(turn: &mut Turn<'_>) -> Screen {
    turn.session.wait_for(Awaiting::PromoCode);
    let content = turn.content();
    Screen::new(ui::text(&content, "promo.prompt", &[]))
        .keyboard(Keyboard::new().push(ui::cancel(&content, "m")))
        .section(Section::Promo)
}

pub async fn promo_entered(
    turn: &mut Turn<'_>,
    client: &Client,
    raw: &str,
) -> Result<Screen, BotError> {
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let ctx = services.module_context();
    let checked = promo::check(
        &ctx,
        client.id,
        raw,
        Purpose::Enter {
            currency: services.settings().currency,
        },
    )
    .await;
    let code = match checked {
        Ok(code) => code,
        Err(PromoError::Rejected(rejection)) => {
            return Ok(Screen::new(rejection.message())
                .keyboard(
                    Keyboard::new()
                        .push(ui::button(
                            c,
                            "buy.btn.promo_other",
                            &[],
                            format!("x:{}", promo::BOT_ENTRY),
                        ))
                        .push(ui::menu(c)),
                )
                .section(Section::Promo));
        }
        Err(PromoError::Grant(refusal)) => return Ok(Screen::notice(refusal.message)),
        Err(PromoError::Module(err)) => return Ok(Screen::notice(module_error(err))),
    };
    if code.scope.for_gifts() {
        return Ok(crate::gift_promo::saved(turn, code));
    }
    if code.is_discount() {
        let label = code.shown_label();
        turn.session.promo = Some(code.code);
        return Ok(
            Screen::new(ui::text(c, "promo.saved", &[("code", Text(&label))]))
                .keyboard(
                    Keyboard::new()
                        .push(ui::button(c, "promo.btn.choose_tariff", &[], "buy"))
                        .push(ui::menu(c)),
                )
                .section(Section::Promo),
        );
    }
    days_entered(turn, client, code, DaysFrom::Promo).await
}

pub const DAYS_PICK: &str = "pc";
pub const DAYS_PICK_CHECKOUT: &str = "pcs";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaysFrom {
    Promo,
    Checkout,
}

impl DaysFrom {
    fn pick(self) -> &'static str {
        match self {
            DaysFrom::Promo => DAYS_PICK,
            DaysFrom::Checkout => DAYS_PICK_CHECKOUT,
        }
    }

    fn section(self) -> Section {
        match self {
            DaysFrom::Promo => Section::Promo,
            DaysFrom::Checkout => Section::Buy,
        }
    }

    fn back(self, c: &BotContent) -> Option<Button> {
        match self {
            DaysFrom::Promo => None,
            DaysFrom::Checkout => ui::button(c, "buy.btn.back_to_payment", &[], "sum"),
        }
    }
}

pub async fn days_entered(
    turn: &mut Turn<'_>,
    client: &Client,
    promo: PromoCode,
    from: DaysFrom,
) -> Result<Screen, BotError> {
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let subscriptions: Vec<_> = live(services.subscriptions().list_for_client(client.id).await?)
        .into_iter()
        .filter(|s| s.remna.is_some())
        .collect();
    let code = promo.code;
    match subscriptions.as_slice() {
        [] if promo.first_tariff_id.is_some() => start_days(turn, client, &code, from).await,
        [] => Ok(match from {
            DaysFrom::Promo => {
                Screen::notice(PromoRejection::NoSubscription.message()).section(Section::Promo)
            }
            DaysFrom::Checkout => Screen::new(ui::text(c, "buy.promo_days_later", &[]))
                .keyboard(Keyboard::new().push(from.back(c)))
                .section(Section::Buy),
        }),
        [only] => {
            turn.session.days_code = Some(code);
            activate_days(turn, client, only.id.0, from).await
        }
        many => {
            turn.session.days_code = Some(code);
            let keyboard = crate::sub_list::picker(&services, c, many, from.pick(), None).await;
            let leave = match from {
                DaysFrom::Promo => ui::cancel(c, "m"),
                DaysFrom::Checkout => from.back(c),
            };
            Ok(Screen::new(ui::text(c, "promo.which_sub", &[]))
                .keyboard(keyboard.push(leave))
                .section(from.section()))
        }
    }
}

async fn start_days(
    turn: &mut Turn<'_>,
    client: &Client,
    code: &str,
    from: DaysFrom,
) -> Result<Screen, BotError> {
    let content = turn.content();
    let c = &*content;
    let ctx = turn.services().module_context();
    let refused = |message: String| {
        Screen::notice(message)
            .keyboard(Keyboard::new().push(from.back(c)).push(ui::menu(c)))
            .section(from.section())
    };
    let done = match promo::activate_first(&ctx, client.id, code).await {
        Ok(done) => done,
        Err(PromoError::Rejected(rejection)) => return Ok(refused(rejection.message().into())),
        Err(PromoError::Grant(refusal)) => return Ok(refused(refusal.message)),
        Err(PromoError::Module(err)) => return Ok(refused(module_error(err))),
    };
    let (key, subscription) = match done.subscription_id {
        Some(id) => ("promo.days_added", format!("sub:{id}")),
        None => ("promo.started", "subs".to_string()),
    };
    Ok(
        Screen::new(ui::text(c, key, &[("days", Text(&text::days(done.days)))]))
            .keyboard(
                Keyboard::new()
                    .push(from.back(c))
                    .push(ui::button(c, "common.btn.subscription", &[], subscription))
                    .push(ui::menu(c)),
            )
            .section(from.section()),
    )
}

pub async fn activate_days(
    turn: &mut Turn<'_>,
    client: &Client,
    subscription_id: i64,
    from: DaysFrom,
) -> Result<Screen, BotError> {
    let Some(code) = turn.session.days_code.take() else {
        return match from {
            DaysFrom::Promo => Ok(promo_prompt(turn)),
            DaysFrom::Checkout => crate::buy::summary(turn, client).await,
        };
    };
    let content = turn.content();
    let c = &*content;
    let ctx = turn.services().module_context();
    match promo::activate(&ctx, client.id, &code, SubscriptionId(subscription_id)).await {
        Ok(done) => Ok(Screen::new(ui::text(
            c,
            "promo.days_added",
            &[("days", Text(&text::days(done.days)))],
        ))
        .keyboard(
            Keyboard::new()
                .push(from.back(c))
                .push(ui::button(
                    c,
                    "common.btn.subscription",
                    &[],
                    format!("sub:{subscription_id}"),
                ))
                .push(ui::menu(c)),
        )
        .section(from.section())),
        Err(PromoError::Rejected(rejection)) => Ok(Screen::notice(rejection.message())
            .keyboard(Keyboard::new().push(from.back(c)))
            .section(from.section())),
        Err(PromoError::Grant(refusal)) => Ok(Screen::notice(refusal.message)
            .keyboard(Keyboard::new().push(from.back(c)))
            .section(from.section())),
        Err(PromoError::Module(err)) => Ok(match from {
            DaysFrom::Promo => Screen::notice(module_error(err)),
            DaysFrom::Checkout => Screen::notice(module_error(err))
                .keyboard(Keyboard::new().push(from.back(c)))
                .section(Section::Buy),
        }),
    }
}

fn back_to_referral(turn: &Turn<'_>, key: &str) -> Keyboard {
    let content = turn.content();
    Keyboard::new().push(ui::button(
        &content,
        key,
        &[],
        format!("x:{}", referral::BOT_ENTRY),
    ))
}

struct Invite {
    bot: Option<String>,
    site: Option<String>,
}

fn invite(turn: &Turn<'_>, overview: &ReferralOverview) -> Invite {
    let bot = overview.bot_link.clone().or_else(|| {
        turn.ctx
            .username
            .as_deref()
            .map(|username| referral::invite_link(username, &overview.code))
    });
    let site = referral_links::site_url(turn.services().settings().public_url.as_deref())
        .map(|base| format!("{base}/?ref={}", text::url_encode(&overview.code)));
    Invite { bot, site }
}

fn standard_referral(c: &BotContent, overview: &ReferralOverview, link: Option<&str>) -> Lines {
    let mut lines = Lines::new();
    lines.add(ui::text(c, "ref.title", &[]));
    match &overview.gift {
        Some(gift) => {
            lines.add(ui::text(c, "ref.gift", &[("gift", Text(&gift.label()))]));
            if gift.skip_promo {
                lines.add(ui::text(c, "ref.gift_promo", &[]));
            }
        }
        None => {
            let percent = overview.levels[0].to_string();
            let percent = [("percent", Text(percent.as_str()))];
            match &overview.first {
                Some(first) => {
                    lines.add(ui::text(
                        c,
                        "ref.first",
                        &[
                            ("first_percent", Text(&first.percent.to_string())),
                            ("first_payments", Text(&first.label())),
                        ],
                    ));
                    lines.add(ui::text(c, "ref.next", &percent));
                }
                None => lines.add(ui::text(c, "ref.percent", &percent)),
            }
            for (key, percent) in [
                ("ref.level2", overview.levels[1]),
                ("ref.level3", overview.levels[2]),
            ] {
                if percent > 0 {
                    lines.add(ui::text(c, key, &[("percent", Text(&percent.to_string()))]));
                }
            }
        }
    }
    if let Some(friend) = &overview.friend {
        lines.add(ui::text(
            c,
            "ref.friend",
            &[("friend_bonus", Text(&friend.label()))],
        ));
    }
    if let Some(discount) = &overview.friend_discount {
        lines.add(ui::text(
            c,
            "ref.friend_discount",
            &[("friend_discount", Text(&discount.label()))],
        ));
    }
    if let Some(link) = link {
        lines.add(ui::text(c, "ref.link", &[("link", Text(link))]));
    }
    lines.add(ui::text(
        c,
        "ref.invited",
        &[("count", Text(&overview.invited.to_string()))],
    ));
    let money = match &overview.gift {
        Some(gift) => {
            lines.add(ui::text(
                c,
                "ref.gifts",
                &[("count", Text(&gift.received.to_string()))],
            ));
            if gift.waiting > 0 {
                lines.add(ui::text(
                    c,
                    "ref.gifts_waiting",
                    &[("count", Text(&gift.waiting.to_string()))],
                ));
            }
            overview.balance.minor > 0 || overview.withdrawals.iter().any(unpaid)
        }
        None => {
            lines.add(ui::text(
                c,
                "ref.earned",
                &[("amount", Text(&text::money_exact(overview.earned)))],
            ));
            true
        }
    };
    if money {
        lines.add(ui::text(
            c,
            "ref.balance",
            &[("amount", Text(&text::money_exact(overview.balance)))],
        ));
        if overview.transferred.minor > 0 {
            lines.add(ui::text(
                c,
                "ref.transferred",
                &[("amount", Text(&text::money_exact(overview.transferred)))],
            ));
        }
    }
    lines
}

fn own_referral(
    c: &BotContent,
    overview: &ReferralOverview,
    details: &ReferralDetails,
    invite: &Invite,
) -> String {
    let [first, second, third] = &details.levels;
    let used = |n: usize, level: &ReferralLevel| overview.levels[n] > 0 || level.earned.minor > 0;
    let percent = |n: usize| overview.levels[n].to_string();
    let (second_on, third_on) = (used(1, second), used(2, third));
    let payouts = overview.withdrawals_enabled;
    let values: [(&str, Option<String>); 21] = [
        ("percent1", Some(percent(0))),
        (
            "first_percent",
            overview.first.map(|first| first.percent.to_string()),
        ),
        ("first_payments", overview.first.map(|first| first.label())),
        ("friend_bonus", overview.friend.map(|friend| friend.label())),
        (
            "friend_discount",
            overview.friend_discount.as_ref().map(|view| view.label()),
        ),
        ("invited1", Some(first.invited.to_string())),
        ("buyers", Some(details.buyers.to_string())),
        ("income1", Some(text::money_exact(first.earned))),
        ("percent2", second_on.then(|| percent(1))),
        ("invited2", second_on.then(|| second.invited.to_string())),
        (
            "income2",
            second_on.then(|| text::money_exact(second.earned)),
        ),
        ("percent3", third_on.then(|| percent(2))),
        ("invited3", third_on.then(|| third.invited.to_string())),
        ("income3", third_on.then(|| text::money_exact(third.earned))),
        ("earned", Some(text::money_exact(overview.earned))),
        (
            "withdrawn",
            (payouts || details.withdrawn.minor > 0).then(|| text::money_exact(details.withdrawn)),
        ),
        ("transferred", Some(text::money_exact(overview.transferred))),
        ("balance", Some(text::money_exact(overview.balance))),
        (
            "min_withdrawal",
            overview
                .smallest_withdrawal()
                .filter(|_| payouts)
                .map(text::money),
        ),
        ("bot_link", invite.bot.clone()),
        ("site_link", invite.site.clone()),
    ];
    let vars: Vec<(&str, Option<ui::Value<'_>>)> = values
        .iter()
        .map(|(name, value)| (*name, value.as_deref().map(Text)))
        .collect();
    c.content.lines("ref.screen", &vars)
}

fn unpaid(withdrawal: &Withdrawal) -> bool {
    matches!(
        withdrawal.status,
        WithdrawalStatus::Pending | WithdrawalStatus::Holding
    )
}

fn share_url(c: &BotContent, link: &str, brand: &str) -> String {
    let url = format!("https://t.me/share/url?url={}", text::url_encode(link));
    let note = strip_tags(&ui::text(c, "ref.share_text", &[("brand", Text(brand))]));
    match note.trim() {
        "" => url,
        note => format!("{url}&text={}", text::url_encode(note)),
    }
}

fn withdrawal_label(c: &BotContent, overview: &ReferralOverview) -> Option<Button> {
    let least = overview
        .smallest_withdrawal()
        .unwrap_or_else(|| Money::new(0, overview.balance.currency));
    ui::button(
        c,
        "ref.btn.withdraw",
        &[("min_withdrawal", Text(&text::money_exact(least)))],
        "ref:w",
    )
}

async fn referral_screen(turn: &mut Turn<'_>, client: &Client) -> Result<Screen, BotError> {
    let content = turn.content();
    let c = &*content;
    let ctx = turn.services().module_context();
    let overview = referral::overview(&ctx, client.id).await?;
    let invite = invite(turn, &overview);
    let percents = overview.gift.is_none();
    let own = percents && !c.content.template("ref.screen").trim().is_empty();
    let mut lines = if own {
        let details = referral::details(&ctx, client.id).await?;
        let mut lines = Lines::new();
        lines.add(own_referral(c, &overview, &details, &invite));
        lines
    } else {
        standard_referral(c, &overview, invite.bot.as_deref())
    };
    let pending: Vec<_> = overview.withdrawals.iter().filter(|w| unpaid(w)).collect();
    let mut present: Vec<(&str, Button)> = Vec::new();
    let mut add = |key, button: Option<Button>| present.extend(button.map(|button| (key, button)));
    if !pending.is_empty() {
        lines.blank();
        for withdrawal in &pending {
            let id = withdrawal.id.to_string();
            let status = withdrawal.status.title().to_lowercase();
            lines.add(ui::text(
                c,
                "ref.withdrawal",
                &[
                    ("id", Text(&id)),
                    ("amount", Text(&text::money_exact(withdrawal.amount))),
                    ("status", Text(&status)),
                ],
            ));
            if let Some(target) = payout_target(c, withdrawal) {
                lines.add(target);
            }
            if withdrawal.status == WithdrawalStatus::Pending {
                add(
                    "ref.btn.cancel_withdrawal",
                    ui::button(
                        c,
                        "ref.btn.cancel_withdrawal",
                        &[("id", Text(&id))],
                        format!("ref:c:{}", withdrawal.id),
                    ),
                );
            }
        }
    }
    let money = overview.balance.minor > 0;
    if money {
        add(
            "ref.btn.transfer",
            ui::button(c, "ref.btn.transfer", &[], "ref:t"),
        );
    }
    if overview.withdrawals_enabled && (money || (percents && c.content.withdraw_always())) {
        add("ref.btn.withdraw", withdrawal_label(c, &overview));
    }
    if let Some(link) = &invite.bot {
        let brand = turn.services().settings().brand_name.clone();
        add(
            "ref.btn.share",
            ui::link(c, "ref.btn.share", &[], share_url(c, link, &brand)),
        );
    }
    add("ref.btn.buy", ui::button(c, "ref.btn.buy", &[], "buy"));
    add("common.btn.menu", ui::menu(c));
    present.extend(ui::links(c, LayoutScreen::Referral));
    Ok(Screen::new(lines.text())
        .keyboard(Keyboard::new().rows(stack(&c.content.layout(LayoutScreen::Referral), present)))
        .section(Section::Referral)
        .in_app())
}

pub async fn referral_action(
    turn: &mut Turn<'_>,
    client: &Client,
    rest: &str,
) -> Result<Screen, BotError> {
    if !turn.services().modules().is_enabled(ModuleId::Referral) {
        return main_menu(turn.ctx, client).await;
    }
    let content = turn.content();
    let c = &*content;
    let (action, arg) = rest.split_once(':').unwrap_or((rest, ""));
    match action {
        "w" => {
            let ctx = turn.services().module_context();
            let methods = referral::payout_options(&ctx).await?;
            if methods.is_empty() {
                return referral_screen(turn, client).await;
            }
            if c.content.withdraw_always() {
                let balance = referral::overview(&ctx, client.id).await?.balance;
                let least = referral::smallest(&methods);
                if balance.minor <= 0 || least.is_some_and(|min| balance.minor < min.minor) {
                    return Ok(not_enough(turn, balance, least));
                }
            }
            let mut keyboard = Keyboard::new();
            for method in &methods {
                keyboard = keyboard.row(vec![Button::callback(
                    method.title.as_str(),
                    format!("ref:m:{}", method.id),
                )]);
            }
            Ok(Screen::new(ui::text(c, "ref.how", &[]))
                .keyboard(keyboard.push(ui::cancel(c, format!("x:{}", referral::BOT_ENTRY))))
                .section(Section::Referral))
        }
        "m" => {
            let ctx = turn.services().module_context();
            let Some(method) = payout_option(&ctx, arg).await? else {
                return referral_screen(turn, client).await;
            };
            turn.session.withdrawal = Some(WithdrawalDraft {
                method: Some(method.id.clone()),
                ..WithdrawalDraft::default()
            });
            turn.session.wait_for(Awaiting::WithdrawalAmount);
            let overview = referral::overview(&ctx, client.id).await?;
            let minimum = method
                .min
                .map(|m| ui::text(c, "ref.minimum", &[("amount", Text(&text::money_exact(m)))]))
                .unwrap_or_default();
            Ok(Screen::new(ui::text(
                c,
                "ref.amount",
                &[
                    ("amount", Text(&text::money_exact(overview.balance))),
                    ("minimum", Html(&minimum)),
                ],
            ))
            .keyboard(Keyboard::new().push(ui::cancel(c, format!("x:{}", referral::BOT_ENTRY))))
            .section(Section::Referral))
        }
        "c" => {
            let Some(id) = id_arg(arg) else {
                return referral_screen(turn, client).await;
            };
            let ctx = turn.services().module_context();
            match referral::cancel_withdrawal(&ctx, client.id, id).await {
                Ok(withdrawal) => Ok(Screen::new(ui::text(
                    c,
                    "ref.cancelled",
                    &[
                        ("id", Text(&withdrawal.id.to_string())),
                        ("amount", Text(&text::money_exact(withdrawal.amount))),
                    ],
                ))
                .keyboard(back_to_referral(turn, "common.btn.back"))
                .section(Section::Referral)),
                Err(err) => Ok(Screen::notice(referral_error(err))),
            }
        }
        "t" => transfer_prompt(turn, client).await,
        "ta" => match Uuid::try_parse(arg) {
            Ok(request_id) => make_transfer(turn, client, None, request_id).await,
            Err(_) => referral_screen(turn, client).await,
        },
        _ => referral_screen(turn, client).await,
    }
}

fn not_enough(turn: &Turn<'_>, balance: Money, least: Option<Money>) -> Screen {
    let content = turn.content();
    let least = least.map(text::money);
    let shown = content.content.lines(
        "ref.low",
        &[
            ("balance", Some(Text(&text::money_exact(balance)))),
            ("min_withdrawal", least.as_deref().map(Text)),
        ],
    );
    Screen::new(shown)
        .keyboard(back_to_referral(turn, "common.btn.back"))
        .section(Section::Referral)
}

async fn transfer_prompt(turn: &mut Turn<'_>, client: &Client) -> Result<Screen, BotError> {
    let ctx = turn.services().module_context();
    let overview = referral::overview(&ctx, client.id).await?;
    if overview.balance.minor <= 0 {
        return Ok(
            Screen::notice(ReferralRejection::NothingToTransfer.message())
                .section(Section::Referral),
        );
    }
    let key = Uuid::new_v4().simple().to_string();
    turn.session.transfer = Some(key.clone());
    turn.session.wait_for(Awaiting::TransferAmount);
    let content = turn.content();
    let c = &*content;
    let amount = text::money_exact(overview.balance);
    Ok(Screen::new(ui::text(
        c,
        "ref.transfer_amount",
        &[("amount", Text(&amount))],
    ))
    .keyboard(
        Keyboard::new()
            .push(ui::button(
                c,
                "ref.btn.transfer_all",
                &[("amount", Text(&amount))],
                format!("ref:ta:{key}"),
            ))
            .push(ui::cancel(c, format!("x:{}", referral::BOT_ENTRY))),
    )
    .section(Section::Referral))
}

fn typed_amount(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('$')
        .trim_end_matches(['$', '₽'])
        .replace(',', ".")
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{a0}')
        .collect()
}

pub async fn transfer_amount(
    turn: &mut Turn<'_>,
    client: &Client,
    raw: &str,
) -> Result<Screen, BotError> {
    let request_id = turn
        .session
        .transfer
        .take()
        .and_then(|key| Uuid::try_parse(&key).ok())
        .unwrap_or_else(Uuid::new_v4);
    make_transfer(turn, client, Some(typed_amount(raw)), request_id).await
}

async fn make_transfer(
    turn: &mut Turn<'_>,
    client: &Client,
    amount: Option<String>,
    request_id: Uuid,
) -> Result<Screen, BotError> {
    let ctx = turn.services().module_context();
    let done =
        referral::transfer_to_balance(&ctx, client.id, &TransferRequest { amount, request_id })
            .await;
    turn.session.transfer = None;
    let content = turn.content();
    let c = &*content;
    match done {
        Ok(done) => Ok(Screen::new(ui::text(
            c,
            "ref.transfer_done",
            &[
                ("amount", Text(&text::money_exact(done.transfer.amount))),
                ("balance", Text(&text::money_exact(done.balance))),
            ],
        ))
        .keyboard(back_to_referral(turn, "common.btn.back").push(ui::menu(c)))
        .section(Section::Referral)),
        Err(err) => Ok(Screen::new(referral_error(err))
            .keyboard(
                Keyboard::new()
                    .push(ui::button(c, "ref.btn.retry", &[], "ref:t"))
                    .push(ui::menu(c)),
            )
            .section(Section::Referral)),
    }
}

fn referral_error(err: ReferralError) -> String {
    match err {
        ReferralError::Rejected(rejection) => rejection.message(),
        ReferralError::Module(err) => module_error(err),
    }
}

async fn payout_option(
    ctx: &sn_modules::ModuleContext,
    id: &str,
) -> Result<Option<PayoutOption>, BotError> {
    Ok(referral::payout_options(ctx)
        .await?
        .into_iter()
        .find(|m| m.id == id))
}

fn withdrawal_retry(turn: &Turn<'_>, text: String) -> Screen {
    let content = turn.services().bot_content();
    let c = &*content;
    Screen::new(text)
        .keyboard(
            Keyboard::new()
                .push(ui::button(c, "ref.btn.retry", &[], "ref:w"))
                .push(ui::menu(c)),
        )
        .section(Section::Referral)
}

pub async fn withdrawal_amount(
    turn: &mut Turn<'_>,
    client: &Client,
    raw: &str,
) -> Result<Screen, BotError> {
    let Some(id) = turn
        .session
        .withdrawal
        .as_ref()
        .and_then(|w| w.method.clone())
    else {
        return referral_screen(turn, client).await;
    };
    let ctx = turn.services().module_context();
    let Some(method) = payout_option(&ctx, &id).await? else {
        turn.session.withdrawal = None;
        return Ok(withdrawal_retry(
            turn,
            ReferralRejection::MethodUnavailable.message(),
        ));
    };
    let amount = typed_amount(raw);
    turn.session.withdrawal = Some(WithdrawalDraft {
        method: Some(method.id.clone()),
        amount: Some(amount),
        ..WithdrawalDraft::default()
    });
    if method.recipient {
        return Ok(ask_bank(turn, None));
    }
    Ok(ask_details(turn, &method))
}

fn ask_details(turn: &mut Turn<'_>, method: &PayoutOption) -> Screen {
    turn.session.wait_for(Awaiting::WithdrawalDetails);
    let shown = ui::text(
        &turn.content(),
        "ref.details",
        &[("hint", Text(&method.hint))],
    );
    withdrawal_question(turn, shown)
}

fn ask_bank(turn: &mut Turn<'_>, refused: Option<ReferralRejection>) -> Screen {
    turn.session.wait_for(Awaiting::WithdrawalBank);
    let shown = ui::text(&turn.content(), "ref.bank", &[]);
    withdrawal_question(turn, refused_first(refused, shown))
}

fn ask_recipient(turn: &mut Turn<'_>, refused: Option<ReferralRejection>) -> Screen {
    turn.session.wait_for(Awaiting::WithdrawalRecipient);
    let shown = ui::text(&turn.content(), "ref.recipient", &[]);
    withdrawal_question(turn, refused_first(refused, shown))
}

fn refused_first(refused: Option<ReferralRejection>, shown: String) -> String {
    match refused {
        Some(refused) => format!("{}.\n\n{shown}", refused.message()),
        None => shown,
    }
}

fn withdrawal_question(turn: &Turn<'_>, shown: String) -> Screen {
    Screen::new(shown)
        .keyboard(back_to_referral(turn, "common.btn.cancel"))
        .section(Section::Referral)
}

fn payout_target(c: &BotContent, withdrawal: &Withdrawal) -> Option<String> {
    Some(ui::text(
        c,
        "ref.payout_to",
        &[
            ("bank", Text(withdrawal.bank.as_deref()?)),
            ("recipient", Text(withdrawal.recipient.as_deref()?)),
            ("card", Text(withdrawal.card_tail()?)),
        ],
    ))
}

pub async fn withdrawal_bank(
    turn: &mut Turn<'_>,
    client: &Client,
    raw: &str,
) -> Result<Screen, BotError> {
    let Some(draft) = turn.session.withdrawal.as_mut() else {
        return referral_screen(turn, client).await;
    };
    let Some(bank) = referral::clean_bank(raw) else {
        return Ok(ask_bank(turn, Some(ReferralRejection::NeedBank)));
    };
    draft.bank = Some(bank);
    Ok(ask_recipient(turn, None))
}

pub async fn withdrawal_recipient(
    turn: &mut Turn<'_>,
    client: &Client,
    raw: &str,
) -> Result<Screen, BotError> {
    let Some(draft) = turn.session.withdrawal.as_mut() else {
        return referral_screen(turn, client).await;
    };
    let Some(recipient) = referral::clean_recipient(raw) else {
        return Ok(ask_recipient(turn, Some(ReferralRejection::NeedRecipient)));
    };
    draft.recipient = Some(recipient);
    let id = draft.method.clone().unwrap_or_default();
    let ctx = turn.services().module_context();
    let Some(method) = payout_option(&ctx, &id).await? else {
        turn.session.withdrawal = None;
        return Ok(withdrawal_retry(
            turn,
            ReferralRejection::MethodUnavailable.message(),
        ));
    };
    Ok(ask_details(turn, &method))
}

pub async fn withdrawal_details(
    turn: &mut Turn<'_>,
    client: &Client,
    raw: &str,
) -> Result<Screen, BotError> {
    let Some(WithdrawalDraft {
        method: Some(method),
        amount: Some(amount),
        bank,
        recipient,
    }) = turn.session.withdrawal.take()
    else {
        return referral_screen(turn, client).await;
    };
    let content = turn.content();
    let c = &*content;
    let ctx = turn.services().module_context();
    match referral::request_withdrawal(
        &ctx,
        client.id,
        &WithdrawalRequest {
            amount,
            method,
            details: raw.to_string(),
            bank,
            recipient,
        },
    )
    .await
    {
        Ok(withdrawal) => Ok(Screen::new({
            let accepted = ui::text(
                c,
                "ref.requested",
                &[
                    ("id", Text(&withdrawal.id.to_string())),
                    ("amount", Text(&text::money_exact(withdrawal.amount))),
                ],
            );
            match payout_target(c, &withdrawal) {
                Some(target) => format!("{accepted}\n{target}"),
                None => accepted,
            }
        })
        .keyboard(back_to_referral(turn, "common.btn.back"))
        .section(Section::Referral)),
        Err(err) => Ok(withdrawal_retry(turn, referral_error(err))),
    }
}

async fn options_start(turn: &mut Turn<'_>, client: &Client) -> Result<Screen, BotError> {
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let subscriptions: Vec<_> = live(services.subscriptions().list_for_client(client.id).await?)
        .into_iter()
        .filter(|s| s.remna.is_some())
        .collect();
    match subscriptions.as_slice() {
        [] => Ok(Screen::notice(ui::text(c, "opt.no_subscription", &[])).section(Section::Options)),
        [only] => options_menu(turn, client, only.id).await,
        many => {
            let keyboard = crate::sub_list::picker(&services, c, many, "opt", None).await;
            Ok(Screen::new(ui::text(c, "opt.which_sub", &[]))
                .keyboard(keyboard.push(ui::menu(c)))
                .section(Section::Options))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Addon {
    Devices(u32),
    Traffic(u32),
}

impl Addon {
    fn parse(kind: &str, arg: &str) -> Option<Addon> {
        let value = arg.parse::<u32>().ok().filter(|v| *v > 0)?;
        match kind {
            "d" => Some(Addon::Devices(value)),
            "t" => Some(Addon::Traffic(value)),
            _ => None,
        }
    }

    fn code(self) -> String {
        match self {
            Addon::Devices(count) => format!("d:{count}"),
            Addon::Traffic(gb) => format!("t:{gb}"),
        }
    }

    fn item(self, subscription_id: SubscriptionId) -> ItemRequest {
        let (kind, payload) = match self {
            Addon::Devices(count) => (
                ITEM_DEVICES,
                DevicesRequest {
                    subscription_id,
                    count,
                }
                .payload(),
            ),
            Addon::Traffic(gb) => (
                ITEM_TRAFFIC,
                TrafficRequest {
                    subscription_id,
                    gb,
                }
                .payload(),
            ),
        };
        ItemRequest {
            module: ModuleId::Options,
            kind: kind.into(),
            payload,
            subscription_id: Some(subscription_id),
            promo_code: None,
        }
    }

    fn what(
        self,
        c: &sn_services::bot_content::BotContent,
        details: &crate::payment::Details,
    ) -> String {
        match self {
            Addon::Devices(count) => details.render(
                c,
                "pay.what_devices",
                &[("count", Text(&count.to_string()))],
            ),
            Addon::Traffic(gb) => {
                details.render(c, "pay.what_traffic", &[("gb", Text(&gb.to_string()))])
            }
        }
    }
}

async fn addons(
    turn: &Turn<'_>,
    client: &Client,
    subscription_id: SubscriptionId,
) -> Result<Result<AddonsOffer, String>, BotError> {
    let services = turn.services();
    let mut conn = services.store().conn().await?;
    let result = options::addons_offer(
        &mut conn,
        client.id,
        subscription_id,
        services.settings().currency,
        services.now(),
    )
    .await;
    let result = match result {
        Ok(mut view) => {
            let ctx = services.module_context();
            options::removal(&ctx, &mut conn, client.id, subscription_id, services.now())
                .await
                .map(|removal| {
                    view.removal = removal;
                    view
                })
        }
        Err(err) => Err(err),
    };
    Ok(match result {
        Ok(view) => Ok(view),
        Err(OptionsError::Rejected(rejection)) => Err(rejection.message()),
        Err(OptionsError::Module(err)) => Err(module_error(err)),
    })
}

async fn options_menu(
    turn: &mut Turn<'_>,
    client: &Client,
    subscription_id: SubscriptionId,
) -> Result<Screen, BotError> {
    let view = match addons(turn, client, subscription_id).await? {
        Ok(view) => view,
        Err(message) => return Ok(Screen::notice(message).section(Section::Options)),
    };
    let content = turn.content();
    let c = &*content;
    let removal = view.removal;
    match (view.devices.offer, view.traffic.offer) {
        (Some(devices), None) => Ok(devices_screen(c, &devices, removal, false)),
        (None, Some(traffic)) => Ok(traffic_screen(turn, &traffic, false)),
        (Some(devices), Some(_)) => {
            let offset = turn.services().settings().remna_offset();
            let date = text::date(devices.expire_at, offset);
            let mut keyboard = Keyboard::new();
            for (key, code) in [("opt.btn.devices", "d"), ("opt.btn.traffic", "t")] {
                keyboard = keyboard.push(ui::button(
                    c,
                    key,
                    &[],
                    format!("opt:{subscription_id}:{code}"),
                ));
            }
            Ok(
                Screen::new(ui::text(c, "opt.menu", &[("date", Text(&date))]))
                    .keyboard(keyboard.push(ui::menu(c)))
                    .section(Section::Options),
            )
        }
        (None, None) => {
            let message = view
                .devices
                .unavailable
                .or(view.traffic.unavailable)
                .map(|u| u.message)
                .unwrap_or_else(|| ui::text(c, "opt.no_subscription", &[]));
            Ok(Screen::notice(message)
                .keyboard(Keyboard::new().push(remove_button(c, subscription_id, removal)))
                .section(Section::Options))
        }
    }
}

fn remove_button(
    c: &BotContent,
    subscription_id: SubscriptionId,
    removal: Option<DevicesRemoval>,
) -> Option<Button> {
    removal?;
    ui::button(c, "opt.btn.remove", &[], format!("opt:{subscription_id}:r"))
}

fn limit_text(
    c: &BotContent,
    (now, later): (&str, &str),
    limit: u32,
    held: Option<HeldLimit>,
    offset: FixedOffset,
) -> String {
    let count = text::devices(limit);
    match held {
        Some(held) => ui::text(
            c,
            later,
            &[
                ("date", Text(&text::date(held.until, offset))),
                ("count", Text(&count)),
                ("later", Text(&text::devices(held.limit_later))),
            ],
        ),
        None => ui::text(c, now, &[("count", Text(&count))]),
    }
}

async fn remove_device(
    turn: &mut Turn<'_>,
    client: &Client,
    subscription_id: SubscriptionId,
    extra_now: Option<u32>,
) -> Result<Screen, BotError> {
    let content = turn.content();
    let c = &*content;
    let offset = turn.services().settings().remna_offset();
    let back = || Keyboard::new().pair(ui::back(c, format!("opt:{subscription_id}")), ui::menu(c));
    if let Some(extra_now) = extra_now {
        let ctx = turn.services().module_context();
        let done = options::remove_device(&ctx, client.id, subscription_id, extra_now).await;
        let message = match done {
            Ok(left) => limit_text(
                c,
                ("opt.removed", "opt.removed_held"),
                left.limit,
                left.held,
                offset,
            ),
            Err(OptionsError::Rejected(rejection)) => {
                return Ok(Screen::notice(rejection.message())
                    .keyboard(back())
                    .section(Section::Options));
            }
            Err(OptionsError::Module(err)) => {
                return Ok(Screen::notice(module_error(err))
                    .keyboard(back())
                    .section(Section::Options));
            }
        };
        return Ok(Screen::new(message)
            .keyboard(back())
            .section(Section::Options));
    }
    let Some(removal) = addons(turn, client, subscription_id)
        .await?
        .ok()
        .and_then(|view| view.removal)
    else {
        return options_menu(turn, client, subscription_id).await;
    };
    Ok(Screen::new(limit_text(
        c,
        ("opt.remove", "opt.remove_held"),
        removal.limit_after,
        removal.held,
        offset,
    ))
    .keyboard(
        Keyboard::new()
            .push(ui::button(
                c,
                "opt.btn.remove_yes",
                &[],
                format!("opt:{subscription_id}:r:{}", removal.extra_now),
            ))
            .pair(ui::back(c, format!("opt:{subscription_id}")), ui::menu(c)),
    )
    .section(Section::Options))
}

fn devices_screen(
    c: &sn_services::bot_content::BotContent,
    offer: &DevicesOffer,
    removal: Option<DevicesRemoval>,
    both: bool,
) -> Screen {
    let sub = offer.subscription_id;
    let back = both.then(|| format!("opt:{sub}"));
    if offer.can_add == 0 {
        return Screen::new(ui::text(c, "opt.max", &[]))
            .keyboard(
                Keyboard::new()
                    .push(remove_button(c, sub, removal))
                    .pair(back.and_then(|target| ui::back(c, target)), ui::menu(c)),
            )
            .section(Section::Options);
    }
    let stars = offer
        .per_device_stars
        .map(|s| ui::text(c, "opt.stars", &[("stars", Text(&text::stars(s)))]))
        .unwrap_or_default();
    let mut message = ui::text(
        c,
        "opt.offer",
        &[
            ("included", Text(&offer.included.to_string())),
            ("extra", Text(&offer.extra_now.to_string())),
            ("can_add", Text(&offer.can_add.to_string())),
            ("days", Text(&text::days(offer.days))),
            ("price", Text(&text::money(offer.per_device))),
            ("stars", Html(&stars)),
        ],
    );
    if !offer.discounts.is_empty() {
        message.push('\n');
        message.push_str(&ui::text(
            c,
            "opt.discounts",
            &[("steps", Text(&crate::buy::discount_steps(&offer.discounts)))],
        ));
    }
    let buttons: Vec<_> = (1..=offer.can_add)
        .filter_map(|n| {
            ui::button(
                c,
                "opt.btn.count",
                &[("count", Text(&n.to_string()))],
                format!("opt:{sub}:d:{n}"),
            )
        })
        .collect();
    let keyboard = Keyboard::new()
        .grid(buttons, 4)
        .push(remove_button(c, sub, removal));
    let keyboard = match back {
        Some(target) => keyboard.pair(ui::back(c, target), ui::menu(c)),
        None => keyboard.push(ui::menu(c)),
    };
    Screen::new(message)
        .keyboard(keyboard)
        .section(Section::Options)
}

fn leftover_key(reset: TrafficReset, leftover: TrafficLeftover) -> &'static str {
    match (leftover, reset.periodic()) {
        (TrafficLeftover::Burn, true) => "opt.traffic_burn_reset",
        (TrafficLeftover::Burn, false) => "opt.traffic_burn_payment",
        (TrafficLeftover::Carry, true) => "opt.traffic_carry_reset",
        (TrafficLeftover::Carry, false) => "opt.traffic_carry_payment",
    }
}

fn traffic_screen(turn: &Turn<'_>, offer: &TrafficOffer, both: bool) -> Screen {
    let content = turn.content();
    let c = &*content;
    let sub = offer.subscription_id;
    let note = ui::text(c, leftover_key(offer.reset, offer.leftover), &[]);
    let services = turn.services();
    let offset = services.settings().remna_offset();
    let quotas = offer
        .quotas
        .iter()
        .map(|quota| {
            crate::account::quota_line(
                c,
                quota,
                ("sub.quota", "sub.quota_cut"),
                services.now(),
                offset,
                &[],
            )
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let message = match offer.quotas.len() {
        0 => ui::text(
            c,
            "opt.traffic",
            &[
                ("used", Text(&text::traffic(offer.used_bytes.unwrap_or(0)))),
                (
                    "limit",
                    Text(&text::traffic(offer.limit_bytes.unwrap_or(0))),
                ),
                ("note", Html(&note)),
            ],
        ),
        _ if offer.quotas.iter().all(|quota| quota.carry) => {
            ui::text(c, "opt.traffic_quota_kept", &[("quotas", Html(&quotas))])
        }
        1 => ui::text(c, "opt.traffic_quota", &[("quotas", Html(&quotas))]),
        _ => ui::text(c, "opt.traffic_quotas", &[("quotas", Html(&quotas))]),
    };
    let mut keyboard = Keyboard::new();
    for pack in &offer.packs {
        keyboard = keyboard.push(ui::button(
            c,
            "opt.btn.pack",
            &[
                ("gb", Text(&pack.gb.to_string())),
                ("price", Text(&text::money(pack.price))),
            ],
            format!("opt:{sub}:t:{}", pack.gb),
        ));
    }
    let keyboard = if both {
        keyboard.pair(ui::back(c, format!("opt:{sub}")), ui::menu(c))
    } else {
        keyboard.push(ui::menu(c))
    };
    Screen::new(message)
        .keyboard(keyboard)
        .section(Section::Options)
}

async fn addon_summary(
    turn: &mut Turn<'_>,
    client: &Client,
    subscription_id: SubscriptionId,
    addon: Addon,
) -> Result<Screen, BotError> {
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let view = match services
        .checkout()
        .asks_phone()
        .quote_item_in(
            client.id,
            &addon.item(subscription_id),
            Some(ClientChannel::Bot),
        )
        .await
    {
        Ok(view) => view,
        Err(err) => return Ok(Screen::notice(text::user_error(&err)).section(Section::Options)),
    };
    let quote = &view.quote;
    let stars = quote
        .stars
        .map(|s| ui::text(c, "opt.stars", &[("stars", Text(&text::stars(s.total)))]))
        .unwrap_or_default();
    let label = quote
        .lines
        .iter()
        .enumerate()
        .filter(|(index, line)| {
            *index == 0 || matches!(line.kind, QuoteLineKind::DeviceDiscount { .. })
        })
        .map(|(_, line)| line.shown_label())
        .collect::<Vec<_>>()
        .join(" · ");
    let mut lines = Lines::new();
    lines.add(ui::text(
        c,
        "opt.quote",
        &[
            ("label", Text(&label)),
            ("total", Text(&text::money_exact(quote.total))),
            ("stars", Html(&stars)),
        ],
    ));
    let code = addon.code();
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
                        "op:{subscription_id}:{code}:{}",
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
    let back = match addon {
        Addon::Devices(_) => format!("opt:{subscription_id}:d"),
        Addon::Traffic(_) => format!("opt:{subscription_id}:t"),
    };
    Ok(Screen::new(lines.text())
        .keyboard(keyboard.pair(ui::back(c, back), ui::menu(c)))
        .section(Section::Options))
}

pub async fn options_action(
    turn: &mut Turn<'_>,
    client: &Client,
    rest: &str,
) -> Result<Screen, BotError> {
    if !turn.services().modules().is_enabled(ModuleId::Options) {
        return main_menu(turn.ctx, client).await;
    }
    let mut parts = rest.splitn(3, ':');
    let Some(sub) = parts.next().and_then(id_arg).map(SubscriptionId) else {
        return options_start(turn, client).await;
    };
    let kind = parts.next().unwrap_or("");
    let arg = parts.next().unwrap_or("");
    if let Some(addon) = Addon::parse(kind, arg) {
        return addon_summary(turn, client, sub, addon).await;
    }
    if kind == "r" {
        return remove_device(turn, client, sub, arg.parse().ok()).await;
    }
    if kind.is_empty() {
        return options_menu(turn, client, sub).await;
    }
    let view = match addons(turn, client, sub).await? {
        Ok(view) => view,
        Err(message) => return Ok(Screen::notice(message).section(Section::Options)),
    };
    let both = view.devices.offer.is_some() && view.traffic.offer.is_some();
    let content = turn.content();
    match kind {
        "d" => Ok(match &view.devices.offer {
            Some(offer) => devices_screen(&content, offer, view.removal, both),
            None => unavailable_screen(view.devices.unavailable.map(|u| u.message)),
        }),
        "t" => Ok(match &view.traffic.offer {
            Some(offer) => traffic_screen(turn, offer, both),
            None => unavailable_screen(view.traffic.unavailable.map(|u| u.message)),
        }),
        _ => options_menu(turn, client, sub).await,
    }
}

fn unavailable_screen(message: Option<String>) -> Screen {
    Screen::notice(message.unwrap_or_default()).section(Section::Options)
}

pub async fn options_pay(
    turn: &mut Turn<'_>,
    client: &Client,
    rest: &str,
) -> Result<Screen, BotError> {
    let mut parts = rest.splitn(4, ':');
    let sub = parts.next().and_then(id_arg).map(SubscriptionId);
    let addon = match (parts.next(), parts.next()) {
        (Some(kind), Some(arg)) => Addon::parse(kind, arg),
        _ => None,
    };
    let target = parts.next().unwrap_or("");
    let (provider, method) = crate::buy::split_target(target);
    let (Some(sub), Some(addon)) = (sub, addon) else {
        return options_start(turn, client).await;
    };
    if provider.is_empty() {
        return addon_summary(turn, client, sub, addon).await;
    }
    let back = crate::buy::back_from(turn, target);
    if let Some(screen) = crate::buy::receipt_gate(turn, client, provider, method, &back).await? {
        return Ok(screen);
    }
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let result = services
        .checkout()
        .no_receipt(turn.no_receipt)
        .payer_phone(turn.payer_phone.clone())
        .start_item_with_amount(
            client.id,
            &ItemCheckoutRequest {
                item: addon.item(sub),
                provider: provider.to_string(),
                method: method.map(str::to_string),
                channel: Channel::Bot,
                return_url: None,
            },
        )
        .await;
    match result {
        Ok((result, amount)) => {
            let mut details = crate::payment::Details::new(amount);
            match addon {
                Addon::Devices(n) => details.devices = Some(n),
                Addon::Traffic(gb) => {
                    details.traffic = Some(text::traffic(u64::from(gb) * sn_domain::traffic::GIB))
                }
            }
            let what = addon.what(&content, &details);
            if let CheckoutResult::Redirect { payment_id, .. } = &result
                && provider == providers::GRAM
                && crate::buy::send_gram_widget(turn, *payment_id, &what).await?
            {
                return Ok(Screen::new(details.render(
                    &content,
                    "pay.gram_ready",
                    &[("what", Html(&what))],
                ))
                .keyboard(Keyboard::new().push(ui::menu(&content)))
                .section(Section::Payment));
            }
            Ok(details.screen(&content, &result, &what))
        }
        Err(err) => Ok(Screen::notice(text::user_error(&err))),
    }
}
