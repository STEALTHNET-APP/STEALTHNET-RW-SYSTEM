use crate::handler::Screen;
use crate::telegram::Keyboard;
use crate::text;
use crate::ui::{self, Html, Text};
use sn_domain::bot_content::Section;
use sn_domain::money::Amount;
use sn_domain::tariff::TariffSnapshot;
use sn_services::bot_content::BotContent;
use sn_services::checkout::CheckoutResult;

pub(crate) struct Details {
    total: String,
    pub traffic: Option<String>,
    pub devices: Option<u32>,
}

impl Details {
    pub fn new(amount: Amount) -> Self {
        Self {
            total: text::amount(amount),
            traffic: None,
            devices: None,
        }
    }

    pub fn subscription(
        c: &BotContent,
        amount: Amount,
        tariff: &TariffSnapshot,
        devices: u32,
    ) -> (Self, String) {
        let details = Self {
            total: text::amount(amount),
            traffic: Some(text::volume(tariff.traffic.limit_bytes)),
            devices: Some(devices),
        };
        let what = details.render(
            c,
            "pay.what_tariff",
            &[
                ("tariff", Text(&tariff.name)),
                ("term", Text(&text::term(tariff.days))),
            ],
        );
        (details, what)
    }

    pub fn render(&self, c: &BotContent, key: &str, vars: ui::Vars<'_, '_>) -> String {
        let template = c.content.template(key);
        if !["{total}", "{traffic}", "{devices}"]
            .iter()
            .any(|token| template.contains(token))
        {
            return ui::text(c, key, vars);
        }
        let devices = self.devices.map(|n| n.to_string());
        let mut fields = vec![
            ("total", Some(Text(&self.total))),
            ("traffic", self.traffic.as_deref().map(Text)),
            ("devices", devices.as_deref().map(Text)),
        ];
        fields.extend(vars.iter().map(|(k, v)| (*k, Some(v.clone()))));
        // Don't drop the amount, description or payment link if they share a
        // line with a field that doesn't apply to this purchase.
        let message = if self.traffic.is_some() && self.devices.is_some() {
            c.content.lines(key, &fields)
        } else {
            let adjusted = template
                .lines()
                .map(|line| {
                    let mut line = line.to_owned();
                    if ["{total}", "{what}", "{url}", "{tariff}", "{term}"]
                        .iter()
                        .any(|key| line.contains(key))
                    {
                        if self.traffic.is_none() {
                            line = line.replace("{traffic}", "");
                        }
                        if self.devices.is_none() {
                            line = line.replace("{devices}", "");
                        }
                    }
                    line
                })
                .collect::<Vec<_>>()
                .join("\n");
            sn_domain::bot_content::fill_lines(&adjusted, &fields)
        };
        if message.trim().is_empty() {
            return self.total.clone();
        }
        message
    }

    pub fn screen(&self, c: &BotContent, result: &CheckoutResult, what: &str) -> Screen {
        match result {
            CheckoutResult::Redirect { pay_url, .. } if pay_url.starts_with("http") => {
                Screen::new(self.render(c, "pay.ready", &[("what", Html(what))]))
                    .keyboard(
                        Keyboard::new()
                            .push(ui::link(c, "pay.btn.pay", &[], pay_url.clone()))
                            .push(ui::menu(c)),
                    )
                    .section(Section::Payment)
            }
            CheckoutResult::Redirect { pay_url, .. } => Screen::notice(self.render(
                c,
                "pay.link",
                &[("what", Html(what)), ("url", Text(pay_url))],
            ))
            .section(Section::Payment),
            CheckoutResult::Completed { .. } => {
                Screen::new(self.render(c, "pay.balance_done", &[]))
                    .keyboard(
                        Keyboard::new()
                            .push(ui::button(c, "common.btn.subscription", &[], "subs"))
                            .push(ui::menu(c)),
                    )
                    .section(Section::Payment)
                    .in_app()
            }
        }
    }
}
