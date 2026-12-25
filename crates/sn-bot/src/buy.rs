use crate::BotError;
use crate::extras::{self, DaysFrom};
use crate::gram_wallet;
use crate::handler::{Screen, Turn, id_arg, live, subscription_names, tariff_name};
use crate::payment::Details;
use crate::session::{Awaiting, Cart};
use crate::telegram::{Button, Keyboard};
use crate::text;
use crate::ui::{self, Html, Lines, Text};
use chrono::{DateTime, Utc};
use sn_domain::access::ClientChannel;
use sn_domain::bot_content::{
    Section, TEXT_MAX, Value, clip_markup, escape, fill_html, sanitize_markup, visible_len,
};
use sn_domain::client::mask_email;
use sn_domain::client::{Client, Locale};
use sn_domain::device_price;
use sn_domain::devices::{CurrentDevices, DeviceChoice};
use sn_domain::ids::{CategoryId, PeriodId, SubscriptionId, TariffId};
use sn_domain::lang;
use sn_domain::module::ModuleId;
use sn_domain::money::Money;
use sn_domain::payment::{RECURRING_METHOD, providers};
use sn_domain::plan::PlanKind;
use sn_domain::subscription::{Subscription, SubscriptionKind};
use sn_domain::tariff::{DeviceDiscount, ExtraDevices, OfferPromotion, PeriodOffer, Tariff};
use sn_modules::catalog::promo::{self, PromoError, PromoKind, Purpose};
use sn_payments::{PayerPhone, Unavailable};
use sn_services::bot_content::BotContent;
use sn_services::checkout::{
    CartRequest, CategoryFull, Channel, CheckoutRequest, CheckoutResult, CurrentSubscription,
    ReceiptStep, TariffOffer,
};
use sn_services::clients::RECEIPT_EMAIL_INVALID;
use sn_services::hidden_tariffs;
use sn_services::purchase_steps::PurchaseStep;
use sn_services::renewal_plans::{self, OTHER_TARIFF, same_plan, sellable};
use sn_services::renewal_rules::{TOO_SOON, moment};
use sn_services::tariffs::CategoryMenu;
use sn_services::{Actor, ServiceError, Services};
use sn_store::{Db, StoreError};
use uuid::Uuid;

const ALL_TARIFFS: &str = "all:";
const RENEW_LIST: &str = "renew";
pub const RENEW: &str = "buy:renew";
pub(crate) const RECEIPT_NO: &str = "rcn";
pub(crate) const RECEIPT_YES: &str = "rcy";

fn mark(turn: &Turn<'_>, client: &Client, step: PurchaseStep, tariff: Option<TariffId>) {
    turn.services()
        .mark_purchase(client.id, ClientChannel::Bot, step, tariff);
}

fn back_target(cart: &Cart) -> String {
    match cart.subscription_id {
        Some(id) => format!("buy:{ALL_TARIFFS}{id}"),
        None => "buy:new".into(),
    }
}

fn ruled(services: &Services) -> bool {
    !services.settings().renewal_rule().is_any()
}

fn first_step(c: &BotContent, balance_enabled: bool) -> Screen {
    let balance = balance_enabled
        .then(|| ui::button(c, "buy.btn.balance", &[], "bal:buy"))
        .flatten();
    let keyboard = Keyboard::new()
        .push(ui::button(c, "buy.btn.renew", &[], RENEW))
        .push(ui::button(c, "buy.btn.new", &[], "buy:new"))
        .push(balance)
        .push(ui::menu(c));
    Screen::new(ui::text(c, "buy.ask", &[]))
        .keyboard(keyboard)
        .section(Section::Buy)
}

async fn renewal_list(
    services: &Services,
    c: &BotContent,
    subscriptions: &[Subscription],
    multi: bool,
    asked: bool,
) -> Screen {
    let mut keyboard = crate::sub_list::renewal(services, c, subscriptions, "buy").await;
    if multi && !asked {
        keyboard = keyboard.push(ui::button(c, "buy.btn.new", &[], "buy:new"));
    }
    let back = asked.then(|| ui::back(c, "buy")).flatten();
    Screen::new(ui::text(c, "buy.which", &[]))
        .keyboard(keyboard.pair(back, ui::menu(c)))
        .section(Section::Buy)
}

enum Choice<'a> {
    Ready(Option<SubscriptionId>),
    Ask(&'a [Subscription]),
}

fn choice(subscriptions: &[Subscription], multi: bool) -> Choice<'_> {
    match subscriptions {
        [] => Choice::Ready(None),
        [only] if !multi => Choice::Ready(Some(only.id)),
        many => Choice::Ask(many),
    }
}

fn asks_first(services: &Services) -> bool {
    services.settings().multi_subscriptions && services.bot_content().content.buy_ask()
}

async fn single_back(
    services: &Services,
    client: &Client,
    target: Option<SubscriptionId>,
) -> Result<Option<String>, BotError> {
    let subscriptions = live(services.subscriptions().list_for_client(client.id).await?);
    let multi = services.settings().multi_subscriptions;
    Ok(match choice(&subscriptions, multi) {
        Choice::Ask([_, _, ..]) if target.is_some() && asks_first(services) => Some(RENEW.into()),
        Choice::Ask(_) => Some("buy".into()),
        Choice::Ready(_) => None,
    })
}

async fn list_back(
    services: &Services,
    client: &Client,
    cart: &Cart,
    single_tariff: bool,
) -> Result<Option<String>, BotError> {
    if let Some(id) = cart.menu_category {
        Ok(Some(format!("bc:{id}")))
    } else if cart.category_renew && ruled(services) {
        Ok(Some("buy:new".into()))
    } else if single_tariff {
        single_back(services, client, cart.subscription_id).await
    } else {
        Ok(Some(back_target(cart)))
    }
}

struct Renewal {
    subscription: Subscription,
    name: String,
    grace_after: Option<DateTime<Utc>>,
    terms: Vec<TariffOffer>,
    others: bool,
    pause: Option<DateTime<Utc>>,
    category: CategoryId,
}

impl Renewal {
    fn holds(&self, tariff_id: TariffId) -> bool {
        self.terms.iter().any(|o| o.tariff.id == tariff_id)
    }

    fn opens(&self, tariff_id: TariffId) -> bool {
        matches!(self.terms.as_slice(), [only] if only.tariff.id == tariff_id)
    }

    fn heading(&self, services: &Services, c: &BotContent) -> String {
        let mut lines = Lines::new();
        lines.add(ui::text(
            c,
            "buy.renew_title",
            &[("tariff", Text(&self.name))],
        ));
        if let Some(at) = self.grace_after.or(self.subscription.mirror.expire_at) {
            let key = if at <= services.now() {
                "buy.renew_ended"
            } else {
                "buy.renew_until"
            };
            let date = text::date(at, services.settings().remna_offset());
            lines.add(ui::text(c, key, &[("date", Text(&date))]));
        }
        lines.text()
    }

    fn change(&self, c: &BotContent) -> Option<Button> {
        if !self.others {
            return None;
        }
        ui::button(
            c,
            "buy.btn.change_tariff",
            &[],
            format!("buy:{ALL_TARIFFS}{}", self.subscription.id),
        )
    }
}

async fn renewal(
    services: &Services,
    client: &Client,
    subscription_id: SubscriptionId,
    offers: &[TariffOffer],
) -> Result<Option<Renewal>, BotError> {
    let views = services.subscriptions().list_for_client(client.id).await?;
    let grace_after = views
        .iter()
        .find(|v| v.subscription.id == subscription_id)
        .and_then(|v| v.grace)
        .filter(|g| g.until > services.now())
        .map(|g| g.ended_at);
    let pause = views
        .iter()
        .find(|v| v.subscription.id == subscription_id)
        .and_then(|v| v.renewal_from);
    let held = live(views);
    let Some(at) = held.iter().position(|s| s.id == subscription_id) else {
        return Ok(None);
    };
    let subscription = held[at].clone();
    if subscription.kind == SubscriptionKind::Trial {
        return Ok(None);
    }
    let Some(own) = offers
        .iter()
        .find(|o| Some(o.tariff.id) == subscription.tariff_id)
    else {
        return Ok(None);
    };
    let listed = own;
    let mut own = own.clone();
    own.tariff = device_price::tariff_for(
        own.tariff,
        Some(&subscription),
        services.settings().currency,
    );
    let terms = if ruled(services) {
        same_plan(services, listed, offers)
            .into_iter()
            .map(|offer| match offer.tariff.id == own.tariff.id {
                true => own.clone(),
                false => offer,
            })
            .collect()
    } else {
        same_plan(services, &own, offers)
    };
    let name = subscription_names(services, &held)
        .await
        .into_iter()
        .nth(at)
        .unwrap_or_else(|| own.tariff.name.clone());
    Ok(Some(Renewal {
        subscription,
        name,
        grace_after,
        others: match pause {
            Some(_) => offers.iter().any(|o| o.category.id != own.category.id),
            None => offers.len() > terms.len(),
        },
        terms,
        pause,
        category: own.category.id,
    }))
}

async fn renewing(
    services: &Services,
    client: &Client,
    cart: &Cart,
    offers: &[TariffOffer],
) -> Result<Option<Renewal>, BotError> {
    match cart.subscription_id {
        Some(id) if !cart.from_list => renewal(services, client, id, offers).await,
        _ => Ok(None),
    }
}

async fn tariff_back(
    services: &Services,
    client: &Client,
    cart: &Cart,
    tariff_id: TariffId,
    renewal: Option<&Renewal>,
    single_tariff: bool,
) -> Result<Option<String>, BotError> {
    match renewal {
        Some(renewal) if renewal.opens(tariff_id) => {
            single_back(services, client, Some(renewal.subscription.id)).await
        }
        Some(renewal) => Ok(Some(format!("buy:{}", renewal.subscription.id))),
        None => list_back(services, client, cart, single_tariff).await,
    }
}

pub async fn start(turn: &mut Turn<'_>, client: &Client, rest: &str) -> Result<Screen, BotError> {
    let (rest, from_list) = match rest.strip_prefix(ALL_TARIFFS) {
        Some(rest) => (rest, true),
        None => (rest, false),
    };
    let services = turn.services().clone();
    let multi = services.settings().multi_subscriptions;
    let subscriptions = live(services.subscriptions().list_for_client(client.id).await?);
    let target = if rest == "new" && (multi || subscriptions.is_empty()) {
        None
    } else if let Some(id) = id_arg(rest)
        && (multi || subscriptions.iter().any(|s| s.id.0 == id))
    {
        subscriptions.iter().find(|s| s.id.0 == id).map(|s| s.id)
    } else {
        match choice(&subscriptions, multi) {
            Choice::Ready(target) => target,
            Choice::Ask(many) => {
                let content = services.bot_content_in(lang::current());
                let c = &*content;
                let asks = asks_first(&services);
                match many {
                    _ if asks && rest != RENEW_LIST => {
                        return Ok(first_step(c, services.payments().balance_enabled()));
                    }
                    [only] if asks => Some(only.id),
                    _ => return Ok(renewal_list(&services, c, many, multi, asks).await),
                }
            }
        }
    };
    turn.session.cart = Some(Cart {
        subscription_id: target,
        from_list,
        ..Cart::default()
    });
    mark(turn, client, PurchaseStep::Opened, None);
    open(turn, client).await
}

async fn open(turn: &mut Turn<'_>, client: &Client) -> Result<Screen, BotError> {
    let services = turn.services().clone();
    let target = turn.session.cart.as_ref().and_then(|c| c.subscription_id);
    let offers = offers(turn, client, target).await?;
    let cart = turn.session.cart.get_or_insert_with(Cart::default);
    if let Some(id) = target.filter(|_| cart.from_list && ruled(&services))
        && renewal(&services, client, id, &offers)
            .await?
            .is_some_and(|renewal| !renewal.others)
    {
        cart.from_list = false;
    }
    let Some(renewal) = renewing(&services, client, cart, &offers).await? else {
        return catalog(turn, client, &offers).await;
    };
    if let Some(from) = renewal.pause {
        return pause_screen(turn, client, &renewal, from).await;
    }
    match renewal.terms.as_slice() {
        [only] => tariff_screen(turn, client, only, &offers).await,
        _ => {
            cart.tariff_id = None;
            cart.period_id = None;
            cart.autopay = false;
            cart.extra_devices = 0;
            terms_screen(turn, client, &renewal).await
        }
    }
}

async fn pause_screen(
    turn: &Turn<'_>,
    client: &Client,
    renewal: &Renewal,
    from: DateTime<Utc>,
) -> Result<Screen, BotError> {
    let services = turn.services();
    let content = turn.content();
    let c = &*content;
    let offset = services.settings().remna_offset();
    let date = moment(from, offset, lang::current());
    let mut lines = Lines::new();
    lines.add(renewal.heading(services, c));
    lines.blank();
    lines.add(ui::text(c, "buy.renew_pause", &[("date", Text(&date))]));
    let back = single_back(services, client, Some(renewal.subscription.id)).await?;
    Ok(Screen::new(lines.text())
        .keyboard(
            Keyboard::new()
                .push(renewal.change(c))
                .pair(back.and_then(|target| ui::back(c, target)), ui::menu(c)),
        )
        .section(Section::Buy))
}

async fn terms_screen(
    turn: &Turn<'_>,
    client: &Client,
    renewal: &Renewal,
) -> Result<Screen, BotError> {
    let services = turn.services();
    let content = turn.content();
    let c = &*content;
    let Some(first) = renewal.terms.first().map(|o| &o.tariff) else {
        return Ok(Screen::notice(ui::text(c, "buy.empty", &[])).section(Section::Buy));
    };
    let description = description_of(first).filter(|d| {
        renewal
            .terms
            .iter()
            .all(|o| description_of(&o.tariff) == Some(d))
    });
    let mut rest = Lines::new();
    rest.add(devices_included(c, first));
    let bought = renewal
        .subscription
        .autorenew
        .period_id
        .filter(|id| renewal.terms[0].periods.iter().any(|p| p.period_id == *id));
    rest.add(traffic_line(c, first, bought));
    let mut shown = Vec::new();
    for promotion in renewal.terms.iter().filter_map(promotion_of) {
        if shown.contains(&promotion) {
            continue;
        }
        let periods: Vec<(String, &PeriodOffer)> = renewal
            .terms
            .iter()
            .filter(|o| promotion_of(o) == Some(promotion))
            .flat_map(|o| o.periods.iter().map(move |p| (offer_term(o, p), p)))
            .collect();
        promotion_lines(c, &mut rest, &periods);
        shown.push(promotion);
    }
    let own = renewal.subscription.tariff_id.unwrap_or(first.id);
    let target = Some(renewal.subscription.id);
    let note = hidden_note(services, c, client, target, own).await?;
    add_note(&mut rest, note);
    rest.add(ui::text(c, "buy.choose_period", &[]));
    let text = tariff_text(renewal.heading(services, c), description, rest);
    let mut keyboard = Keyboard::new();
    for (offer, period) in bought_first(&renewal.terms, renewal.subscription.autorenew.period_id) {
        keyboard = keyboard.push(period_button(
            c,
            offer,
            period,
            format!("t:{}", offer.tariff.id),
        ));
    }
    let back = single_back(services, client, Some(renewal.subscription.id)).await?;
    Ok(Screen::new(text)
        .keyboard(
            keyboard
                .push(renewal.change(c))
                .pair(back.and_then(|target| ui::back(c, target)), ui::menu(c)),
        )
        .section(Section::Buy))
}

async fn offers(
    turn: &Turn<'_>,
    client: &Client,
    target: Option<SubscriptionId>,
) -> Result<Vec<TariffOffer>, BotError> {
    let services = turn.services();
    let offers = services
        .checkout()
        .catalog_in(Some(ClientChannel::Bot), Some(client.id))
        .await?;
    let offers = match renewal_plans::plans(services, client.id, &offers).await? {
        Some(plans) => plans.keep(target, offers),
        None => offers,
    };
    Ok(hidden_tariffs::keep(services, target, offers))
}

async fn hidden_note(
    services: &Services,
    c: &BotContent,
    client: &Client,
    target: Option<SubscriptionId>,
    tariff_id: TariffId,
) -> Result<Option<String>, BotError> {
    Ok(
        hidden_tariffs::choice(services, client.id, target, tariff_id)
            .await?
            .map(|choice| match choice {
                hidden_tariffs::Choice::Stays => ui::text(c, "buy.renew_hidden", &[]),
                hidden_tariffs::Choice::Leaves(name) => leave_note(c, &name),
            }),
    )
}

fn leave_note(c: &BotContent, tariff: &str) -> String {
    ui::text(c, "buy.leave_hidden", &[("tariff", Text(tariff))])
}

fn add_note(lines: &mut Lines, note: Option<String>) {
    if let Some(note) = note {
        lines.blank();
        lines.add(note);
    }
}

async fn instead(
    services: &Services,
    client: &Client,
    target: Option<SubscriptionId>,
    tariff_id: TariffId,
) -> String {
    if !ruled(services) {
        return String::new();
    }
    if let Some(id) = target {
        return id.to_string();
    }
    let full = services
        .checkout()
        .category_room(client.id, tariff_id)
        .await
        .ok()
        .flatten();
    match full.as_ref().map(|full| full.held.as_slice()) {
        Some([only]) => only.id.to_string(),
        _ => String::new(),
    }
}

async fn catalog(
    turn: &mut Turn<'_>,
    client: &Client,
    offers: &[TariffOffer],
) -> Result<Screen, BotError> {
    let content = turn.content();
    let c = &*content;
    if offers.is_empty() {
        return Ok(Screen::notice(ui::text(c, "buy.empty", &[])).section(Section::Buy));
    }
    let cart = turn.session.cart.get_or_insert_with(Cart::default);
    cart.from_list = true;
    cart.menu_category = None;
    let target = cart.subscription_id;
    if let [only] = offers {
        return tariff_screen(turn, client, only, offers).await;
    }
    let back = match target {
        Some(id) => renewal(turn.services(), client, id, offers)
            .await?
            .map(|renewal| format!("buy:{}", renewal.subscription.id)),
        None => None,
    };
    let narrowed = target.is_some() && ruled(turn.services());
    let back = match back {
        None if narrowed || asks_first(turn.services()) => {
            single_back(turn.services(), client, target).await?
        }
        back => back,
    };
    let menus = turn.services().tariffs().bot_menus().await?;
    let multiple_categories = offers
        .first()
        .is_some_and(|first| offers.iter().any(|o| o.category.id != first.category.id));
    if narrowed
        && !multiple_categories
        && let Some(id) = offers.first().map(|o| o.category.id)
        && let Some(menu) = menus.get(&id).filter(|m| m.enabled)
    {
        if let Some(cart) = turn.session.cart.as_mut() {
            cart.menu_category = Some(id);
        }
        let options: Vec<_> = offers.iter().collect();
        return Ok(menu_screen(
            c,
            menu,
            &options,
            back.unwrap_or_else(|| "buy".into()),
        ));
    }
    let mut lines = Lines::new();
    lines.add(ui::text(c, "buy.title", &[]));
    let mut keyboard = Keyboard::new();
    for (index, group) in offers
        .chunk_by(|a, b| a.category.id == b.category.id)
        .enumerate()
    {
        let category = &group[0].category;
        let name = &category.name;
        if group.len() > 1
            && let Some(menu) = menus.get(&category.id).filter(|m| m.enabled)
        {
            if index == 0 {
                lines.blank();
            }
            let cheapest = group
                .iter()
                .flat_map(|o| &o.periods)
                .min_by_key(|p| p.price.minor);
            lines.add(match cheapest.filter(|_| menu.show_price) {
                Some(period) => ui::text(
                    c,
                    "buy.menu_line_from",
                    &[
                        ("category", Text(name)),
                        ("price", Text(&text::money(period.price))),
                    ],
                ),
                None => ui::text(c, "buy.menu_line", &[("category", Text(name))]),
            });
            keyboard = keyboard.push(ui::button(
                c,
                "buy.btn.category",
                &[("category", Text(name))],
                format!("bc:{}", category.id),
            ));
            continue;
        }
        let heading = if multiple_categories {
            ui::text(c, "buy.category", &[("category", Text(name))])
        } else {
            String::new()
        };
        if index == 0 && heading.is_empty() {
            lines.blank();
        }
        lines.add(heading);
        for offer in group {
            lines.add(match offer.periods.as_slice() {
                [only] => single_line(c, &offer.tariff.name, only),
                periods => range_line(c, &offer.tariff.name, periods),
            });
            keyboard = keyboard.push(option_button(c, offer, &offer.tariff.name, false));
        }
    }
    Ok(Screen::new(lines.text())
        .keyboard(keyboard.pair(back.and_then(|target| ui::back(c, target)), ui::menu(c)))
        .section(Section::Buy))
}

fn option_label<'a>(menu: &'a CategoryMenu, tariff: &'a Tariff) -> &'a str {
    menu.notes
        .get(&tariff.id)
        .map(|note| {
            localized(
                note.label.as_deref().unwrap_or_default(),
                note.label_en.as_deref().unwrap_or_default(),
            )
        })
        .filter(|label| !label.is_empty())
        .unwrap_or(&tariff.name)
}

fn option_button(
    c: &BotContent,
    offer: &TariffOffer,
    name: &str,
    show_price: bool,
) -> Option<Button> {
    let data = format!("t:{}", offer.tariff.id);
    let Some(period) = offer
        .periods
        .iter()
        .filter(|_| show_price)
        .min_by_key(|p| p.price.minor)
    else {
        return ui::button(c, "buy.btn.tariff", &[("tariff", Text(name))], data);
    };
    let key = if offer.periods.len() == 1 {
        "buy.btn.option"
    } else {
        "buy.btn.option_from"
    };
    let price = text::money(period.price);
    ui::button(
        c,
        key,
        &[("tariff", Text(name)), ("price", Text(&price))],
        data,
    )
}

fn localized<'a>(ru: &'a str, en: &'a str) -> &'a str {
    match lang::current() {
        Locale::En if !en.trim().is_empty() => en.trim(),
        _ => ru.trim(),
    }
}

fn menu_text(c: &BotContent, menu: &CategoryMenu, options: &[&TariffOffer]) -> String {
    let first = options[0];
    let name = &first.category.name;
    let description = sanitize_markup(localized(&menu.text, &menu.text_en));
    let mut notes = Vec::new();
    let mut left = TEXT_MAX;
    for offer in options {
        let tariff = &offer.tariff;
        let note = menu
            .notes
            .get(&tariff.id)
            .map(|note| localized(&note.text, &note.text_en));
        let Some(note) = note.filter(|s| !s.is_empty()).or_else(|| {
            if menu.use_tariff_descriptions {
                description_of(tariff)
            } else {
                None
            }
        }) else {
            continue;
        };
        let line = ui::text(
            c,
            "buy.menu_option",
            &[
                ("tariff", Text(option_label(menu, tariff))),
                ("option", Html(&sanitize_markup(note))),
            ],
        );
        if !line.trim().is_empty() {
            left = left.saturating_sub(visible_len(&line) + 1);
            notes.push(line);
            if left == 0 {
                break;
            }
        }
    }
    let days = first
        .periods
        .first()
        .filter(|p| {
            options
                .iter()
                .all(|o| matches!(o.periods.as_slice(), [one] if one.days == p.days))
        })
        .map(|p| text::days(p.days))
        .unwrap_or_default();
    let message = ui::text(
        c,
        "buy.menu_title",
        &[
            ("category", Text(name)),
            ("description", Html(&description)),
            ("options", Html(&notes.join("\n"))),
            ("days", Text(&days)),
        ],
    );
    let mut text = sanitize_markup(message.trim());
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    if sn_domain::bot_content::markup_plain(&text)
        .trim()
        .is_empty()
    {
        return escape(name);
    }
    clip_markup(&text, TEXT_MAX).into_owned()
}

fn menu_screen(
    c: &BotContent,
    menu: &CategoryMenu,
    options: &[&TariffOffer],
    back: String,
) -> Screen {
    let mut keyboard = Keyboard::new();
    for offer in options {
        let name = option_label(menu, &offer.tariff);
        keyboard = keyboard.push(option_button(c, offer, name, menu.show_price));
    }
    Screen::new(menu_text(c, menu, options))
        .keyboard(keyboard.pair(ui::back(c, back), ui::menu(c)))
        .section(Section::Buy)
}

pub async fn category(
    turn: &mut Turn<'_>,
    client: &Client,
    id: CategoryId,
) -> Result<Screen, BotError> {
    if !turn
        .session
        .cart
        .as_ref()
        .is_some_and(|cart| cart.from_list)
    {
        return start(turn, client, "").await;
    }
    let target = turn.session.cart.as_ref().and_then(|c| c.subscription_id);
    let offers = offers(turn, client, target).await?;
    let menus = turn.services().tariffs().bot_menus().await?;
    let Some(menu) = menus.get(&id).filter(|m| m.enabled) else {
        return catalog(turn, client, &offers).await;
    };
    let options: Vec<_> = offers.iter().filter(|o| o.category.id == id).collect();
    let whole = target.is_some() && options.len() == offers.len() && ruled(turn.services());
    let cart = turn.session.cart.get_or_insert_with(Cart::default);
    cart.tariff_id = None;
    cart.period_id = None;
    cart.autopay = false;
    cart.extra_devices = 0;
    cart.category_renew = false;
    cart.menu_category = None;
    match options.as_slice() {
        [] => catalog(turn, client, &offers).await,
        [only] => tariff_screen(turn, client, only, &offers).await,
        _ if whole => catalog(turn, client, &offers).await,
        _ => {
            cart.menu_category = Some(id);
            let back = back_target(cart);
            Ok(menu_screen(&turn.content(), menu, &options, back))
        }
    }
}

fn range_line(c: &BotContent, tariff: &str, periods: &[PeriodOffer]) -> String {
    let Some(period) = periods.iter().min_by_key(|p| p.per_month.minor) else {
        return ui::text(c, "buy.tariff_line_plain", &[("tariff", Text(tariff))]);
    };
    let per_month = text::money(period.per_month);
    match &period.promotion {
        Some(promotion) => promotion_text(
            c,
            "buy.tariff_line_promo",
            promotion,
            &[
                ("tariff", Text(tariff)),
                ("per_month", Text(&per_month)),
                (
                    "full_per_month",
                    Text(&text::money(
                        sn_domain::tariff::month_price(
                            promotion.full_price,
                            period.days,
                            period.months,
                        )
                        .unwrap_or(promotion.full_price),
                    )),
                ),
            ],
        ),
        None => ui::text(
            c,
            "buy.tariff_line",
            &[("tariff", Text(tariff)), ("per_month", Text(&per_month))],
        ),
    }
}

fn single_line(c: &BotContent, tariff: &str, period: &PeriodOffer) -> String {
    let price = text::money(period.price);
    match &period.promotion {
        Some(promotion) => promotion_text(
            c,
            "buy.tariff_line_price_promo",
            promotion,
            &[
                ("tariff", Text(tariff)),
                ("price", Text(&price)),
                ("full_price", Text(&text::money(promotion.full_price))),
            ],
        ),
        None if period.months > 1 => ui::text(
            c,
            "buy.tariff_line_price_monthly",
            &[
                ("tariff", Text(tariff)),
                ("price", Text(&price)),
                ("per_month", Text(&text::money(period.per_month))),
            ],
        ),
        None => ui::text(
            c,
            "buy.tariff_line_price",
            &[("tariff", Text(tariff)), ("price", Text(&price))],
        ),
    }
}

pub fn discount_steps(discounts: &[DeviceDiscount]) -> String {
    discounts
        .iter()
        .enumerate()
        .map(|(index, step)| match (lang::current(), index) {
            (sn_domain::client::Locale::Ru, 0) => {
                format!("от {} — {}%", text::devices_from(step.from), step.percent)
            }
            (sn_domain::client::Locale::Ru, _) => format!("от {} — {}%", step.from, step.percent),
            (sn_domain::client::Locale::En, 0) => {
                format!("{}+ extra devices — {}%", step.from, step.percent)
            }
            (sn_domain::client::Locale::En, _) => format!("{}+ — {}%", step.from, step.percent),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

async fn category_choice(
    services: &Services,
    c: &BotContent,
    full: &CategoryFull,
    tariff_id: TariffId,
    back: Option<String>,
) -> Screen {
    let keyboard =
        crate::sub_list::renewal(services, c, &full.held, &format!("tb:{tariff_id}")).await;
    Screen::new(ui::text(
        c,
        "buy.category_choose",
        &[("category", Text(&full.category.name))],
    ))
    .keyboard(keyboard.pair(back.and_then(|target| ui::back(c, target)), ui::menu(c)))
    .section(Section::Buy)
}

pub async fn tariff_for(
    turn: &mut Turn<'_>,
    client: &Client,
    tariff_id: TariffId,
    subscription_id: SubscriptionId,
) -> Result<Screen, BotError> {
    let services = turn.services().clone();
    let owned = live(services.subscriptions().list_for_client(client.id).await?)
        .iter()
        .any(|s| s.id == subscription_id);
    if !owned {
        return start(turn, client, "").await;
    }
    let cart = turn.session.cart.get_or_insert_with(Cart::default);
    cart.subscription_id = Some(subscription_id);
    cart.from_list = true;
    tariff(turn, client, tariff_id).await
}

pub async fn tariff(
    turn: &mut Turn<'_>,
    client: &Client,
    tariff_id: TariffId,
) -> Result<Screen, BotError> {
    let target = turn.session.cart.as_ref().and_then(|c| c.subscription_id);
    let offers = offers(turn, client, target).await?;
    let Some(offer) = offers.iter().find(|o| o.tariff.id == tariff_id) else {
        let rest = instead(turn.services(), client, target, tariff_id).await;
        return start(turn, client, &rest).await;
    };
    if turn.session.cart.is_none() {
        let services = turn.services().clone();
        let subscriptions = live(services.subscriptions().list_for_client(client.id).await?);
        if let Choice::Ready(target) =
            choice(&subscriptions, services.settings().multi_subscriptions)
        {
            turn.session.cart = Some(Cart {
                subscription_id: target,
                ..Cart::default()
            });
        }
    }
    mark(turn, client, PurchaseStep::Opened, Some(tariff_id));
    tariff_screen(turn, client, offer, &offers).await
}

async fn tariff_screen(
    turn: &mut Turn<'_>,
    client: &Client,
    offer: &TariffOffer,
    offers: &[TariffOffer],
) -> Result<Screen, BotError> {
    let content = turn.content();
    let c = &*content;
    let single_tariff = offers.len() == 1;
    if let Some(cart) = &mut turn.session.cart {
        cart.menu_category = cart.menu_category.filter(|&id| id == offer.category.id);
    }
    let tariff_id = offer.tariff.id;
    let services = turn.services().clone();
    if let Some(reason) = services
        .client_tariff_blocks()
        .text(client.id, tariff_id)
        .await?
    {
        return blocked_screen(turn, client, offer, offers, &reason).await;
    }
    let mut renew = false;
    if let Some(mut full) = services
        .checkout()
        .category_room(client.id, tariff_id)
        .await?
    {
        if ruled(&services)
            && let Some(plans) = renewal_plans::plans(&services, client.id, offers).await?
        {
            full.held.retain(|sub| plans.allows(sub.id, tariff_id));
        }
        let target = turn.session.cart.as_ref().and_then(|c| c.subscription_id);
        if !target.is_some_and(|id| full.holds(id)) {
            let [only] = full.held.as_slice() else {
                let back = if let Some(id) = turn
                    .session
                    .cart
                    .as_ref()
                    .and_then(|cart| cart.menu_category)
                {
                    Some(format!("bc:{id}"))
                } else if single_tariff {
                    single_back(&services, client, target).await?
                } else {
                    Some("buy:new".into())
                };
                return Ok(category_choice(&services, c, &full, tariff_id, back).await);
            };
            let cart = turn.session.cart.get_or_insert_with(Cart::default);
            cart.subscription_id = Some(only.id);
            cart.from_list = true;
            renew = true;
        }
    }
    let cart = turn.session.cart.get_or_insert_with(Cart::default);
    cart.tariff_id = Some(tariff_id);
    cart.period_id = None;
    cart.autopay = false;
    cart.extra_devices = 0;
    cart.category_renew = renew;
    let note = hidden_note(&services, c, client, cart.subscription_id, tariff_id).await?;
    let renewal = renewing(&services, client, cart, offers).await?;
    if let Some((renewal, from)) = renewal
        .as_ref()
        .filter(|renewal| renewal.category == offer.category.id)
        .and_then(|renewal| renewal.pause.map(|at| (renewal, at)))
    {
        return pause_screen(turn, client, renewal, from).await;
    }
    let renewal = renewal.filter(|renewal| renewal.holds(tariff_id));
    let back = tariff_back(
        &services,
        client,
        cart,
        tariff_id,
        renewal.as_ref(),
        single_tariff,
    )
    .await?;
    let first = renewal.filter(|renewal| renewal.opens(tariff_id));
    if let [only] = offer.periods.as_slice() {
        let period_id = only.period_id;
        return single_period(turn, client, offer, period_id, first.as_ref(), back, note).await;
    }
    let tariff = &offer.tariff;
    let mut rest = Lines::new();
    if renew {
        rest.add(renew_note(c, &offer.category.name));
    }
    let bought = first
        .as_ref()
        .and_then(|renewal| renewal.subscription.autorenew.period_id)
        .filter(|id| offer.periods.iter().any(|p| p.period_id == *id));
    rest.add(devices_included(c, tariff));
    rest.add(traffic_line(c, tariff, bought));
    promotion_lines(c, &mut rest, &offer_terms(offer));
    add_note(&mut rest, note);
    rest.add(ui::text(c, "buy.choose_period", &[]));
    let text = tariff_text(
        tariff_heading(&services, c, tariff, first.as_ref()),
        description_of(tariff),
        rest,
    );
    let mut keyboard = Keyboard::new();
    for (offer, period) in bought_first([offer], bought) {
        keyboard = keyboard.push(period_button(
            c,
            offer,
            period,
            format!("p:{}", period.period_id),
        ));
    }
    Ok(Screen::new(text)
        .keyboard(
            keyboard
                .push(first.and_then(|renewal| renewal.change(c)))
                .pair(back.and_then(|target| ui::back(c, target)), ui::menu(c)),
        )
        .section(Section::Buy))
}

async fn blocked_screen(
    turn: &mut Turn<'_>,
    client: &Client,
    offer: &TariffOffer,
    offers: &[TariffOffer],
    reason: &str,
) -> Result<Screen, BotError> {
    let content = turn.content();
    let c = &*content;
    let services = turn.services().clone();
    let cart = turn.session.cart.get_or_insert_with(Cart::default);
    let renewal = renewing(&services, client, cart, offers)
        .await?
        .filter(|renewal| renewal.holds(offer.tariff.id));
    let back = tariff_back(
        &services,
        client,
        cart,
        offer.tariff.id,
        renewal.as_ref(),
        offers.len() == 1,
    )
    .await?;
    let change = renewal.and_then(|renewal| renewal.change(c));
    Ok(Screen::new(escape(reason))
        .keyboard(
            Keyboard::new()
                .push(change)
                .pair(back.and_then(|target| ui::back(c, target)), ui::menu(c)),
        )
        .section(Section::Buy))
}

pub(crate) fn term_label(
    periods: &[PeriodOffer],
    period: &PeriodOffer,
    general: Option<u64>,
    term: String,
) -> String {
    if !periods.iter().any(|p| p.traffic_limit_bytes.is_some()) {
        return term;
    }
    let volume = text::volume(period.traffic_limit_bytes.or(general));
    format!("{term} · {volume}")
}

fn offer_term(offer: &TariffOffer, period: &PeriodOffer) -> String {
    term_label(
        &offer.periods,
        period,
        offer.tariff.traffic.limit_bytes,
        text::days(period.days),
    )
}

fn bought_first<'o>(
    offers: impl IntoIterator<Item = &'o TariffOffer>,
    bought: Option<PeriodId>,
) -> Vec<(&'o TariffOffer, &'o PeriodOffer)> {
    let mut rows: Vec<_> = offers
        .into_iter()
        .flat_map(|o| o.periods.iter().map(move |p| (o, p)))
        .collect();
    rows.sort_by_key(|(_, p)| Some(p.period_id) != bought);
    rows
}

fn period_button(
    c: &BotContent,
    offer: &TariffOffer,
    period: &PeriodOffer,
    data: String,
) -> Option<Button> {
    let days = offer_term(offer, period);
    let price = text::money(period.price);
    let per_month = text::money(period.per_month);
    if let Some(promotion) = &period.promotion {
        return ui::button(
            c,
            "buy.btn.period_promo",
            &[
                ("days", Text(&days)),
                ("price", Text(&price)),
                ("percent", Text(&promotion.percent.to_string())),
            ],
            data,
        );
    }
    match period.savings_percent {
        Some(savings) => ui::button(
            c,
            "buy.btn.period_savings",
            &[
                ("days", Text(&days)),
                ("price", Text(&price)),
                ("per_month", Text(&per_month)),
                ("savings", Text(&savings.to_string())),
            ],
            data,
        ),
        None if period.months > 1 => ui::button(
            c,
            "buy.btn.period_monthly",
            &[
                ("days", Text(&days)),
                ("price", Text(&price)),
                ("per_month", Text(&per_month)),
            ],
            data,
        ),
        None => ui::button(
            c,
            "buy.btn.period",
            &[("days", Text(&days)), ("price", Text(&price))],
            data,
        ),
    }
}

async fn single_period(
    turn: &mut Turn<'_>,
    client: &Client,
    offer: &TariffOffer,
    period_id: PeriodId,
    first: Option<&Renewal>,
    back: Option<String>,
    note: Option<String>,
) -> Result<Screen, BotError> {
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let cart = turn.session.cart.get_or_insert_with(Cart::default);
    cart.period_id = Some(period_id);
    cart.autopay = false;
    let renew = cart.category_renew;
    let target = cart.subscription_id;
    match next_step(&services, client, target, &offer.tariff).await? {
        Next::Summary(suggested) => Box::pin(devices(turn, client, suggested)).await,
        Next::Devices {
            extra,
            monthly,
            choice,
        } => {
            let mut lines = Lines::new();
            let heading = tariff_heading(&services, c, &offer.tariff, first);
            lines.add(single_info(c, heading, offer, renew, true));
            lines.blank();
            if let Some(note) = note {
                lines.add(note);
                lines.blank();
            }
            lines.add(devices_text(c, &offer.tariff, monthly, &choice));
            Ok(Screen::new(lines.text())
                .keyboard(
                    devices_keyboard(c, &extra)
                        .push(first.and_then(|renewal| renewal.change(c)))
                        .pair(back.and_then(|target| ui::back(c, target)), ui::menu(c)),
                )
                .section(Section::Buy))
        }
    }
}

fn renew_note(c: &BotContent, category: &str) -> String {
    ui::text(c, "buy.category_renew", &[("category", Text(category))])
}

fn offer_terms(offer: &TariffOffer) -> Vec<(String, &PeriodOffer)> {
    offer
        .periods
        .iter()
        .map(|p| (offer_term(offer, p), p))
        .collect()
}

fn traffic_line(c: &BotContent, tariff: &Tariff, period: Option<PeriodId>) -> String {
    if period.is_none() && tariff.traffic_by_period() {
        return ui::text(
            c,
            "buy.tariff_traffic_terms",
            &[("reset", Text(tariff.traffic.reset.short()))],
        );
    }
    let traffic = tariff.traffic_for(period);
    match traffic.limit_bytes {
        Some(limit) if limit > 0 => ui::text(
            c,
            "buy.tariff_traffic",
            &[
                ("limit", Text(&text::traffic(limit))),
                ("reset", Text(traffic.reset.short())),
            ],
        ),
        _ => ui::text(c, "buy.tariff_unlimited", &[]),
    }
}

fn devices_included(c: &BotContent, tariff: &Tariff) -> String {
    ui::text(
        c,
        "buy.tariff_devices",
        &[("count", Text(&tariff.devices.included.to_string()))],
    )
}

fn description_of(tariff: &Tariff) -> Option<&str> {
    tariff
        .description
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
}

fn promotion_of(offer: &TariffOffer) -> Option<(&str, &str, u8)> {
    offer
        .periods
        .iter()
        .find_map(|p| p.promotion.as_ref())
        .map(|p| (p.name.as_str(), p.until.as_str(), p.percent))
}

fn promotion_text(
    c: &BotContent,
    key: &str,
    promotion: &OfferPromotion,
    vars: &[(&str, Value<'_>)],
) -> String {
    let percent = promotion.percent.to_string();
    let mut all = vars.to_vec();
    all.extend([
        ("percent", Text(&percent)),
        ("promotion", Text(&promotion.name)),
        ("ends", Text(&promotion.until)),
    ]);
    if promotion.until.is_empty() {
        return fill_html(&endless(c.content.template(key)), &all);
    }
    ui::text(c, key, &all)
}

fn endless(template: &str) -> String {
    [
        " ({ends})",
        ", {ends}",
        " · {ends}",
        " — {ends}",
        " {ends}",
        "{ends}",
    ]
    .into_iter()
    .fold(template.to_string(), |text, part| text.replace(part, ""))
}

fn tariff_heading(
    services: &Services,
    c: &BotContent,
    tariff: &Tariff,
    first: Option<&Renewal>,
) -> String {
    match first {
        Some(renewal) => renewal.heading(services, c),
        None => ui::text(c, "buy.tariff_title", &[("tariff", Text(&tariff.name))]),
    }
}

fn tariff_text(heading: String, description: Option<&str>, rest: Lines) -> String {
    let mut lines = Lines::new();
    lines.add(heading);
    let mut block = false;
    if let Some(description) = description {
        block = description.contains('\n');
        if block {
            lines.blank();
        }
        lines.add(sanitize_markup(description));
    }
    let rest = rest.text();
    if block && !rest.starts_with('\n') {
        lines.blank();
    }
    lines.add(rest);
    lines.text()
}

fn single_info(
    c: &BotContent,
    heading: String,
    offer: &TariffOffer,
    renew: bool,
    price: bool,
) -> String {
    let mut rest = Lines::new();
    if renew {
        rest.add(renew_note(c, &offer.category.name));
    }
    let only = match offer.periods.as_slice() {
        [one] => Some(one.period_id),
        _ => None,
    };
    rest.add(traffic_line(c, &offer.tariff, only));
    promotion_lines(c, &mut rest, &offer_terms(offer));
    if price
        && let [period] = offer.periods.as_slice()
        && period.promotion.is_none()
    {
        rest.add(period_price(c, offer, period));
    }
    tariff_text(heading, description_of(&offer.tariff), rest)
}

fn period_price(c: &BotContent, offer: &TariffOffer, period: &PeriodOffer) -> String {
    let days = offer_term(offer, period);
    let price = text::money(period.price);
    if period.months > 1 {
        ui::text(
            c,
            "buy.period_price_monthly",
            &[
                ("days", Text(&days)),
                ("price", Text(&price)),
                ("per_month", Text(&text::money(period.per_month))),
            ],
        )
    } else {
        ui::text(
            c,
            "buy.period_price",
            &[("days", Text(&days)), ("price", Text(&price))],
        )
    }
}

pub(crate) fn promotion_lines(
    c: &BotContent,
    lines: &mut Lines,
    periods: &[(String, &PeriodOffer)],
) {
    let Some(promotion) = periods.iter().find_map(|(_, p)| p.promotion.as_ref()) else {
        return;
    };
    lines.add(promotion_text(c, "buy.promotion", promotion, &[]));
    for (term, period) in periods {
        let Some(promotion) = &period.promotion else {
            continue;
        };
        lines.add(ui::text(
            c,
            "buy.promotion_period",
            &[
                ("days", Text(term)),
                ("price", Text(&text::money(period.price))),
                ("full_price", Text(&text::money(promotion.full_price))),
            ],
        ));
    }
}

struct Devices {
    choice: DeviceChoice,
    now: Option<u32>,
}

async fn personal(
    services: &Services,
    client: &Client,
    target: Option<SubscriptionId>,
    tariff: &Tariff,
) -> Result<Tariff, BotError> {
    let Some(target) = target else {
        return Ok(tariff.clone().for_new_subscription());
    };
    let mut conn = services.store().conn().await?;
    let subscription = match conn.subscriptions().get(target).await {
        Ok(subscription) if subscription.client_id == client.id => subscription,
        Ok(_) | Err(StoreError::NotFound(_)) => return Ok(tariff.clone().for_new_subscription()),
        Err(err) => return Err(err.into()),
    };
    if subscription.kind == SubscriptionKind::Trial {
        return Ok(tariff.clone().for_new_subscription());
    }
    Ok(device_price::tariff_for(
        tariff.clone(),
        Some(&subscription),
        services.settings().currency,
    ))
}

async fn devices_for(
    services: &Services,
    client: &Client,
    subscription_id: Option<SubscriptionId>,
    tariff: &Tariff,
) -> Result<Devices, BotError> {
    let sellable = sellable(services, tariff).map_or(0, |(extra, _)| extra.max);
    let included = tariff.devices.included;
    let fresh = Devices {
        choice: DeviceChoice::new(included, sellable, None),
        now: None,
    };
    let Some(subscription_id) = subscription_id else {
        return Ok(fresh);
    };
    let mut conn = services.store().conn().await?;
    let subscription = match conn.subscriptions().get(subscription_id).await {
        Ok(subscription) if subscription.client_id == client.id => subscription,
        Ok(_) | Err(StoreError::NotFound(_)) => return Ok(fresh),
        Err(err) => return Err(err.into()),
    };
    let own_included = match subscription.tariff_id {
        Some(id) if id != tariff.id => match conn.tariffs().get(id).await {
            Ok(own) => Some(own.devices.included),
            Err(StoreError::NotFound(_)) => None,
            Err(err) => return Err(err.into()),
        },
        _ => None,
    };
    let current = CurrentDevices::of(&subscription, tariff.id, own_included);
    Ok(Devices {
        choice: DeviceChoice::new(included, sellable, current),
        now: current.map(|c| c.total(included)),
    })
}

enum Next {
    Summary(u32),
    Devices {
        extra: ExtraDevices,
        monthly: Money,
        choice: DeviceChoice,
    },
}

async fn next_step(
    services: &Services,
    client: &Client,
    target: Option<SubscriptionId>,
    tariff: &Tariff,
) -> Result<Next, BotError> {
    let tariff = personal(services, client, target, tariff).await?;
    let Some((extra, monthly)) = sellable(services, &tariff) else {
        return Ok(Next::Summary(0));
    };
    let devices = devices_for(services, client, target, &tariff).await?;
    if devices.choice.suggested > 0 {
        return Ok(Next::Summary(devices.choice.suggested));
    }
    Ok(Next::Devices {
        extra,
        monthly,
        choice: devices.choice,
    })
}

fn devices_keyboard(c: &BotContent, extra: &ExtraDevices) -> Keyboard {
    let buttons: Vec<_> = (1..=extra.max)
        .filter_map(|n| {
            ui::button(
                c,
                "buy.btn.extra",
                &[("count", Text(&n.to_string()))],
                format!("d:{n}"),
            )
        })
        .collect();
    Keyboard::new()
        .push(ui::button(c, "buy.btn.no_extra", &[], "d:0"))
        .grid(buttons, 4)
}

fn devices_screen(
    c: &BotContent,
    tariff: &Tariff,
    extra: &ExtraDevices,
    monthly: Money,
    choice: &DeviceChoice,
    back: String,
) -> Screen {
    Screen::new(devices_text(c, tariff, monthly, choice))
        .keyboard(devices_keyboard(c, extra).push(ui::back(c, back)))
        .section(Section::Buy)
}

fn devices_text(c: &BotContent, tariff: &Tariff, monthly: Money, choice: &DeviceChoice) -> String {
    let price = text::money(monthly);
    let mut lines = Lines::new();
    lines.add(if choice.free == tariff.devices.included {
        ui::text(
            c,
            "buy.extra_devices",
            &[
                ("included", Text(&text::devices(tariff.devices.included))),
                ("price", Text(&price)),
            ],
        )
    } else {
        ui::text(
            c,
            "buy.extra_devices_free",
            &[
                ("count", Text(&text::devices(choice.free))),
                ("price", Text(&price)),
            ],
        )
    });
    if !tariff.device_discounts.is_empty() {
        lines.add(ui::text(
            c,
            "buy.device_discounts",
            &[("steps", Text(&discount_steps(&tariff.device_discounts)))],
        ));
    }
    lines.text()
}

pub async fn period(
    turn: &mut Turn<'_>,
    client: &Client,
    period_id: i64,
) -> Result<Screen, BotError> {
    let Some(tariff_id) = turn.session.cart.as_ref().and_then(|c| c.tariff_id) else {
        return start(turn, client, "").await;
    };
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let tariff = {
        let mut conn = services.store().conn().await?;
        conn.tariffs().get(tariff_id).await?
    };
    if tariff.period(PeriodId(period_id)).is_none() {
        return self::tariff(turn, client, tariff_id).await;
    }
    if let Some(cart) = turn.session.cart.as_mut() {
        cart.period_id = Some(PeriodId(period_id));
        cart.autopay = false;
        cart.extra_devices = 0;
    }
    mark(turn, client, PurchaseStep::Picked, Some(tariff_id));
    let target = turn.session.cart.as_ref().and_then(|c| c.subscription_id);
    match next_step(&services, client, target, &tariff).await? {
        Next::Summary(suggested) => devices(turn, client, suggested).await,
        Next::Devices {
            extra,
            monthly,
            choice,
        } => Ok(devices_screen(
            c,
            &tariff,
            &extra,
            monthly,
            &choice,
            format!("t:{tariff_id}"),
        )),
    }
}

pub async fn change_devices(turn: &mut Turn<'_>, client: &Client) -> Result<Screen, BotError> {
    let Some(tariff_id) = turn.session.cart.as_ref().and_then(|c| c.tariff_id) else {
        return start(turn, client, "").await;
    };
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let tariff = {
        let mut conn = services.store().conn().await?;
        conn.tariffs().get(tariff_id).await?
    };
    let target = turn.session.cart.as_ref().and_then(|c| c.subscription_id);
    let tariff = personal(&services, client, target, &tariff).await?;
    match sellable(&services, &tariff) {
        Some((extra, monthly)) => {
            let devices = devices_for(&services, client, target, &tariff).await?;
            Ok(devices_screen(
                &content,
                &tariff,
                &extra,
                monthly,
                &devices.choice,
                "sum".into(),
            ))
        }
        None => summary(turn, client).await,
    }
}

pub async fn devices(turn: &mut Turn<'_>, client: &Client, count: u32) -> Result<Screen, BotError> {
    if let Some(cart) = turn.session.cart.as_mut() {
        cart.autopay &= cart.extra_devices == count;
        cart.extra_devices = count;
    }
    summary(turn, client).await
}

fn request(cart: &Cart, promo_code: Option<String>) -> Option<CartRequest> {
    Some(CartRequest {
        tariff_id: cart.tariff_id?,
        period_id: cart.period_id?,
        extra_devices: cart.extra_devices,
        subscription_id: cart.subscription_id,
        promo_code,
    })
}

pub async fn summary(turn: &mut Turn<'_>, client: &Client) -> Result<Screen, BotError> {
    let Some(cart) = turn.session.cart.clone() else {
        return start(turn, client, "").await;
    };
    let Some(cart_request) = request(&cart, turn.session.promo.clone()) else {
        return open(turn, client).await;
    };
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let mut notes = Vec::new();
    let view = match services
        .checkout()
        .asks_phone()
        .quote_in(client.id, &cart_request, Channel::Bot)
        .await
    {
        Ok(view) => view,
        Err(err) if err.code() == OTHER_TARIFF => {
            let tariff_id = cart_request.tariff_id;
            let offers = offers(turn, client, cart.subscription_id).await?;
            if offers.iter().any(|o| o.tariff.id == tariff_id) {
                return refused(turn, client, &cart, &err).await;
            }
            let rest = instead(&services, client, cart.subscription_id, tariff_id).await;
            return start(turn, client, &rest).await;
        }
        Err(err) if cart_request.promo_code.is_some() && err.code() != TOO_SOON => {
            notes.push(ui::text(
                c,
                "buy.promo_removed",
                &[("error", Text(&text::user_error(&err)))],
            ));
            turn.session.promo = None;
            let plain = CartRequest {
                promo_code: None,
                ..cart_request.clone()
            };
            match services
                .checkout()
                .asks_phone()
                .quote_in(client.id, &plain, Channel::Bot)
                .await
            {
                Ok(view) => view,
                Err(err) => return refused(turn, client, &cart, &err).await,
            }
        }
        Err(err) => return refused(turn, client, &cart, &err).await,
    };
    mark(turn, client, PurchaseStep::Checkout, cart.tariff_id);
    let offset = services.settings().remna_offset();
    let quote = &view.quote;
    let until = text::date(view.expire_preview, offset);
    let tariff = tariff_name(&services, cart.tariff_id).await;
    let current = view
        .current
        .as_ref()
        .and_then(|current| current.tariff.clone())
        .unwrap_or_else(|| lang::pick("без тарифа", "no plan").to_string());
    let trial = view.current.as_ref().filter(|s| s.trial);
    let trial_name = trial.and_then(|s| s.trial_name.clone());
    let plan_text = ui::text(
        c,
        match (view.kind, trial) {
            (PlanKind::Renewal, _) => "buy.summary_renewal",
            (PlanKind::Change, Some(_)) if trial_name.is_some() => "buy.summary_from_named_trial",
            (PlanKind::Change, Some(_)) => "buy.summary_from_trial",
            (PlanKind::Change, None) => "buy.summary_change",
            (PlanKind::New, _) => "buy.summary_new",
        },
        &[
            ("date", Text(&until)),
            ("tariff", Text(&tariff)),
            ("current", Text(&current)),
            ("variant", Text(trial_name.as_deref().unwrap_or_default())),
        ],
    );
    let (before, after) = match view.kind {
        PlanKind::Change => (plan_text, String::new()),
        PlanKind::New | PlanKind::Renewal => (String::new(), plan_text),
    };
    let skip = skipped(turn, client, &cart).await?;
    let mut lines = Lines::new();
    if let Some(skip) = &skip {
        let heading = tariff_heading(&services, c, &skip.offer.tariff, skip.first.as_ref());
        lines.add(single_info(
            c,
            heading,
            &skip.offer,
            cart.category_renew,
            false,
        ));
        lines.blank();
    }
    lines.add(ui::text(c, "buy.summary_title", &[]));
    lines.add(before);
    for line in &quote.lines {
        lines.add(ui::text(
            c,
            "buy.summary_line",
            &[
                ("label", Text(&line.shown_label())),
                ("amount", Text(&text::money_signed(line.amount))),
            ],
        ));
    }
    if let Some(line) = devices_line(&services, c, client, &cart, view.current.as_ref()).await? {
        lines.add(line);
    }
    let total = text::money_exact(quote.total);
    lines.add(match quote.stars {
        Some(stars) => ui::text(
            c,
            "buy.summary_total_stars",
            &[
                ("total", Text(&total)),
                ("stars", Text(&text::stars(stars.total))),
            ],
        ),
        None => ui::text(c, "buy.summary_total", &[("total", Text(&total))]),
    });
    lines.add(after);
    if let Some(own) = &view.leaves_hidden {
        lines.add(leave_note(c, own));
    } else if skip.is_some()
        && let Some(tariff_id) = cart.tariff_id
    {
        let note = hidden_note(&services, c, client, cart.subscription_id, tariff_id).await?;
        lines.add(note.unwrap_or_default());
    }
    if let Some(leftover) = &view.leftover {
        let traffic = text::traffic(leftover.bytes);
        let date = moment(leftover.until, offset, lang::current());
        lines.add(ui::text(
            c,
            if leftover.burned {
                "buy.leftover_burned"
            } else {
                "buy.leftover_until"
            },
            &[("date", Text(&date)), ("traffic", Text(&traffic))],
        ));
    }
    if let Some(moved) = &view.moved {
        let traffic = text::traffic(moved.bytes);
        let total = text::traffic(moved.total);
        let date = moved.until.map(|at| moment(at, offset, lang::current()));
        let mut vars = vec![("traffic", Text(&traffic)), ("total", Text(&total))];
        if let Some(date) = &date {
            vars.push(("date", Text(date)));
        }
        lines.add(ui::text(
            c,
            if date.is_some() {
                "buy.traffic_moved_until"
            } else {
                "buy.traffic_moved"
            },
            &vars,
        ));
    }
    let mut keyboard = Keyboard::new();
    let offer = view.methods.iter().find_map(|m| m.renewal.as_ref());
    if let Some(offer) = offer {
        if cart.autopay {
            lines.blank();
            lines.add(ui::text(
                c,
                "buy.autopay_on",
                &[("terms", Text(&offer.note))],
            ));
        }
        let (key, data) = if cart.autopay {
            ("buy.btn.autopay_on", "autopay:off")
        } else {
            ("buy.btn.autopay_off", "autopay:on")
        };
        keyboard = keyboard.push(ui::button(c, key, &[], data));
    }
    for method in &view.methods {
        if cart.autopay
            && let Some(offer) = &method.renewal
        {
            keyboard = keyboard.push(ui::button(
                c,
                "buy.btn.method_autopay",
                &[
                    ("method", Text(&method.title)),
                    ("amount", Text(&text::money_exact(offer.amount))),
                ],
                format!(
                    "pay:{}",
                    pay_target(method.provider, Some(RECURRING_METHOD))
                ),
            ));
            continue;
        }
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
                        "pay:{}",
                        pay_target(method.provider, method.method.as_deref())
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
    if view
        .methods
        .iter()
        .any(|m| m.needs_email && m.unavailable.is_none())
    {
        let billing = services.checkout().billing_email(client.id).await?;
        if let (true, Some(email)) = (billing.editable(), billing.receipt.as_deref()) {
            lines.add(ui::text(
                c,
                "buy.email_line",
                &[("email", Text(&mask_email(email)))],
            ));
            keyboard = keyboard.push(ui::button(c, "buy.btn.email_change", &[], "rcpt:sum"));
        }
    }
    if let Some(promotion) = &view.promotion {
        let key = match (
            promotion.code_skipped,
            promotion.applied,
            promotion.personal,
        ) {
            (true, _, false) => Some("buy.promo_beaten"),
            (true, _, true) => Some("buy.promo_beaten_personal"),
            (false, false, false) => Some("buy.promotion_beaten"),
            (false, false, true) => Some("buy.personal_beaten"),
            (false, true, _) => None,
        };
        if let Some(key) = key {
            notes.push(ui::text(c, key, &[("promotion", Text(&promotion.name))]));
        }
    }
    for note in notes {
        lines.add(note);
    }
    if sellable_for(&services, client, &cart).await {
        keyboard = keyboard.push(ui::button(c, "buy.btn.change_devices", &[], "dv"));
    }
    if services.modules().is_enabled(ModuleId::Promo) {
        if turn.session.promo.is_none() {
            let mine = promo::mine(&services.module_context(), client.id, cart.tariff_id).await;
            match mine.map(|code| code.map(|code| code.kind)) {
                Ok(Some(PromoKind::Percent { percent })) => {
                    keyboard = keyboard.push(ui::button(
                        c,
                        "buy.btn.promo_mine",
                        &[("percent", Text(&percent.to_string()))],
                        "mypromo",
                    ));
                }
                Ok(Some(PromoKind::Fixed { amount })) => {
                    keyboard = keyboard.push(ui::button(
                        c,
                        "buy.btn.promo_mine_sum",
                        &[("amount", Text(&text::money_compact(amount)))],
                        "mypromo",
                    ));
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(client = %client.id, error = %err, "личный промокод не найден из-за ошибки");
                }
            }
        }
        keyboard = keyboard.push(match turn.session.promo {
            Some(_) => ui::button(c, "buy.btn.promo_remove", &[], "nopromo"),
            None => ui::button(c, "buy.btn.promo", &[], "promo"),
        });
    }
    let (change, back) = match (skip, cart.tariff_id) {
        (Some(skip), _) => (skip.first.and_then(|renewal| renewal.change(c)), skip.back),
        (None, Some(tariff)) => (None, Some(format!("t:{tariff}"))),
        (None, None) => (None, Some(back_target(&cart))),
    };
    Ok(Screen::new(lines.text())
        .keyboard(
            keyboard
                .push(change)
                .pair(back.and_then(|target| ui::back(c, target)), ui::menu(c)),
        )
        .section(Section::Buy))
}

async fn refused(
    turn: &Turn<'_>,
    client: &Client,
    cart: &Cart,
    err: &ServiceError,
) -> Result<Screen, BotError> {
    let content = turn.content();
    let change = skipped(turn, client, cart)
        .await?
        .and_then(|skip| skip.first)
        .and_then(|renewal| renewal.change(&content));
    Ok(Screen::notice(text::user_error(err)).keyboard(Keyboard::new().push(change)))
}

struct Skipped {
    offer: TariffOffer,
    first: Option<Renewal>,
    back: Option<String>,
}

async fn skipped(
    turn: &Turn<'_>,
    client: &Client,
    cart: &Cart,
) -> Result<Option<Skipped>, BotError> {
    let (Some(tariff_id), Some(period_id)) = (cart.tariff_id, cart.period_id) else {
        return Ok(None);
    };
    let services = turn.services();
    let offers = offers(turn, client, cart.subscription_id).await?;
    let Some(offer) = offers.iter().find(|o| {
        o.tariff.id == tariff_id
            && matches!(o.periods.as_slice(), [only] if only.period_id == period_id)
    }) else {
        return Ok(None);
    };
    if let Next::Devices { .. } =
        next_step(services, client, cart.subscription_id, &offer.tariff).await?
    {
        return Ok(None);
    }
    let renewal = renewing(services, client, cart, &offers)
        .await?
        .filter(|renewal| renewal.holds(tariff_id));
    let back = tariff_back(
        services,
        client,
        cart,
        tariff_id,
        renewal.as_ref(),
        offers.len() == 1,
    )
    .await?;
    Ok(Some(Skipped {
        offer: offer.clone(),
        first: renewal.filter(|renewal| renewal.opens(tariff_id)),
        back,
    }))
}

async fn devices_line(
    services: &Services,
    c: &BotContent,
    client: &Client,
    cart: &Cart,
    current: Option<&CurrentSubscription>,
) -> Result<Option<String>, BotError> {
    let Some(tariff_id) = cart.tariff_id else {
        return Ok(None);
    };
    let tariff = {
        let mut conn = services.store().conn().await?;
        match conn.tariffs().get(tariff_id).await {
            Ok(tariff) => tariff,
            Err(StoreError::NotFound(_)) => return Ok(None),
            Err(err) => return Err(err.into()),
        }
    };
    let target = current
        .map(|current| current.subscription_id)
        .or(cart.subscription_id);
    let tariff = personal(services, client, target, &tariff).await?;
    let devices = devices_for(services, client, target, &tariff).await?;
    let total = devices.choice.total(cart.extra_devices);
    if total == 0 {
        return Ok(None);
    }
    let count = total.to_string();
    Ok(Some(match devices.now.filter(|now| *now > total) {
        Some(now) => ui::text(
            c,
            "buy.summary_devices_fewer",
            &[("count", Text(&count)), ("was", Text(&now.to_string()))],
        ),
        None => ui::text(c, "buy.summary_devices", &[("count", Text(&count))]),
    }))
}

async fn sellable_for(services: &Services, client: &Client, cart: &Cart) -> bool {
    let Some(tariff_id) = cart.tariff_id else {
        return false;
    };
    let tariff = match services.store().conn().await {
        Ok(mut conn) => conn.tariffs().get(tariff_id).await.ok(),
        Err(_) => None,
    };
    let Some(tariff) = tariff else {
        return false;
    };
    personal(services, client, cart.subscription_id, &tariff)
        .await
        .is_ok_and(|tariff| sellable(services, &tariff).is_some())
}

pub fn ask_promo(turn: &mut Turn<'_>) -> Screen {
    turn.session.wait_for(Awaiting::PromoForCart);
    let content = turn.content();
    Screen::new(ui::text(&content, "buy.ask_promo", &[]))
        .keyboard(Keyboard::new().push(ui::cancel(&content, "sum")))
        .section(Section::Buy)
}

pub async fn promo_mine(turn: &mut Turn<'_>, client: &Client) -> Result<Screen, BotError> {
    let tariff = turn.session.cart.as_ref().and_then(|c| c.tariff_id);
    match promo::mine(&turn.services().module_context(), client.id, tariff).await {
        Ok(Some(code)) => turn.session.promo = Some(code.code),
        Ok(None) => {}
        Err(err) => return Ok(Screen::notice(text::user_error(&err.into()))),
    }
    summary(turn, client).await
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
    let tariff = turn.session.cart.as_ref().and_then(|c| c.tariff_id);
    match promo::check(
        &ctx,
        client.id,
        raw,
        Purpose::Check {
            tariff,
            currency: services.settings().currency,
        },
    )
    .await
    {
        Ok(code) if code.is_discount() => {
            turn.session.promo = Some(code.code);
            summary(turn, client).await
        }
        Ok(code) => extras::days_entered(turn, client, code, DaysFrom::Checkout).await,
        Err(PromoError::Rejected(rejection)) => Ok(Screen::new(rejection.message())
            .keyboard(
                Keyboard::new()
                    .push(ui::button(c, "buy.btn.promo_other", &[], "promo"))
                    .push(ui::button(c, "buy.btn.no_promo", &[], "sum")),
            )
            .section(Section::Buy)),
        Err(PromoError::Grant(refusal)) => Ok(Screen::notice(refusal.message)),
        Err(PromoError::Module(err)) => Ok(Screen::notice(text::user_error(&err.into()))),
    }
}

pub(crate) async fn send_gram_widget(
    turn: &Turn<'_>,
    payment_id: Uuid,
    what: &str,
) -> Result<bool, BotError> {
    let services = turn.services();
    let payment = {
        let mut conn = services.store().conn().await?;
        conn.payments().by_public_id(payment_id).await?
    };
    let Some(widget) = gram_wallet::compose(services, &payment, what) else {
        return Ok(false);
    };
    match turn.ctx.api.send_widget(turn.target.chat_id, &widget).await {
        Ok(_) => Ok(true),
        Err(err) => {
            tracing::warn!(error = %err, "виджет оплаты GRAM не отправлен, показываем ссылку");
            Ok(false)
        }
    }
}

pub(crate) fn pay_target(provider: &str, method: Option<&str>) -> String {
    match method {
        Some(code) => format!("{provider}:{code}"),
        None => provider.to_string(),
    }
}

pub(crate) fn split_target(target: &str) -> (&str, Option<&str>) {
    match target.split_once(':') {
        Some((provider, code)) if !code.is_empty() => (provider, Some(code)),
        Some((provider, _)) => (provider, None),
        None => (target, None),
    }
}

pub(crate) fn back_from(turn: &Turn<'_>, target: &str) -> String {
    turn.data
        .as_deref()
        .and_then(|data| data.strip_suffix(target))
        .map(|data| data.trim_end_matches(':').to_string())
        .filter(|data| !data.is_empty())
        .unwrap_or_else(|| "m".to_string())
}

pub(crate) async fn receipt_gate(
    turn: &mut Turn<'_>,
    client: &Client,
    provider: &str,
    method: Option<&str>,
    back: &str,
) -> Result<Option<Screen>, BotError> {
    let services = turn.services().clone();
    let step = services
        .checkout()
        .receipt_step(client.id, provider, method, Channel::Bot)
        .await?;
    if step == ReceiptStep::Ready || (step == ReceiptStep::Choice && turn.no_receipt) {
        return Ok(phone_gate(turn, provider, method, back));
    }
    turn.session.receipt_resume = turn.data.clone();
    turn.session.receipt_back = Some(back.to_string());
    let content = turn.content();
    if step == ReceiptStep::Choice {
        return Ok(Some(
            Screen::new(ui::text(&content, "buy.receipt_ask", &[]))
                .keyboard(
                    Keyboard::new()
                        .push(ui::button(&content, "buy.btn.receipt_no", &[], RECEIPT_NO))
                        .push(ui::button(
                            &content,
                            "buy.btn.receipt_yes",
                            &[],
                            RECEIPT_YES,
                        ))
                        .push(ui::back(&content, back.to_string())),
                )
                .section(Section::Buy),
        ));
    }
    turn.session.wait_for(Awaiting::ReceiptEmail);
    let title = services
        .payments()
        .get(provider)
        .map_or_else(|| provider.to_string(), |p| p.title().to_string());
    Ok(Some(
        Screen::new(ui::text(
            &content,
            "buy.email_ask",
            &[("provider", Text(&title))],
        ))
        .keyboard(Keyboard::new().push(ui::cancel(&content, back.to_string())))
        .section(Section::Buy),
    ))
}

fn phone_gate(
    turn: &mut Turn<'_>,
    provider: &str,
    method: Option<&str>,
    back: &str,
) -> Option<Screen> {
    let needed = turn
        .services()
        .payments()
        .get(provider)
        .is_some_and(|provider| provider.needs_phone(method));
    if !needed || turn.payer_phone.is_some() {
        return None;
    }
    turn.session.receipt_resume = turn.data.clone();
    turn.session.receipt_back = Some(back.to_string());
    Some(phone_prompt(turn, "buy.phone_ask", back.to_string()))
}

fn phone_prompt(turn: &mut Turn<'_>, key: &str, back: String) -> Screen {
    turn.session.wait_for(Awaiting::PayerPhone);
    let content = turn.content();
    let mut lines = Lines::new();
    if turn.secret_left {
        lines.add(ui::text(&content, "buy.phone_left", &[]));
        lines.blank();
    }
    lines.add(ui::text(&content, key, &[]));
    Screen::new(lines.text())
        .keyboard(Keyboard::new().push(ui::cancel(&content, back)))
        .section(Section::Buy)
}

pub async fn payer_phone_entered(
    turn: &mut Turn<'_>,
    client: &Client,
    raw: &str,
) -> Result<Screen, BotError> {
    let Some(phone) = PayerPhone::parse(raw) else {
        let back = turn
            .session
            .receipt_back
            .clone()
            .unwrap_or_else(|| "m".to_string());
        return Ok(phone_prompt(turn, "buy.phone_invalid", back));
    };
    turn.session.receipt_back = None;
    let Some(resume) = turn.session.receipt_resume.take() else {
        return crate::handler::main_menu(turn.ctx, client).await;
    };
    turn.payer_phone = Some(phone);
    let mut screen =
        crate::handler::apart(|| crate::handler::callback(turn, client, &resume)).await?;
    if turn.secret_left && !screen.text.is_empty() {
        let mut lines = Lines::new();
        lines.add(ui::text(&turn.content(), "buy.phone_left", &[]));
        lines.blank();
        lines.add(std::mem::take(&mut screen.text));
        screen.text = lines.text();
    }
    Ok(screen)
}

pub async fn receipt_email_entered(
    turn: &mut Turn<'_>,
    client: &Client,
    raw: &str,
) -> Result<Screen, BotError> {
    let services = turn.services().clone();
    match services
        .clients()
        .set_receipt_email(client.id, raw, Actor::Client(client.id))
        .await
    {
        Ok(_) => {
            turn.session.receipt_back = None;
            match turn.session.receipt_resume.take() {
                Some(data) => {
                    crate::handler::apart(|| crate::handler::callback(turn, client, &data)).await
                }
                None => crate::handler::main_menu(turn.ctx, client).await,
            }
        }
        Err(ServiceError::Rejected { code, .. }) if code == RECEIPT_EMAIL_INVALID => {
            turn.session.wait_for(Awaiting::ReceiptEmail);
            let content = turn.content();
            let back = turn
                .session
                .receipt_back
                .clone()
                .unwrap_or_else(|| "m".to_string());
            Ok(Screen::new(ui::text(&content, "buy.email_invalid", &[]))
                .keyboard(Keyboard::new().push(ui::cancel(&content, back)))
                .section(Section::Buy))
        }
        Err(err) => Err(err.into()),
    }
}

pub async fn receipt_yes(turn: &mut Turn<'_>, client: &Client) -> Result<Screen, BotError> {
    let Some(resume) = turn.session.receipt_resume.clone() else {
        return crate::handler::main_menu(turn.ctx, client).await;
    };
    turn.session.receipt_back = Some(resume.clone());
    turn.session.wait_for(Awaiting::ReceiptEmail);
    let content = turn.content();
    Ok(
        Screen::new(ui::text(&content, "buy.receipt_email_ask", &[]))
            .keyboard(Keyboard::new().push(ui::cancel(&content, resume)))
            .section(Section::Buy),
    )
}

pub async fn receipt_no(turn: &mut Turn<'_>, client: &Client) -> Result<Screen, BotError> {
    turn.session.receipt_back = None;
    let Some(resume) = turn.session.receipt_resume.take() else {
        return crate::handler::main_menu(turn.ctx, client).await;
    };
    turn.no_receipt = true;
    crate::handler::apart(|| crate::handler::callback(turn, client, &resume)).await
}

pub async fn change_receipt_email(
    turn: &mut Turn<'_>,
    _client: &Client,
    back: &str,
) -> Result<Screen, BotError> {
    let back = if back.is_empty() { "sum" } else { back };
    turn.session.receipt_resume = Some(back.to_string());
    turn.session.receipt_back = Some(back.to_string());
    turn.session.wait_for(Awaiting::ReceiptEmail);
    let content = turn.content();
    Ok(Screen::new(ui::text(&content, "buy.email_change_ask", &[]))
        .keyboard(Keyboard::new().push(ui::cancel(&content, back.to_string())))
        .section(Section::Buy))
}

pub async fn autopay(
    turn: &mut Turn<'_>,
    client: &Client,
    state: &str,
) -> Result<Screen, BotError> {
    if let Some(cart) = turn.session.cart.as_mut() {
        cart.autopay = state == "on";
    }
    summary(turn, client).await
}

pub async fn pay(turn: &mut Turn<'_>, client: &Client, target: &str) -> Result<Screen, BotError> {
    let (provider, method) = split_target(target);
    let Some(cart) = turn.session.cart.clone() else {
        return start(turn, client, "").await;
    };
    let Some(cart_request) = request(&cart, turn.session.promo.clone()) else {
        return open(turn, client).await;
    };
    let ticked = turn
        .services()
        .payments()
        .get(provider)
        .is_some_and(|p| p.renewal_opt_in().is_some());
    if method == Some(RECURRING_METHOD) && ticked && !cart.autopay {
        return summary(turn, client).await;
    }
    if let Some(screen) = receipt_gate(turn, client, provider, method, "sum").await? {
        return Ok(screen);
    }
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let result = services
        .checkout()
        .no_receipt(turn.no_receipt)
        .payer_phone(turn.payer_phone.clone())
        .start_with_receipt(
            client.id,
            &CheckoutRequest {
                cart: cart_request,
                provider: provider.to_string(),
                method: method.map(str::to_string),
                channel: Channel::Bot,
                return_url: None,
            },
            None,
        )
        .await;
    match result {
        Ok(receipt) => {
            turn.session.cart = None;
            turn.session.promo_spent();
            let result = receipt.result;
            let (details, what) =
                Details::subscription(&content, receipt.amount, &receipt.tariff, receipt.devices);
            if let CheckoutResult::Redirect { payment_id, .. } = &result
                && provider == providers::GRAM
                && send_gram_widget(turn, *payment_id, &what).await?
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
