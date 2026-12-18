use super::*;
use sn_domain::ids::SubscriptionId;

impl AutoRenew<'_> {
    pub(super) async fn upcoming_notices(
        &self,
        now: DateTime<Utc>,
        page: i64,
    ) -> ServiceResult<()> {
        let settings = self.services.settings().autorenew;
        if settings.notice_hours_before == 0 {
            return Ok(());
        }
        let charge = Duration::days(i64::from(settings.charge_days_before));
        let since = now + charge;
        let until = since + Duration::hours(i64::from(settings.notice_hours_before));
        let mut cursor = None;
        loop {
            let upcoming = {
                let mut conn = self.services.store().conn().await?;
                conn.subscriptions()
                    .autorenew_window(until, since, cursor, page, true)
                    .await?
            };
            for sub in &upcoming {
                if let Some(end) = sub.mirror.expire_at
                    && let Err(err) = self.enqueue_upcoming(sub, end, end - charge, now).await
                {
                    tracing::warn!(subscription = %sub.id, error = %err, "предупреждение об автосписании не создано");
                }
            }
            match upcoming.last().and_then(DueCursor::of) {
                Some(next) if i64::try_from(upcoming.len()).unwrap_or(i64::MAX) >= page => {
                    cursor = Some(next)
                }
                _ => break,
            }
        }
        Ok(())
    }

    async fn enqueue_upcoming(
        &self,
        sub: &Subscription,
        end: DateTime<Utc>,
        charge_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> ServiceResult<()> {
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::AutoRenew, sub.id.0).await?;
        let current = tx.subscriptions().lock(sub.id).await?;
        let Some(tariff) = current.tariff_id else {
            return Ok(());
        };
        if !current.autorenew.enabled
            || current.ended_at.is_some()
            || current.client_id != sub.client_id
            || current.mirror.expire_at != Some(end)
            || current.mirror.status == Some(SubscriptionStatus::Disabled)
            || tx.clients().get(current.client_id).await?.is_blocked()
            || crate::grace::open(&mut tx, current.id).await?.is_some()
            || crate::renewals::live_link(&mut tx, current.id)
                .await?
                .is_some()
            || tx
                .client_tariff_blocks()
                .find(current.client_id, tariff)
                .await?
                .is_some()
            || tx.autorenew().attempts(current.id, &cycle_key(end)).await? > 0
            || self.unfinished(&mut tx, &current).await?.is_some()
        {
            return Ok(());
        }
        let key = format!("{}:{}", current.id, end.timestamp());
        if !tx
            .autorenew()
            .mark_notified(current.client_id, "autorenew_upcoming", &key)
            .await?
        {
            return Ok(());
        }
        let (order, amount) = self.price(&mut tx, &current, charge_at).await?;
        if amount.minor == 0 || charge_at <= now.max(self.services.now()) {
            return Ok(());
        }
        let balance = tx
            .ledger()
            .balance(current.client_id, Wallet::Main, amount.currency)
            .await?;
        let balance_off = !self.services.payments().balance_enabled();
        if balance_off
            && balance.minor < amount.minor
            && self.saved_card(&mut tx, current.client_id).await?.is_none()
        {
            return Ok(());
        }
        tx.jobs()
            .enqueue(
                &JobPayload::Notify {
                    client_id: current.client_id,
                    template: "autorenew_upcoming".into(),
                    params: serde_json::json!({
                        "subscription_id": current.id,
                        "tariff_id": tariff,
                        "tariff": order.snapshot.as_ref().map(|s| &s.name),
                        "expire_at": end,
                        "date": charge_at,
                        "amount": amount,
                        "balance": balance,
                        "balance_off": balance_off,
                    }),
                },
                None,
            )
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// A delayed Telegram job may outlive the subscription or its first charge.
    pub async fn notice_current(
        &self,
        client: ClientId,
        params: &serde_json::Value,
    ) -> ServiceResult<bool> {
        let Some(id) = params["subscription_id"].as_i64() else {
            return Ok(false);
        };
        let Some(charge) = params["date"]
            .as_str()
            .and_then(|s| s.parse::<DateTime<Utc>>().ok())
        else {
            return Ok(false);
        };
        let settings = self.services.settings().autorenew;
        let now = self.services.now();
        if settings.notice_hours_before == 0
            || now >= charge
            || charge > now + Duration::hours(i64::from(settings.notice_hours_before))
        {
            return Ok(false);
        }
        let mut conn = self.services.store().conn().await?;
        let sub = match conn.subscriptions().get(SubscriptionId(id)).await {
            Ok(sub) => sub,
            Err(sn_store::StoreError::NotFound(_)) => return Ok(false),
            Err(err) => return Err(err.into()),
        };
        Ok(sub.client_id == client
            && sub.tariff_id.is_some_and(|id| params["tariff_id"] == id.0)
            && sub.ended_at.is_none()
            && sub.autorenew.enabled
            && sub.mirror.status != Some(SubscriptionStatus::Disabled)
            && sub.mirror.expire_at
                == Some(charge + Duration::days(i64::from(settings.charge_days_before)))
            && crate::renewals::live_link(&mut conn, sub.id)
                .await?
                .is_none())
    }
}
