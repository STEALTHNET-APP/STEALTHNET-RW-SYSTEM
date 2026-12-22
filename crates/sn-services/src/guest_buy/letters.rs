use super::*;
use crate::mail_letters::LettersOps;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LetterOutcome {
    Done,
    Refused,
    Wait(String),
}

fn login_path(token: &str) -> String {
    format!("/buy/enter#{token}")
}

pub(super) fn amount_in(amount: Amount, locale: Locale) -> String {
    match amount.as_money() {
        Some(money) => format::money_in(money, locale),
        None => format!("{} {}", amount.minor, amount.currency.code()),
    }
}

impl GuestBuy<'_> {
    async fn mint_login(&self, purchase: &GuestPurchase) -> ServiceResult<Option<String>> {
        let (token, hash) = new_token();
        let expires_at = self.services.now() + Duration::days(LOGIN_DAYS);
        let mut conn = self.services.store().conn().await?;
        Ok(conn
            .guest_purchases()
            .set_login(purchase.id, &hash, expires_at)
            .await?
            .then(|| login_path(&token)))
    }

    pub async fn reminder_link(&self, client_id: ClientId) -> ServiceResult<Option<String>> {
        let purchase = {
            let mut conn = self.services.store().conn().await?;
            conn.guest_purchases().by_client(client_id).await?
        };
        let Some(purchase) = purchase.filter(GuestPurchase::is_open) else {
            return Ok(None);
        };
        if purchase
            .login_expires_at
            .is_some_and(|at| at > self.services.now())
        {
            return Ok(Some("/buy/resend".into()));
        }
        self.mint_login(&purchase).await
    }

    pub async fn send_letter(
        &self,
        purchase_id: i64,
        note: GuestNote,
    ) -> ServiceResult<LetterOutcome> {
        let (purchase, order, locale) = {
            let mut conn = self.services.store().conn().await?;
            let purchase = match conn.guest_purchases().get(purchase_id).await {
                Ok(purchase) => purchase,
                Err(StoreError::NotFound(_)) => return Ok(LetterOutcome::Done),
                Err(err) => return Err(err.into()),
            };
            let Some(order_id) = purchase.order_id else {
                return Ok(LetterOutcome::Done);
            };
            let order = conn.orders().get(order_id).await?;
            let client = conn.clients().get(purchase.client_id).await?;
            if client.is_blocked() && note == GuestNote::Key {
                return Ok(LetterOutcome::Done);
            }
            (purchase, order, client.locale)
        };
        let Some(email) = purchase.email.clone().filter(|_| purchase.is_open()) else {
            return Ok(LetterOutcome::Done);
        };
        let locale = self.services.locale_of(locale);
        let number = order.id.to_string();
        let (id, values) = match note {
            GuestNote::Refund { amount } => (
                LetterId::GuestRefund,
                Values::new()
                    .with("order", number)
                    .with("amount", amount_in(amount, locale)),
            ),
            GuestNote::Key => {
                if order.status == OrderStatus::Refunded {
                    return Ok(LetterOutcome::Done);
                }
                let Some(found) = self.delivered_subscription(&order).await? else {
                    return Ok(LetterOutcome::Wait("ключ подписки ещё не готов".into()));
                };
                let known = {
                    let mut conn = self.services.store().conn().await?;
                    conn.clients()
                        .find_by_identity(IdentityKind::Email, &email)
                        .await?
                        .is_some()
                };
                let (id, login) = if known {
                    (LetterId::GuestKeyKnown, "/cabinet".to_string())
                } else {
                    let Some(login) = self.mint_login(&purchase).await? else {
                        return Ok(LetterOutcome::Done);
                    };
                    (LetterId::GuestKey, login)
                };
                let paid = {
                    let mut conn = self.services.store().conn().await?;
                    conn.payments()
                        .for_order(order.id)
                        .await?
                        .into_iter()
                        .find(|payment| payment.status.is_paid_like())
                        .map_or_else(|| order.quote.total.into(), |payment| payment.amount)
                };
                let open = self
                    .services
                    .device_links()
                    .issue(found.id, LinkSource::Email)
                    .await?;
                let offset = self.services.settings().remna_offset();
                let values = Values::new()
                    .maybe("tariff", order.snapshot.as_ref().map(|s| s.name.clone()))
                    .maybe(
                        "date",
                        found.expire_at.map(|at| {
                            format::date_in(at.with_timezone(&offset).date_naive(), locale)
                        }),
                    )
                    .with("url", found.url)
                    .with("order", number)
                    .with("amount", amount_in(paid, locale))
                    .with(MAIN_LINK, open.path)
                    .with(LOGIN_LINK, login);
                (id, values)
            }
        };
        let sent = lang::scope(
            locale,
            LettersOps::new(self.services).send(id, &email, values),
        )
        .await;
        if note != GuestNote::Key {
            return match sent {
                Ok(()) => Ok(LetterOutcome::Done),
                Err(ServiceError::Rejected {
                    code: "mail.address",
                    ..
                }) => Ok(LetterOutcome::Refused),
                Err(err) => Err(err),
            };
        }
        let now = self.services.now();
        let mut conn = self.services.store().conn().await?;
        match sent {
            Ok(()) => {
                conn.guest_purchases()
                    .letter_done(purchase.id, &email, Ok(now))
                    .await?;
                Ok(LetterOutcome::Done)
            }
            Err(err) => {
                let reason = err.to_string();
                conn.guest_purchases()
                    .letter_done(purchase.id, &email, Err(&reason))
                    .await?;
                if matches!(
                    &err,
                    ServiceError::Rejected {
                        code: "mail.address",
                        ..
                    }
                ) {
                    return Ok(LetterOutcome::Refused);
                }
                Err(err)
            }
        }
    }
}
