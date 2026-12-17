use crate::account::{not_found, subscription};
use crate::handler::{Screen, Turn, tariff_name};
use crate::telegram::Keyboard;
use crate::ui::{self, Html, Text};
use crate::{BotError, text};
use sn_domain::bot_content::{Section, TEXT_MAX, clip_markup, sanitize_markup};
use sn_domain::client::Client;
use sn_domain::ids::SubscriptionId;
use sn_domain::lang;
use sn_domain::subscription::Subscription;
use sn_services::{Actor, Services};
use sn_store::Db;

pub const OPEN: &str = "loc";

pub async fn text_of(services: &Services, sub: &Subscription) -> Result<Option<String>, BotError> {
    let Some(tariff) = sub.tariff_id else {
        return Ok(None);
    };
    let mut conn = services.store().conn().await?;
    let texts = conn.settings().tariff_texts_of(tariff).await?;
    Ok(texts.locations.shown(lang::current()).map(str::to_string))
}

pub async fn screen(turn: &mut Turn<'_>, client: &Client, id: i64) -> Result<Screen, BotError> {
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let view = match services
        .subscriptions()
        .view(SubscriptionId(id), Actor::Client(client.id), false)
        .await
    {
        Ok(view) => view,
        Err(err) if not_found(&err) => {
            return Ok(
                Screen::notice(ui::text(c, "sub.not_found", &[])).section(Section::Subscription)
            );
        }
        Err(err) => return Ok(Screen::notice(text::user_error(&err))),
    };
    let Some(locations) = text_of(&services, &view.subscription).await? else {
        return subscription(turn, client, id).await;
    };
    let name = tariff_name(&services, view.subscription.tariff_id).await;
    let message = ui::text(
        c,
        "sub.locations",
        &[
            ("locations", Html(&sanitize_markup(&locations))),
            ("tariff", Text(&name)),
        ],
    );
    Ok(Screen::new(clip_markup(&message, TEXT_MAX))
        .keyboard(Keyboard::new().pair(ui::back(c, format!("sub:{id}")), ui::menu(c)))
        .section(Section::Subscription))
}
