use super::*;
use crate::Actor;
use crate::renewals::{self, CancelSource, Link, LinkStatus, title_of};
use sn_domain::ids::{PeriodId, SubscriptionId};
use sn_domain::order::{NewOrder, OrderChannel, PurchaseIntent};
use sn_domain::payment::{NewPayment, ProviderId, RENEWAL_METHOD};
use sn_domain::pricing::{QuoteRequest, quote};
use sn_domain::subscription::Subscription;
use sn_domain::tariff::{Tariff, TariffSnapshot};
use sn_payments::RenewalEvent;

pub(crate) const UNKNOWN_RENEWAL: &str = "продление подписки, которой нет в панели";
pub const RENEWAL_CREDITED: &str = "Зачислено автоматически: списание провело автопродление";

fn renewal_order(
    link: &Link,
    subscription: &Subscription,
    mut tariff: Tariff,
    amount: Money,
) -> ServiceResult<NewOrder> {
    let days = u32::try_from(link.days).unwrap_or(30).max(1);
    let wanted = link.period_id.map(PeriodId);
    tariff.on_sale = true;
    let index = tariff
        .periods
        .iter()
        .position(|p| Some(p.id) == wanted)
        .or_else(|| {
            let near =
                tariff.nearest_period(&tariff.periods, days, subscription.autorenew.period_id)?;
            tariff.periods.iter().position(|p| p.id == near.id)
        })
        .ok_or_else(|| ServiceError::rejected("renewal.no_period", "у тарифа нет сроков"))?;
    {
        let period = &mut tariff.periods[index];
        period.days = days;
        period.active = true;
        period.prices.set(amount.currency, Some(amount.minor));
    }
    let period = tariff.periods[index].clone();
    let quote = quote(&QuoteRequest {
        currency: amount.currency,
        tariff: &tariff,
        period_id: period.id,
        extra_devices: 0,
        sell_extra_devices: false,
        adjustments: &[],
        promotion: None,
        personal: None,
    })?;
    Ok(NewOrder {
        client_id: subscription.client_id,
        subscription_id: Some(subscription.id),
        kind: OrderKind::Renewal,
        intent: PurchaseIntent::Subscription {
            tariff_id: tariff.id,
            period_id: period.id,
            extra_devices: 0,
            target: Some(subscription.id),
        },
        quote,
        snapshot: Some(TariffSnapshot {
            max_extra_devices: 0,
            ..tariff.snapshot(&period)
        }),
    })
}

impl PaymentInbox<'_> {
    async fn renewal_target(
        &self,
        tx: &mut Tx,
        link: &Link,
    ) -> ServiceResult<Option<(Subscription, Tariff)>> {
        let id = match link.subscription_id {
            Some(id) => Some(SubscriptionId(id)),
            None => {
                let Some(first) = link.first_payment_id else {
                    return Ok(None);
                };
                let first = tx.payments().get(PaymentId(first)).await?;
                tx.orders().get(first.order_id).await?.subscription_id
            }
        };
        let Some(id) = id else {
            return Ok(None);
        };
        let subscription = match tx.subscriptions().get(id).await {
            Ok(subscription) => subscription,
            Err(StoreError::NotFound(_)) => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        if subscription.client_id.0 != link.client_id || subscription.ended_at.is_some() {
            return Ok(None);
        }
        let Some(tariff_id) = subscription.tariff_id else {
            return Ok(None);
        };
        if link.tariff_id.is_some_and(|t| t != tariff_id.0) {
            return Ok(None);
        }
        match tx.tariffs().get(tariff_id).await {
            Ok(tariff) => Ok(Some((subscription, tariff))),
            Err(StoreError::NotFound(_)) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn record_renewal(
        &self,
        tx: &mut Tx,
        shop: Shop<'_>,
        link: &Link,
        order: NewOrder,
        amount: Money,
        renewal: &RenewalRef,
        charged_at: DateTime<Utc>,
        found: bool,
    ) -> ServiceResult<AcceptResult> {
        let provider = shop.provider;
        let created = tx.orders().create(&order).await?;
        tx.orders()
            .set_channel(created.id, OrderChannel::Autorenew)
            .await?;
        let payment = tx
            .payments()
            .create(&NewPayment {
                order_id: created.id,
                client_id: created.client_id,
                provider: ProviderId::from(provider),
                till: link.shop().till,
                method: Some(RENEWAL_METHOD.into()),
                amount: amount.into(),
                expires_at: None,
            })
            .await?;
        let ctx = self.services.module_context();
        self.services
            .modules()
            .order_created(&ctx, tx, &created, &payment)
            .await?;
        renewals::record_charge(
            tx,
            link.id,
            payment.id,
            created.id,
            &renewals::ChargeNote {
                external_id: &renewal.txid,
                first: false,
                at: charged_at,
                next: renewal.next_charge_at,
                found,
            },
        )
        .await?;
        renewals::note_charge(
            tx,
            link,
            link.cycle(self.services),
            charged_at,
            renewal.next_charge_at,
            self.services.now(),
        )
        .await?;
        self.settle_paid(tx, payment, Some(&renewal.txid), None)
            .await
    }

    pub(super) async fn accept_renewal(
        &self,
        shop: Shop<'_>,
        renewal: &RenewalRef,
        outcome: &WebhookOutcome,
    ) -> ServiceResult<AcceptResult> {
        self.accept_charge(shop, renewal, outcome, false).await
    }

    pub(crate) async fn accept_found(
        &self,
        shop: Shop<'_>,
        renewal: &RenewalRef,
        amount: Amount,
    ) -> ServiceResult<AcceptResult> {
        let outcome = WebhookOutcome {
            event_key: format!("found:{}", renewal.txid),
            payment: Some(PaymentRef::Renewal(renewal.clone())),
            provider_txid: Some(renewal.txid.clone()),
            status: ProviderStatus::Paid,
            amount: Some(amount),
            saved_method: None,
            reply: sn_payments::WebhookReply::ok(),
            signal: None,
        };
        self.accept_charge(shop, renewal, &outcome, true).await
    }

    async fn claimable(&self, shop: Shop<'_>, renewal: &RenewalRef) -> ServiceResult<Option<u32>> {
        let provider = shop.provider;
        let waiting: Option<i64> = {
            let mut conn = self.services.store().conn().await?;
            if conn
                .payments()
                .by_provider_txid(shop, &renewal.txid)
                .await?
                .is_some()
            {
                return Ok(None);
            }
            sqlx::query_scalar(
                "SELECT ps.id FROM provider_subscriptions ps WHERE ps.provider = $1 \
                 AND lower(ps.external_id) = lower($2) AND ps.till = $3 AND EXISTS (SELECT 1 FROM \
                 provider_subscription_charges c WHERE c.provider_subscription_id = ps.id AND c.found)",
            )
            .bind(provider)
            .bind(renewal.series.trim())
            .bind(shop.till.number())
            .fetch_optional(conn.conn())
            .await?
        };
        if waiting.is_none() {
            return Ok(None);
        }
        let registry = self.services.payments();
        let Some(found) = registry.get(provider) else {
            return Ok(None);
        };
        let state = found
            .fetch_renewal(&registry.config(shop), &renewal.series)
            .await?;
        Ok(state.paid_count)
    }

    async fn claim(
        &self,
        tx: &mut Tx,
        link: &Link,
        paid: u32,
        txid: &str,
    ) -> ServiceResult<Option<PaymentId>> {
        let recorded: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM provider_subscription_charges WHERE provider_subscription_id = $1",
        )
        .bind(link.id)
        .fetch_one(tx.conn())
        .await?;
        if i64::from(paid) > recorded {
            return Ok(None);
        }
        let waiting: Option<(i64, i64, String)> = sqlx::query_as(
            "SELECT id, payment_id, external_id FROM provider_subscription_charges \
             WHERE provider_subscription_id = $1 AND found ORDER BY charged_at, id LIMIT 1 FOR UPDATE",
        )
        .bind(link.id)
        .fetch_optional(tx.conn())
        .await?;
        let Some((charge, payment, placeholder)) = waiting else {
            return Ok(None);
        };
        sqlx::query(
            "UPDATE provider_subscription_charges SET external_id = $2, found = false WHERE id = $1",
        )
        .bind(charge)
        .bind(txid)
        .execute(tx.conn())
        .await?;
        tx.payments()
            .replace_txid(PaymentId(payment), &placeholder, txid)
            .await?;
        renewals::audit(
            tx,
            Actor::System,
            "subscription.renewal_charge_confirmed",
            link,
            serde_json::json!({ "charge": txid, "found_as": placeholder, "payment_id": payment }),
        )
        .await?;
        Ok(Some(PaymentId(payment)))
    }

    async fn first_charge(
        &self,
        tx: &mut Tx,
        shop: Shop<'_>,
        link: &Link,
        renewal: &RenewalRef,
        amount: Amount,
        found: bool,
    ) -> ServiceResult<AcceptResult> {
        let Some(first) = link.first_payment_id else {
            return Ok(AcceptResult::Ignored {
                reason: "у подписки платёжной системы нет первого платежа".into(),
            });
        };
        let payment = tx.payments().lock(PaymentId(first)).await?;
        if payment.provider.as_str() != shop.provider {
            return Err(ServiceError::rejected(
                "payment.provider_mismatch",
                "платёж выставлен другой платёжной системой",
            ));
        }
        if payment.till != shop.till {
            return Err(tills::other_till(payment.till, shop.till));
        }
        let check = check_paid_amount(payment.amount, Some(amount));
        if !check.accepts() {
            tracing::warn!(payment = %payment.id, ?check, "сумма первого списания не сошлась");
            return Err(ServiceError::rejected(
                "payment.amount_mismatch",
                format!("сумма не сошлась: {check:?}"),
            ));
        }
        if let Some(known) = payment.provider_txid.clone()
            && known != renewal.txid
        {
            tx.payments()
                .replace_txid(payment.id, &known, &renewal.txid)
                .await?;
        }
        let payment = tx.payments().lock(payment.id).await?;
        let result = self
            .settle_paid(tx, payment, Some(&renewal.txid), None)
            .await?;
        let now = self.services.now();
        let paid_at = renewal.charged_at.unwrap_or(now);
        let next = renewals::told_next(renewal.next_charge_at, link.cycle(self.services), paid_at);
        sqlx::query(
            "UPDATE provider_subscription_charges SET found = $2, next_charge_at = $3 \
             WHERE provider_subscription_id = $1 AND first",
        )
        .bind(link.id)
        .bind(found)
        .bind(next)
        .execute(tx.conn())
        .await?;
        if let Some(next) = next {
            sqlx::query(
                "UPDATE provider_subscriptions SET next_charge_at = $2, \
                 check_at = CASE WHEN status = 'cancelling' THEN check_at ELSE $3 END, updated_at = now() \
                 WHERE id = $1 AND status IN ('active', 'cancelling')",
            )
            .bind(link.id)
            .bind(next)
            .bind(renewals::next_check(next, now))
            .execute(tx.conn())
            .await?;
        }
        Ok(result)
    }

    async fn accept_charge(
        &self,
        shop: Shop<'_>,
        renewal: &RenewalRef,
        outcome: &WebhookOutcome,
        found: bool,
    ) -> ServiceResult<AcceptResult> {
        let provider = shop.provider;
        let charged = outcome.amount.ok_or_else(|| {
            ServiceError::rejected(
                "payment.amount_mismatch",
                "провайдер не подтвердил сумму продления",
            )
        })?;
        let amount = charged.as_money().ok_or_else(|| {
            ServiceError::rejected(
                "payment.amount_mismatch",
                "провайдер не подтвердил сумму продления",
            )
        })?;
        let paid_count = if found {
            None
        } else {
            self.claimable(shop, renewal).await?
        };
        let now = self.services.now();
        let charged_at = renewal.charged_at.unwrap_or(now);
        let title = title_of(self.services, provider);
        let shown = format::money_exact(amount);
        let mut tx = self.services.store().begin().await?;
        let Some(link) =
            renewals::lock_series(&mut tx, shop, &renewal.series, renewal.alias.as_deref()).await?
        else {
            tx.payment_notices()
                .record(&NewPaymentNotice {
                    provider: provider.to_string(),
                    event_key: shop.event_key(&outcome.event_key),
                    kind: NoticeKind::ManualCredit,
                    payment_id: None,
                    client_id: None,
                    amount: Some(amount.into()),
                    text: clip(
                        &format!(
                            "{title} списала {shown} за продление подписки №{}, которой нет в панели. \
                             Найдите клиента по почте в кабинете {title} и зачислите деньги вручную",
                            renewal.series
                        ),
                        NOTICE_TEXT_LIMIT,
                    ),
                })
                .await?;
            tx.commit().await?;
            return Ok(AcceptResult::Ignored {
                reason: UNKNOWN_RENEWAL.into(),
            });
        };
        if let Some(existing) = tx.payments().by_provider_txid(shop, &renewal.txid).await? {
            return Ok(AcceptResult::AlreadyApplied {
                payment_id: existing.id,
            });
        }
        let first_by_renewal = self
            .services
            .payments()
            .get(provider)
            .is_some_and(|p| p.first_charge_is_renewal());
        if link.status() == LinkStatus::Pending && first_by_renewal {
            let result = self
                .first_charge(&mut tx, shop, &link, renewal, charged, found)
                .await?;
            if matches!(result, AcceptResult::Accepted { .. }) {
                for key in [
                    renewals::opt_in::unclear_key(&link.external_id),
                    outcome.event_key.clone(),
                ] {
                    tx.payment_notices()
                        .close_credit_event(
                            provider,
                            &shop.event_key(&key),
                            None,
                            RENEWAL_CREDITED,
                            now,
                        )
                        .await?;
                }
            }
            tx.commit().await?;
            return Ok(result);
        }
        if let Some(paid) = paid_count
            && let Some(payment_id) = self.claim(&mut tx, &link, paid, &renewal.txid).await?
        {
            tx.commit().await?;
            return Ok(AcceptResult::AlreadyApplied { payment_id });
        }
        let amount = match link.amount() {
            Some(price) if price.currency == amount.currency && amount.minor > price.minor => price,
            _ => amount,
        };
        let shown = format::money_exact(amount);
        let service = self.services.settings().currency;
        if link.amount().map(|a| a.currency) != Some(amount.currency)
            || amount.currency != service
            || amount.minor <= 0
        {
            renewals::notice(
                &mut tx,
                &link,
                format!("renewal_currency:{}", renewal.txid),
                NoticeKind::ManualCredit,
                Some(amount.into()),
                format!(
                    "{title} списала {shown} за продление, но валюта не совпала с валютой сервиса или подписки. \
                     Подписка не продлена: продлите её или зачислите деньги вручную"
                ),
            )
            .await?;
            tx.commit().await?;
            return Ok(AcceptResult::Ignored {
                reason: "валюта продления не совпала".into(),
            });
        }
        let last = renewals::last_charge(&mut tx, link.id).await?;
        let cycle = link.cycle(self.services);
        if renewals::quick_repeat(last, charged_at, cycle) {
            renewals::notice(
                &mut tx,
                &link,
                format!("renewal_repeat:{}", renewal.txid),
                NoticeKind::ManualCredit,
                Some(amount.into()),
                format!(
                    "{title} прислала второе списание {shown} по одной подписке меньше чем через {} \
                     после прошлого (№{}). Подписка не продлена автоматически: сверьте списание в кабинете {title} \
                     и продлите подписку или зачислите деньги вручную",
                    renewals::window_text(renewals::repeat_window(cycle)),
                    renewal.txid
                ),
            )
            .await?;
            tx.commit().await?;
            return Ok(AcceptResult::Ignored {
                reason: "второе списание раньше обычного ждёт проверки".into(),
            });
        }
        let after_off = !link.status().live();
        let result = match self.renewal_target(&mut tx, &link).await? {
            Some((subscription, tariff)) => {
                let order = renewal_order(&link, &subscription, tariff, amount)?;
                let result = self
                    .record_renewal(
                        &mut tx, shop, &link, order, amount, renewal, charged_at, found,
                    )
                    .await?;
                if after_off && let AcceptResult::Accepted { payment_id, .. } = &result {
                    renewals::notify(
                        &mut tx,
                        link.client_id,
                        crate::autorenew::CHARGED_AFTER_OFF_TEMPLATE,
                        serde_json::json!({
                            "subscription_id": subscription.id,
                            "payment_id": payment_id,
                            "amount": shown,
                        }),
                    )
                    .await?;
                }
                result
            }
            None => {
                let gone = tx.clients().is_deleted(ClientId(link.client_id)).await?;
                let order = buyer::topup_order(ClientId(link.client_id), amount)?;
                let result = self
                    .record_renewal(
                        &mut tx, shop, &link, order, amount, renewal, charged_at, found,
                    )
                    .await?;
                if !gone {
                    renewals::notice(
                        &mut tx,
                        &link,
                        format!("renewal_balance:{}", renewal.txid),
                        NoticeKind::ManualCredit,
                        Some(amount.into()),
                        format!(
                            "{title} списала {shown} за продление, но подписки в панели уже нет или у неё другой тариф. \
                             Деньги зачислены на баланс клиента, автопродление в {title} отменяется"
                        ),
                    )
                    .await?;
                }
                renewals::request_cancel(&mut tx, &link, CancelSource::Gone, Actor::System, now)
                    .await?;
                result
            }
        };
        if matches!(result, AcceptResult::Accepted { .. }) {
            tx.payment_notices()
                .close_credit_event(
                    provider,
                    &shop.event_key(&outcome.event_key),
                    None,
                    RENEWAL_CREDITED,
                    now,
                )
                .await?;
        }
        tx.commit().await?;
        Ok(result)
    }

    pub(super) async fn renewal_after_refund(&self, result: &AcceptResult) {
        let payment = match result {
            AcceptResult::Accepted { payment_id, .. }
            | AcceptResult::AlreadyApplied { payment_id }
            | AcceptResult::StatusChanged { payment_id, .. } => *payment_id,
            AcceptResult::Ignored { .. } => return,
        };
        if let Err(err) = self.services.renewals().check_soon(payment).await {
            tracing::warn!(payment = %payment, error = %err, "сверка автопродления после возврата не назначена");
        }
    }

    pub(super) async fn accept_renewal_event(
        &self,
        shop: Shop<'_>,
        event: &RenewalEvent,
    ) -> ServiceResult<AcceptResult> {
        let now = self.services.now();
        let missing = || AcceptResult::Ignored {
            reason: "подписки платёжной системы нет в панели".into(),
        };
        let (id, status, until) = {
            let mut conn = self.services.store().conn().await?;
            match event {
                RenewalEvent::Failed { series, .. } => (
                    renewals::series_of_contract(&mut conn, shop, series).await?,
                    LinkStatus::Failed,
                    None,
                ),
                RenewalEvent::Cancelled {
                    contract, until, ..
                } => (
                    renewals::series_of_contract(&mut conn, shop, contract).await?,
                    LinkStatus::Cancelled,
                    *until,
                ),
                RenewalEvent::Activated { series, .. } | RenewalEvent::PastDue { series } => (
                    renewals::series_of_contract(&mut conn, shop, series).await?,
                    LinkStatus::Active,
                    None,
                ),
            }
        };
        let Some(id) = id else {
            return Ok(missing());
        };
        let mut tx = self.services.store().begin().await?;
        let Some(link) = renewals::lock_link(&mut tx, id).await? else {
            return Ok(missing());
        };
        match event {
            RenewalEvent::Activated { alias, .. } => {
                if alias.is_some() {
                    sqlx::query(
                        "UPDATE provider_subscriptions SET alias = $2, \
                         activated_at = COALESCE(activated_at, $3), updated_at = now() WHERE id = $1",
                    )
                    .bind(link.id)
                    .bind(alias.as_deref())
                    .bind(now)
                    .execute(tx.conn())
                    .await?;
                }
                let soon = now + Duration::minutes(renewals::ACTIVATED_CHECK_MINUTES);
                let updated = sqlx::query(
                    "UPDATE provider_subscriptions SET check_at = $2, updated_at = now() \
                     WHERE id = $1 AND status = 'pending' AND (check_at IS NULL OR check_at > $2)",
                )
                .bind(link.id)
                .bind(soon)
                .execute(tx.conn())
                .await?;
                tx.commit().await?;
                return Ok(AcceptResult::Ignored {
                    reason: if updated.rows_affected() > 0 {
                        "подписка подтверждена, ждём первое списание".into()
                    } else {
                        "подтверждение подписки уже учтено".into()
                    },
                });
            }
            RenewalEvent::PastDue { .. } => {
                let marked = renewals::mark_past_due(self.services, &mut tx, &link, now).await?;
                tx.commit().await?;
                return Ok(AcceptResult::Ignored {
                    reason: if marked {
                        "списание не прошло, клиент предупреждён".into()
                    } else {
                        "неудачное списание уже учтено".into()
                    },
                });
            }
            RenewalEvent::Failed { .. } | RenewalEvent::Cancelled { .. } => {}
        }
        let closed = renewals::close(
            self.services,
            &mut tx,
            &link,
            renewals::Closing {
                status,
                source: Some(CancelSource::Provider),
                actor: Actor::System,
                until,
                now,
            },
        )
        .await?;
        tx.commit().await?;
        Ok(AcceptResult::Ignored {
            reason: match (closed, status) {
                (true, LinkStatus::Failed) => "автопродление закрыто: списание не прошло".into(),
                (true, _) => "автопродление отменено".into(),
                (false, _) => "автопродление уже закрыто".into(),
            },
        })
    }
}
