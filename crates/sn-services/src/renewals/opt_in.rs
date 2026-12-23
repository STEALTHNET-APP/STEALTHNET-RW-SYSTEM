use super::*;
use sn_domain::order::OrderChannel;
use sn_payments::RenewalOffer;

pub const UPCOMING_TEMPLATE: &str = "renewal.upcoming";
const UPCOMING_KIND: &str = "renewal_upcoming";
const UPCOMING_HOURS: i64 = 24;
const FRESH_CHARGE_DAYS: i64 = 3;
const SILENT_MINUTES: i64 = 60;

pub(crate) fn consent_text(amount: Money, every: &str) -> String {
    let amount = format::money_exact(amount);
    match lang::current() {
        Locale::En => format!(
            "{amount} now and {every} until you turn it off. You can turn it off in your account or in the bot, and the paid time stays."
        ),
        Locale::Ru => format!(
            "{amount} сейчас и {every}, пока не отключите. Отключить можно в кабинете и в боте, оплаченный срок сохранится."
        ),
    }
}

pub(crate) fn offer(amount: Money, every: &str) -> RenewalOffer {
    let every = sn_payments::english::shown(every);
    RenewalOffer {
        amount,
        note: consent_text(amount, &every),
        every,
    }
}

pub(crate) fn unclear_key(external: &str) -> String {
    format!("renewal_unclear:{external}")
}

pub(crate) struct Consent {
    pub channel: OrderChannel,
    pub text: String,
}

pub(crate) fn consent_for(
    services: &Services,
    provider: &str,
    channel: OrderChannel,
    recurring: &serde_json::Value,
) -> Option<Consent> {
    services.payments().get(provider)?.renewal_opt_in()?;
    let currency = Currency::parse(recurring.get("currency")?.as_str()?).ok()?;
    let amount = Money::new(recurring.get("amount")?.as_i64()?, currency);
    let every = sn_payments::english::shown(recurring.get("every")?.as_str()?);
    Some(Consent {
        channel,
        text: consent_text(amount, &every),
    })
}

impl Renewals<'_> {
    fn opt_in(&self, link: &Link) -> bool {
        self.provider(&link.provider)
            .is_some_and(|p| p.renewal_opt_in().is_some())
    }

    pub(super) async fn learn(
        &self,
        link: &Link,
        state: &RenewalState,
        now: DateTime<Utc>,
    ) -> ServiceResult<Option<DateTime<Utc>>> {
        let started = matches!(state.status, RenewalStatus::Active | RenewalStatus::PastDue)
            .then_some(link.activated_at.unwrap_or(now));
        if state.alias.is_none() || (link.alias == state.alias && link.activated_at.is_some()) {
            return Ok(link.activated_at.or(started));
        }
        let mut conn = self.services.store().conn().await?;
        sqlx::query(
            "UPDATE provider_subscriptions SET alias = $2, activated_at = COALESCE(activated_at, $3), \
             updated_at = now() WHERE id = $1",
        )
        .bind(link.id)
        .bind(state.alias.as_deref())
        .bind(started)
        .execute(conn.conn())
        .await?;
        Ok(link.activated_at.or(started))
    }

    pub(super) async fn note_silent(
        &self,
        link: &Link,
        activated: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> ServiceResult<()> {
        if !self.opt_in(link)
            || activated.is_none_or(|at| now - at < Duration::minutes(SILENT_MINUTES))
        {
            return Ok(());
        }
        let title = title_of(self.services, &link.provider);
        let mut conn = self.services.store().conn().await?;
        notice(
            &mut conn,
            link,
            unclear_key(&link.external_id),
            NoticeKind::ManualCredit,
            link.amount().map(Amount::from),
            format!(
                "Клиент подтвердил автопродление в {title}, но отдельного первого списания {title} не показывает, \
                 поэтому подписка не выдана. Сверьте платёж в кабинете {title}: если деньги списаны, \
                 зачислите его вручную"
            ),
        )
        .await
    }

    pub(super) async fn drop_unconfirmed(&self, link: &Link) -> ServiceResult<bool> {
        if !self.opt_in(link) {
            return Ok(true);
        }
        let Some(provider) = self.provider(&link.provider) else {
            return Ok(true);
        };
        let config = self.services.payments().config(&link.provider);
        let Err(err) = provider
            .cancel_renewal(&config, &link.external_id, &link.email)
            .await
        else {
            return Ok(true);
        };
        let now = self.services.now();
        let mut conn = self.services.store().conn().await?;
        if refusal_is_transient(&err) {
            sqlx::query(
                "UPDATE provider_subscriptions SET check_at = $2, updated_at = now() WHERE id = $1",
            )
            .bind(link.id)
            .bind(now + Duration::minutes(PENDING_RECHECK_MINUTES))
            .execute(conn.conn())
            .await?;
            return Ok(false);
        }
        let title = title_of(self.services, &link.provider);
        notice(
            &mut conn,
            link,
            format!("renewal_cancel_refused:{}", link.external_id),
            NoticeKind::ManualCredit,
            None,
            format!(
                "Клиент начал оформлять автопродление и не закончил, а {title} не отменила оформление: {err}. \
                 Отмените подписку в кабинете {title}, чтобы она не начала списывать"
            ),
        )
        .await?;
        Ok(true)
    }

    pub(super) async fn remind(&self, now: DateTime<Utc>) -> ServiceResult<usize> {
        let providers: Vec<String> = self
            .services
            .payments()
            .providers()
            .iter()
            .filter(|p| p.renewal_opt_in().is_some())
            .map(|p| p.id().to_string())
            .collect();
        if providers.is_empty() {
            return Ok(0);
        }
        let due: Vec<(i64, i64)> = {
            let mut conn = self.services.store().conn().await?;
            sqlx::query_as(
                "SELECT ps.id, (SELECT count(*) FROM provider_subscription_charges c \
                 WHERE c.provider_subscription_id = ps.id) AS charges \
                 FROM provider_subscriptions ps WHERE ps.provider = ANY($1) AND ps.status = 'active' \
                 AND ps.past_due_at IS NULL AND ps.subscription_id IS NOT NULL \
                 AND ps.next_charge_at > $2 AND ps.next_charge_at <= $3 \
                 AND NOT EXISTS (SELECT 1 FROM provider_subscription_charges c \
                 WHERE c.provider_subscription_id = ps.id AND c.charged_at > $4) \
                 AND NOT EXISTS (SELECT 1 FROM notifications_sent n WHERE n.client_id = ps.client_id \
                 AND n.kind = $5 AND n.cycle_key = ps.id || ':' || (SELECT count(*) \
                 FROM provider_subscription_charges c WHERE c.provider_subscription_id = ps.id)) \
                 ORDER BY ps.next_charge_at, ps.id LIMIT $6",
            )
            .bind(&providers)
            .bind(now)
            .bind(now + Duration::hours(UPCOMING_HOURS))
            .bind(now - Duration::days(FRESH_CHARGE_DAYS))
            .bind(UPCOMING_KIND)
            .bind(SWEEP_BATCH)
            .fetch_all(conn.conn())
            .await?
        };
        let mut sent = 0;
        for (id, charges) in due {
            let mut tx = self.services.store().begin().await?;
            let Some(link) = lock_link(&mut tx, id).await? else {
                continue;
            };
            let Some((next, amount)) = link.next_charge_at.zip(link.amount()) else {
                continue;
            };
            if link.status() != LinkStatus::Active
                || !tx
                    .autorenew()
                    .mark_notified(
                        ClientId(link.client_id),
                        UPCOMING_KIND,
                        &format!("{id}:{charges}"),
                    )
                    .await?
            {
                continue;
            }
            let tariff = match link.tariff_id {
                Some(tariff) => tx
                    .tariffs()
                    .get(sn_domain::ids::TariffId(tariff))
                    .await
                    .ok()
                    .map(|t| t.name),
                None => None,
            };
            notify(
                &mut tx,
                link.client_id,
                UPCOMING_TEMPLATE,
                serde_json::json!({
                    "subscription_id": link.subscription_id,
                    "renewal_id": link.id,
                    "tariff": tariff.unwrap_or_else(|| link.name.clone()),
                    "date": next,
                    "amount": amount,
                    "provider": link.provider,
                    "provider_title": title_of(self.services, &link.provider),
                }),
            )
            .await?;
            tx.commit().await?;
            sent += 1;
        }
        Ok(sent)
    }

    pub async fn upcoming_current(
        &self,
        client: ClientId,
        params: &serde_json::Value,
    ) -> ServiceResult<bool> {
        let Some(id) = params["renewal_id"].as_i64() else {
            return Ok(true);
        };
        let mut conn = self.services.store().conn().await?;
        let now = self.services.now();
        Ok(link_by_id(&mut conn, id).await?.is_some_and(|link| {
            link.client_id == client.0
                && link.status() == LinkStatus::Active
                && link.past_due_at.is_none()
                && link
                    .next_charge_at
                    .is_some_and(|at| at > now && at <= now + Duration::hours(UPCOMING_HOURS + 1))
        }))
    }
}
