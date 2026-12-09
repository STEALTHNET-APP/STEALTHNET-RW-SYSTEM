use crate::catalog::prize::DAYS_MAX;
use crate::error::ModuleError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::client::Locale;
use sn_domain::format;
use sn_domain::ids::{AdminId, PaymentId, PeriodId, SquadId, TariffId};
use sn_domain::tariff::Tariff;
use sn_domain::traffic::{GIB, TrafficPolicy, TrafficReset};
use sn_store::{ActorKind, AuditEntry, Db, StoreError, StoreResult, Tx};
use sqlx::types::Json;

pub const DAYS_DEFAULT: u32 = 30;
pub const PLAN_DAYS_MAX: u32 = 3_650;
pub const NAME_MAX: usize = 100;
pub const DEVICES_MAX: u32 = 100;
pub const TRAFFIC_GB_MAX: u32 = 1_000_000;
pub const MODEL_AUDIT: &str = "referral.model";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Model {
    #[default]
    Percent,
    Gift,
}

impl Model {
    pub const fn as_str(self) -> &'static str {
        match self {
            Model::Percent => "percent",
            Model::Gift => "gift",
        }
    }

    fn parse(value: &str) -> StoreResult<Self> {
        match value {
            "percent" => Ok(Model::Percent),
            "gift" => Ok(Model::Gift),
            other => Err(StoreError::Decode(format!("модель рефералов: {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Gift {
    Days {
        days: u32,
    },
    Tariff {
        tariff_id: TariffId,
        name: String,
        days: u32,
    },
    Custom {
        name: String,
        days: u32,
        devices: u32,
        traffic_gb: Option<u32>,
        traffic_reset: TrafficReset,
        squads: Vec<SquadId>,
    },
}

impl Default for Gift {
    fn default() -> Self {
        Gift::Days { days: DAYS_DEFAULT }
    }
}

impl Gift {
    pub const fn kind(&self) -> &'static str {
        match self {
            Gift::Days { .. } => "days",
            Gift::Tariff { .. } => "tariff",
            Gift::Custom { .. } => "custom",
        }
    }

    pub const fn days(&self) -> u32 {
        match self {
            Gift::Days { days } | Gift::Tariff { days, .. } | Gift::Custom { days, .. } => *days,
        }
    }

    pub fn plan(&self) -> Option<&str> {
        match self {
            Gift::Days { .. } => None,
            Gift::Tariff { name, .. } | Gift::Custom { name, .. } => Some(name),
        }
    }

    pub fn same_plan(&self, other: &Gift) -> bool {
        match (self, other) {
            (Gift::Tariff { tariff_id: a, .. }, Gift::Tariff { tariff_id: b, .. }) => a == b,
            (
                Gift::Custom {
                    name,
                    devices,
                    traffic_gb,
                    traffic_reset,
                    squads,
                    ..
                },
                Gift::Custom {
                    name: other_name,
                    devices: other_devices,
                    traffic_gb: other_traffic,
                    traffic_reset: other_reset,
                    squads: other_squads,
                    ..
                },
            ) => {
                name == other_name
                    && devices == other_devices
                    && traffic_gb == other_traffic
                    && traffic_reset == other_reset
                    && squads == other_squads
            }
            _ => false,
        }
    }

    pub fn label(&self) -> String {
        gift_label(self.plan(), self.days())
    }

    pub fn label_in(&self, locale: Locale) -> String {
        gift_label_in(self.plan(), self.days(), locale)
    }
}

pub fn gift_label(plan: Option<&str>, days: u32) -> String {
    gift_label_in(plan, days, sn_domain::lang::current())
}

fn gift_label_in(plan: Option<&str>, days: u32, locale: Locale) -> String {
    let term = format::days_in(days, locale);
    match (plan, locale) {
        (None, Locale::Ru) => format!("{term} к подписке"),
        (None, Locale::En) => format!("{term} of subscription"),
        (Some(plan), Locale::Ru) => format!("«{plan}» на {term}"),
        (Some(plan), Locale::En) => format!("{plan} for {term}"),
    }
}

pub fn custom_traffic(gb: Option<u32>, reset: TrafficReset) -> TrafficPolicy {
    let limit_bytes = gb.filter(|gb| *gb > 0).map(|gb| u64::from(gb) * GIB);
    TrafficPolicy {
        limit_bytes,
        reset: if limit_bytes.is_some() {
            reset
        } else {
            TrafficReset::NoReset
        },
    }
}

pub fn period_for(tariff: &Tariff, days: u32) -> Option<PeriodId> {
    tariff
        .periods
        .iter()
        .find(|p| p.active && p.days == days)
        .or_else(|| tariff.periods.iter().find(|p| p.active))
        .or_else(|| tariff.periods.first())
        .map(|p| p.id)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Terms {
    pub model: Model,
    pub gift: Gift,
    pub skip_promo: bool,
    pub since: Option<DateTime<Utc>>,
}

impl Default for Terms {
    fn default() -> Self {
        Terms {
            model: Model::Percent,
            gift: Gift::default(),
            skip_promo: true,
            since: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GiftDraft {
    Days {
        days: u32,
    },
    Tariff {
        tariff_id: TariffId,
        days: u32,
    },
    Custom {
        name: String,
        days: u32,
        #[serde(default)]
        devices: u32,
        #[serde(default)]
        traffic_gb: Option<u32>,
        #[serde(default)]
        traffic_reset: TrafficReset,
        #[serde(default)]
        squads: Vec<SquadId>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TermsDraft {
    pub model: Model,
    #[serde(default)]
    pub gift: Option<GiftDraft>,
    #[serde(default)]
    pub skip_promo: Option<bool>,
}

#[derive(sqlx::FromRow)]
struct TermsRow {
    model: String,
    gift: Json<Gift>,
    skip_promo: bool,
    since: DateTime<Utc>,
}

impl TryFrom<TermsRow> for Terms {
    type Error = StoreError;

    fn try_from(row: TermsRow) -> Result<Self, Self::Error> {
        Ok(Terms {
            model: Model::parse(&row.model)?,
            gift: row.gift.0,
            skip_promo: row.skip_promo,
            since: Some(row.since),
        })
    }
}

pub async fn current(db: &mut impl Db) -> StoreResult<Terms> {
    let row: Option<TermsRow> = sqlx::query_as(
        "SELECT model, gift, skip_promo, since FROM referral_terms ORDER BY since DESC, id DESC LIMIT 1",
    )
    .fetch_optional(db.conn())
    .await?;
    Ok(row.map(TryInto::try_into).transpose()?.unwrap_or_default())
}

pub async fn at_payment(db: &mut impl Db, payment_id: PaymentId) -> StoreResult<Terms> {
    let row: Option<TermsRow> = sqlx::query_as(
        "SELECT t.model, t.gift, t.skip_promo, t.since FROM referral_terms t \
         JOIN payments p ON p.id = $1 WHERE t.since <= COALESCE(p.paid_at, p.created_at) \
         ORDER BY t.since DESC, t.id DESC LIMIT 1",
    )
    .bind(payment_id.0)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.map(TryInto::try_into).transpose()?.unwrap_or_default())
}

fn invalid(message: impl Into<String>) -> ModuleError {
    ModuleError::Invalid(message.into())
}

fn term(days: u32, max: u32) -> Result<u32, ModuleError> {
    if (1..=max).contains(&days) {
        Ok(days)
    } else {
        Err(invalid(format!("срок подарка — от 1 до {max} дней")))
    }
}

async fn checked(db: &mut impl Db, draft: &GiftDraft) -> Result<Gift, ModuleError> {
    match draft {
        GiftDraft::Days { days } => Ok(Gift::Days {
            days: term(*days, DAYS_MAX)?,
        }),
        GiftDraft::Tariff { tariff_id, days } => {
            let days = term(*days, PLAN_DAYS_MAX)?;
            let tariff = match db.tariffs().get(*tariff_id).await {
                Ok(tariff) => tariff,
                Err(StoreError::NotFound(_)) => {
                    return Err(invalid("выберите тариф: этого тарифа больше нет"));
                }
                Err(err) => return Err(err.into()),
            };
            if tariff.squads.is_empty() {
                return Err(invalid(format!(
                    "у тарифа «{}» нет сквадов, подарить его нельзя",
                    tariff.name
                )));
            }
            if tariff.periods.is_empty() {
                return Err(invalid(format!(
                    "у тарифа «{}» нет ни одного срока, подарить его нельзя",
                    tariff.name
                )));
            }
            Ok(Gift::Tariff {
                tariff_id: *tariff_id,
                name: tariff.name,
                days,
            })
        }
        GiftDraft::Custom {
            name,
            days,
            devices,
            traffic_gb,
            traffic_reset,
            squads,
        } => {
            let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
            if name.is_empty() || name.chars().count() > NAME_MAX {
                return Err(invalid(format!(
                    "название подписки — от 1 до {NAME_MAX} знаков"
                )));
            }
            let days = term(*days, PLAN_DAYS_MAX)?;
            if *devices > DEVICES_MAX {
                return Err(invalid(format!("устройств — не больше {DEVICES_MAX}")));
            }
            let traffic_gb = traffic_gb.filter(|gb| *gb > 0);
            if traffic_gb.is_some_and(|gb| gb > TRAFFIC_GB_MAX) {
                return Err(invalid("трафик — не больше 1 000 000 ГБ"));
            }
            let mut picked: Vec<SquadId> = Vec::new();
            for squad in squads {
                if !picked.contains(squad) {
                    picked.push(*squad);
                }
            }
            if picked.is_empty() {
                return Err(invalid("выберите хотя бы один сквад"));
            }
            Ok(Gift::Custom {
                name,
                days,
                devices: *devices,
                traffic_gb,
                traffic_reset: custom_traffic(traffic_gb, *traffic_reset).reset,
                squads: picked,
            })
        }
    }
}

fn logged(model: Model, gift: &Gift, skip_promo: bool) -> serde_json::Value {
    let mut details = serde_json::json!({
        "model": model,
        "gift": gift.label_in(Locale::Ru),
        "skip_promo": skip_promo,
    });
    if let Gift::Custom {
        devices,
        traffic_gb,
        squads,
        ..
    } = gift
    {
        details["devices"] = (*devices).into();
        details["traffic_gb"] = (*traffic_gb).into();
        details["squads"] = serde_json::json!(squads);
    }
    details
}

pub async fn save(
    tx: &mut Tx,
    draft: &TermsDraft,
    admin: Option<AdminId>,
) -> Result<bool, ModuleError> {
    let before = current(tx).await?;
    let gift = match &draft.gift {
        Some(gift) => checked(tx, gift).await?,
        None => before.gift.clone(),
    };
    let skip_promo = draft.skip_promo.unwrap_or(before.skip_promo);
    if before.model == draft.model && before.gift == gift && before.skip_promo == skip_promo {
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO referral_terms (model, gift, skip_promo, admin_id) VALUES ($1, $2, $3, $4)",
    )
    .bind(draft.model.as_str())
    .bind(Json(&gift))
    .bind(skip_promo)
    .bind(admin.map(|a| a.0))
    .execute(tx.conn())
    .await
    .map_err(StoreError::from)?;
    tx.audit()
        .record(&AuditEntry {
            actor_kind: if admin.is_some() {
                ActorKind::Admin
            } else {
                ActorKind::System
            },
            actor_id: admin.map(|a| a.0),
            action: MODEL_AUDIT.into(),
            entity_kind: None,
            entity_id: None,
            details: serde_json::json!({
                "from": logged(before.model, &before.gift, before.skip_promo),
                "to": logged(draft.model, &gift, skip_promo),
            }),
            ip: None,
        })
        .await?;
    Ok(true)
}

pub async fn refresh_name(db: &mut impl Db, gift: &mut Gift) -> StoreResult<bool> {
    let Gift::Tariff {
        tariff_id, name, ..
    } = gift
    else {
        return Ok(true);
    };
    match db.tariffs().get(*tariff_id).await {
        Ok(tariff) => {
            *name = tariff.name;
            Ok(true)
        }
        Err(StoreError::NotFound(_)) => Ok(false),
        Err(err) => Err(err),
    }
}

pub async fn enabled_at(db: &mut impl Db) -> StoreResult<Option<DateTime<Utc>>> {
    Ok(sqlx::query_scalar(
        "WITH latest AS (SELECT model FROM referral_terms ORDER BY since DESC, id DESC LIMIT 1) \
         SELECT min(t.since) FROM referral_terms t, latest WHERE t.model = latest.model \
         AND t.since > COALESCE((SELECT max(o.since) FROM referral_terms o WHERE o.model <> latest.model), '-infinity')",
    )
    .fetch_one(db.conn())
    .await?)
}
