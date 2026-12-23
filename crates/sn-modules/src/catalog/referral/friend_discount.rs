use super::{ensure_code, link_by_start_param, store, tell_joined};
use crate::catalog::{antibot, db_now, installation_currency, start_param};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use chrono::{DateTime, Duration, FixedOffset, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::client::Locale;
use sn_domain::client_discount::ClientDiscountDraft;
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::promotion::{PERCENT_MAX, PERCENT_MIN, PromotionTerms, until_text};
use sn_domain::{format, lang};
use sn_store::{
    ActorKind, AuditEntry, Db, DiscountSource, LockSpace, NewClientDiscount, StoreError,
    StoreResult, Tx, audit_entity, discount_live, referral_audit,
};

pub const PAYMENTS_MAX: u32 = 100;
pub const DAYS_MAX: u32 = 3_650;
pub const REVOKED_AUDIT: &str = "client.discount_revoked";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendDiscount {
    pub percent: u8,
    #[serde(default)]
    pub payments: Option<u32>,
    #[serde(default)]
    pub days: Option<u32>,
    #[serde(default)]
    pub ends_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FriendView {
    #[serde(flatten)]
    pub terms: FriendDiscount,
    pub until: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InvitationOffer {
    pub percent: u8,
    pub left: Option<u32>,
    pub ends_at: Option<DateTime<Utc>>,
    pub until: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Applied {
    pub granted: u64,
    pub changed: u64,
    pub revoked: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct PercentChoice {
    pub personal: Option<u8>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct TermsChange {
    #[serde(default)]
    pub percent: Option<PercentChoice>,
    #[serde(default)]
    pub friend: Option<FriendDiscount>,
    #[serde(default)]
    pub apply_invited: bool,
}

type FriendRow = (Option<i16>, Option<i32>, Option<i32>, Option<DateTime<Utc>>);

fn number(value: Option<i32>) -> Option<u32> {
    value.and_then(|n| u32::try_from(n).ok())
}

fn whole(value: Option<u32>) -> Option<i32> {
    value.and_then(|n| i32::try_from(n).ok())
}

impl FriendDiscount {
    pub(super) fn from_row(row: FriendRow) -> Option<Self> {
        let (percent, payments, days, ends_at) = row;
        Some(FriendDiscount {
            percent: percent.and_then(|p| u8::try_from(p).ok())?,
            payments: number(payments),
            days: number(days),
            ends_at,
        })
    }

    pub fn checked(self, now: DateTime<Utc>) -> Result<Self, String> {
        if !(PERCENT_MIN..=PERCENT_MAX).contains(&self.percent) {
            return Err(format!(
                "Скидка приглашённым — от {PERCENT_MIN} до {PERCENT_MAX} %"
            ));
        }
        if self
            .payments
            .is_some_and(|n| !(1..=PAYMENTS_MAX).contains(&n))
        {
            return Err(format!("Число оплат — от 1 до {PAYMENTS_MAX}"));
        }
        if self.days.is_some_and(|n| !(1..=DAYS_MAX).contains(&n)) {
            return Err(format!("Срок скидки — от 1 до {DAYS_MAX} дней"));
        }
        if self.days.is_some() && self.ends_at.is_some() {
            return Err("Выберите одно: число дней или дату".into());
        }
        if self.ends_at.is_some_and(|end| end <= now) {
            return Err("Дата окончания скидки уже прошла".into());
        }
        Ok(self)
    }

    pub fn ends_for(&self, joined: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match self.days {
            Some(days) => Some(joined + Duration::days(i64::from(days))),
            None => self.ends_at,
        }
    }

    pub fn view(self, offset: FixedOffset, now: DateTime<Utc>) -> FriendView {
        FriendView {
            until: self
                .ends_at
                .map(|end| until_text(end, offset, lang::current(), now)),
            terms: self,
        }
    }

    pub fn label(&self, offset: FixedOffset, now: DateTime<Utc>, locale: Locale) -> String {
        let until = self.ends_at.map(|end| until_text(end, offset, locale, now));
        self.words(until.as_deref(), locale)
    }

    fn words(&self, until: Option<&str>, locale: Locale) -> String {
        let mut text = share_label(self.percent, self.payments, locale);
        if let Some(days) = self.days {
            let days = format::days_in(days, locale);
            text.push_str(&match locale {
                Locale::Ru => format!(", {days} с регистрации"),
                Locale::En => format!(", {days} after signing up"),
            });
        }
        if let Some(until) = until {
            text.push_str(", ");
            text.push_str(until);
        }
        text
    }
}

impl FriendView {
    pub fn label(&self) -> String {
        self.terms.words(self.until.as_deref(), lang::current())
    }
}

fn share_label(percent: u8, payments: Option<u32>, locale: Locale) -> String {
    match (payments, locale) {
        (None, Locale::Ru) => format!("{percent}% на все оплаты подписки"),
        (None, Locale::En) => format!("{percent}% off every subscription payment"),
        (Some(1), Locale::Ru) => format!("{percent}% на первую оплату подписки"),
        (Some(1), Locale::En) => format!("{percent}% off the first subscription payment"),
        (Some(n), Locale::Ru) => format!(
            "{percent}% на первые {} подписки",
            format::count_in(
                u64::from(n),
                locale,
                ["оплату", "оплаты", "оплат"],
                ["", ""]
            )
        ),
        (Some(n), Locale::En) => {
            format!("{percent}% off the first {n} subscription payments")
        }
    }
}

impl InvitationOffer {
    pub fn label(&self) -> String {
        let locale = lang::current();
        let percent = self.percent;
        let mut text = match (self.left, locale) {
            (None, Locale::Ru) => format!("{percent}% на все оплаты подписки"),
            (None, Locale::En) => format!("{percent}% off every subscription payment"),
            (Some(n), Locale::Ru) => format!(
                "{percent}% ещё на {} подписки",
                format::count_in(
                    u64::from(n),
                    locale,
                    ["оплату", "оплаты", "оплат"],
                    ["", ""]
                )
            ),
            (Some(1), Locale::En) => format!("{percent}% off one more subscription payment"),
            (Some(n), Locale::En) => format!("{percent}% off {n} more subscription payments"),
        };
        if let Some(until) = &self.until {
            text.push_str(", ");
            text.push_str(until);
        }
        text
    }
}

pub async fn friend_discount(
    db: &mut impl Db,
    partner: ClientId,
) -> StoreResult<Option<FriendDiscount>> {
    let row: Option<FriendRow> = sqlx::query_as(
        "SELECT friend_percent, friend_payments, friend_days, friend_until \
         FROM referral_codes WHERE client_id = $1",
    )
    .bind(partner.0)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.and_then(FriendDiscount::from_row))
}

async fn replace(
    tx: &mut Tx,
    partner: ClientId,
    next: Option<FriendDiscount>,
) -> StoreResult<Option<FriendDiscount>> {
    let before: FriendRow = sqlx::query_as(
        "SELECT friend_percent, friend_payments, friend_days, friend_until \
         FROM referral_codes WHERE client_id = $1 FOR UPDATE",
    )
    .bind(partner.0)
    .fetch_one(tx.conn())
    .await?;
    sqlx::query(
        "UPDATE referral_codes SET friend_percent = $2, friend_payments = $3, friend_days = $4, friend_until = $5 \
         WHERE client_id = $1",
    )
    .bind(partner.0)
    .bind(next.map(|d| i16::from(d.percent)))
    .bind(next.and_then(|d| whole(d.payments)))
    .bind(next.and_then(|d| whole(d.days)))
    .bind(next.and_then(|d| d.ends_at))
    .execute(tx.conn())
    .await?;
    Ok(FriendDiscount::from_row(before))
}

const BOUGHT: &str = "q.status IN ('paid', 'partially_refunded') AND w.kind IN ('new', 'renewal', 'change') \
     AND (q.amount_minor > 0 OR w.intent ->> 'type' = 'imported')";

async fn never_bought(db: &mut impl Db, client: ClientId) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT NOT EXISTS (SELECT 1 FROM payments q JOIN orders w ON w.id = q.order_id \
         WHERE q.client_id = $1 AND {BOUGHT})"
    ))
    .bind(client.0)
    .fetch_one(db.conn())
    .await?)
}

pub(super) async fn grant(tx: &mut Tx, partner: ClientId, friend: ClientId) -> StoreResult<bool> {
    let row: Option<FriendRow> = sqlx::query_as(
        "SELECT r.friend_percent, r.friend_payments, r.friend_days, r.friend_until \
         FROM referral_codes r JOIN clients c ON c.id = r.client_id \
         WHERE r.client_id = $1 AND c.status <> 'blocked' AND c.deleted_at IS NULL FOR SHARE OF r",
    )
    .bind(partner.0)
    .fetch_optional(tx.conn())
    .await?;
    let Some(terms) = row.and_then(FriendDiscount::from_row) else {
        return Ok(false);
    };
    let now = db_now(tx).await?;
    let joined = tx.clients().get(friend).await?.created_at;
    let ends_at = terms.ends_for(joined);
    if ends_at.is_some_and(|end| end <= now) {
        return Ok(false);
    }
    tx.lock(LockSpace::Client, friend.0).await?;
    let held: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM client_discounts \
         WHERE client_id = $1 AND invited_by IS NOT NULL AND revoked_at IS NULL)",
    )
    .bind(friend.0)
    .fetch_one(tx.conn())
    .await?;
    if held {
        return Ok(false);
    }
    tx.client_discounts()
        .create(&NewClientDiscount {
            client_id: friend,
            draft: &ClientDiscountDraft {
                percent: terms.percent,
                once: terms.payments == Some(1),
                payments: terms.payments.filter(|n| *n > 1),
                tariff_ids: Vec::new(),
                ends_at,
                reason: None,
            },
            source: DiscountSource::Invitation,
            invited_by: Some(partner),
            request_id: None,
            created_by: None,
        })
        .await?;
    Ok(true)
}

async fn revoke(
    tx: &mut Tx,
    friend: ClientId,
    by: Option<AdminId>,
    reason: &str,
) -> StoreResult<bool> {
    tx.lock(LockSpace::Client, friend.0).await?;
    let id: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM client_discounts \
         WHERE client_id = $1 AND invited_by IS NOT NULL AND revoked_at IS NULL",
    )
    .bind(friend.0)
    .fetch_optional(tx.conn())
    .await?;
    let Some(id) = id else {
        return Ok(false);
    };
    let Some(record) = tx.client_discounts().revoke(id, by).await? else {
        return Ok(false);
    };
    tx.audit()
        .record(&AuditEntry {
            actor_kind: match by {
                Some(_) => ActorKind::Admin,
                None => ActorKind::System,
            },
            actor_id: by.map(|id| id.0),
            action: REVOKED_AUDIT.into(),
            entity_kind: Some(audit_entity::CLIENT.into()),
            entity_id: Some(friend.0),
            details: serde_json::json!({
                "discount_id": record.discount.id,
                "percent": record.discount.percent,
                "once": record.discount.once,
                "payments": record.discount.payments,
                "invitation": true,
                "reason": reason,
            }),
            ip: None,
        })
        .await?;
    Ok(true)
}

pub async fn reassigned(
    tx: &mut Tx,
    friend: ClientId,
    partner: Option<ClientId>,
    admin: Option<AdminId>,
) -> StoreResult<()> {
    revoke(tx, friend, admin, "Пригласивший изменён").await?;
    if let Some(partner) = partner
        && never_bought(tx, friend).await?
    {
        grant(tx, partner, friend).await?;
    }
    Ok(())
}

pub(super) async fn check(ctx: &ModuleContext, friend: ClientId) -> Result<bool, ModuleError> {
    let offset = ctx.core.core_settings().remna_offset();
    {
        let mut conn = ctx.store.conn().await?;
        if invitation(&mut conn, friend, offset).await?.is_none() {
            return Ok(true);
        }
    }
    if antibot::referral_counts_now(ctx, friend).await? {
        return Ok(true);
    }
    let mut tx = ctx.store.begin().await?;
    let revoked = revoke(&mut tx, friend, None, "Антибот не засчитал приглашение").await?;
    tx.commit().await?;
    if revoked {
        tracing::info!(client = %friend, "скидка по приглашению отозвана: антибот не засчитал приглашение");
    }
    Ok(false)
}

pub async fn finish_joining(ctx: &ModuleContext, client: ClientId) -> Result<bool, ModuleError> {
    let param: Option<Option<String>> = {
        let mut conn = ctx.store.conn().await?;
        sqlx::query_scalar(
            "SELECT payload ->> 'start_param' FROM domain_events \
             WHERE client_id = $1 AND kind = 'client_registered' AND dispatched_at IS NULL \
             AND EXISTS (SELECT 1 FROM referral_codes WHERE friend_percent IS NOT NULL) \
             ORDER BY id DESC LIMIT 1",
        )
        .bind(client.0)
        .fetch_optional(conn.conn())
        .await
        .map_err(StoreError::from)?
    };
    let Some(param) = param
        .flatten()
        .filter(|param| start_param::referral_code(param).is_some())
    else {
        return Ok(false);
    };
    join(ctx, client, &param).await
}

pub(super) async fn join(
    ctx: &ModuleContext,
    client: ClientId,
    param: &str,
) -> Result<bool, ModuleError> {
    if !link_by_start_param(ctx, client, param).await? {
        return Ok(false);
    }
    if let Err(err) = tell_joined(ctx, client).await {
        tracing::warn!(error = %err, "уведомление о новом реферале не поставлено");
    }
    Ok(true)
}

pub async fn invitation(
    db: &mut impl Db,
    client: ClientId,
    offset: FixedOffset,
) -> StoreResult<Option<InvitationOffer>> {
    let now = db_now(db).await?;
    let id: Option<i64> = sqlx::query_scalar(&format!(
        "SELECT d.id FROM client_discounts d \
         WHERE d.client_id = $1 AND d.invited_by IS NOT NULL AND {}",
        discount_live("d", "$2")
    ))
    .bind(client.0)
    .bind(now)
    .fetch_optional(db.conn())
    .await?;
    let Some(id) = id else {
        return Ok(None);
    };
    let Some(record) = db.client_discounts().find(id).await? else {
        return Ok(None);
    };
    let usage = db.client_discounts().usage(id, now, &[]).await?;
    Ok(Some(InvitationOffer {
        percent: record.discount.percent,
        left: record
            .discount
            .limit()
            .map(|limit| limit.saturating_sub(usage.used).max(1)),
        ends_at: record.discount.ends_at,
        until: record
            .discount
            .ends_at
            .map(|end| until_text(end, offset, lang::current(), now)),
    }))
}

pub async fn newcomer_terms(db: &mut impl Db, code: &str) -> StoreResult<Option<PromotionTerms>> {
    let Some(partner) = store::owner_of_code(db, code).await? else {
        return Ok(None);
    };
    if super::rewards::blocked(db, partner).await? {
        return Ok(None);
    }
    let now = db_now(db).await?;
    Ok(friend_discount(db, partner)
        .await?
        .filter(|terms| terms.ends_at.is_none_or(|end| end > now))
        .map(|terms| {
            sn_domain::client_discount::ClientDiscount {
                percent: terms.percent,
                payments: terms.payments,
                invitation: true,
                ends_at: terms.ends_for(now),
                ..Default::default()
            }
            .terms()
        }))
}

async fn apply(
    tx: &mut Tx,
    partner: ClientId,
    terms: Option<FriendDiscount>,
    admin: AdminId,
) -> StoreResult<Applied> {
    let Some(terms) = terms else {
        let revoked = sqlx::query(
            "UPDATE client_discounts SET revoked_at = now(), revoked_by = $2 \
             WHERE invited_by = $1 AND revoked_at IS NULL",
        )
        .bind(partner.0)
        .bind(admin.0)
        .execute(tx.conn())
        .await?
        .rows_affected();
        return Ok(Applied {
            revoked,
            ..Applied::default()
        });
    };
    let friends = format!(
        "WITH friends AS ( \
             SELECT l.client_id, d.id AS discount_id, \
                 CASE WHEN $4::int IS NULL THEN $5::timestamptz ELSE c.created_at + make_interval(days => $4) END AS ends_at, \
                 $3::int - (SELECT count(DISTINCT w.id) FROM payments q JOIN orders w ON w.id = q.order_id \
                     WHERE q.client_id = l.client_id AND {BOUGHT} \
                     AND COALESCE(q.paid_at, q.created_at) < COALESCE(d.created_at, now()))::int AS payments \
             FROM referral_links l JOIN clients c ON c.id = l.client_id AND c.deleted_at IS NULL \
             LEFT JOIN client_discounts d ON d.client_id = l.client_id AND d.invited_by IS NOT NULL \
                 AND d.revoked_at IS NULL \
             WHERE l.referrer_id = $1)"
    );
    let revoke = format!(
        "{friends} UPDATE client_discounts d SET revoked_at = now(), revoked_by = $6 FROM friends f \
         WHERE d.id = f.discount_id AND f.payments <= 0 AND $2::smallint IS NOT NULL"
    );
    let change = format!(
        "{friends} UPDATE client_discounts d SET percent = $2, once = COALESCE(f.payments = 1, false), \
             payments = CASE WHEN f.payments > 1 THEN f.payments END, ends_at = f.ends_at \
         FROM friends f WHERE d.id = f.discount_id AND (f.payments IS NULL OR f.payments > 0) \
         AND $6::bigint IS NOT NULL"
    );
    let grant = format!(
        "{friends} INSERT INTO client_discounts (client_id, percent, once, payments, ends_at, source, invited_by, created_by) \
         SELECT f.client_id, $2, COALESCE(f.payments = 1, false), CASE WHEN f.payments > 1 THEN f.payments END, \
             f.ends_at, 'module', $1, $6 \
         FROM friends f WHERE f.discount_id IS NULL AND (f.payments IS NULL OR f.payments > 0) \
         AND (f.ends_at IS NULL OR f.ends_at > now()) \
         AND NOT EXISTS (SELECT 1 FROM antibot_marks m WHERE m.client_id = f.client_id \
             AND m.cleared_at IS NULL AND m.reasons ?| ARRAY['self_invite', 'mass_invites']) \
         AND (NOT EXISTS (SELECT 1 FROM client_discounts o WHERE o.client_id = f.client_id \
                 AND o.invited_by IS NOT NULL AND o.revoked_at IS NOT NULL AND o.revoked_by IS NULL) \
             OR EXISTS (SELECT 1 FROM antibot_marks m WHERE m.client_id = f.client_id AND m.cleared_at IS NOT NULL)) \
         ON CONFLICT DO NOTHING"
    );
    let mut done = [0_u64; 3];
    for (slot, sql) in done.iter_mut().zip([revoke, change, grant]) {
        *slot = sqlx::query(&sql)
            .bind(partner.0)
            .bind(i16::from(terms.percent))
            .bind(whole(terms.payments))
            .bind(whole(terms.days))
            .bind(terms.ends_at)
            .bind(admin.0)
            .execute(tx.conn())
            .await?
            .rows_affected();
    }
    let [revoked, changed, granted] = done;
    Ok(Applied {
        granted,
        changed,
        revoked,
    })
}

pub async fn set_terms(
    ctx: &ModuleContext,
    partner: ClientId,
    change: &TermsChange,
    admin: AdminId,
) -> Result<(Option<store::Referrer>, Applied), ModuleError> {
    let offset = ctx.core.core_settings().remna_offset();
    let mut tx = ctx.store.begin().await?;
    let now = db_now(&mut tx).await?;
    if change.apply_invited {
        tx.lock(LockSpace::Referrals, 0).await?;
    }
    tx.clients().get(partner).await?;
    ensure_code(&mut tx, partner).await?;
    if let Some(choice) = change.percent {
        super::change_percent(&mut tx, partner, choice.personal, admin).await?;
    }
    let before = replace(&mut tx, partner, change.friend).await?;
    if let Some(friend) = change.friend
        && (before != Some(friend) || change.apply_invited)
    {
        friend.checked(now).map_err(ModuleError::Invalid)?;
    }
    let applied = if change.apply_invited {
        apply(&mut tx, partner, change.friend, admin).await?
    } else {
        Applied::default()
    };
    if before != change.friend || change.apply_invited {
        let label =
            |terms: Option<FriendDiscount>| terms.map(|terms| terms.label(offset, now, Locale::Ru));
        tx.audit()
            .record(&AuditEntry {
                actor_kind: ActorKind::Admin,
                actor_id: Some(admin.0),
                action: referral_audit::FRIENDS_CHANGED.into(),
                entity_kind: Some(audit_entity::CLIENT.into()),
                entity_id: Some(partner.0),
                details: serde_json::json!({
                    "from": label(before),
                    "to": label(change.friend),
                    "invited": change.apply_invited,
                    "granted": applied.granted,
                    "changed": applied.changed,
                    "revoked": applied.revoked,
                }),
                ip: None,
            })
            .await?;
    }
    tx.commit().await?;
    let mut conn = ctx.store.conn().await?;
    let currency = installation_currency(&mut conn).await?;
    Ok((
        store::referrer(&mut conn, partner, currency, offset).await?,
        applied,
    ))
}
