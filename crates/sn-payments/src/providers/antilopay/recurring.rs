use super::*;
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use sn_domain::payment::RECURRING_METHOD;

pub(super) const RECURRING: &str = "recurring";
const NOT_ACTIVE: i64 = 28;
const PENDING_CHECK_MINUTES: i64 = 45;
const CLOCK_HOURS: i64 = 3;
const CHARGE_HOUR: u32 = 12;
const NO_RENEWAL: &str = "у этого срока нет автопродления через Antilopay";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Every {
    Week,
    Month,
    Quarter,
    Year,
}

impl Every {
    pub(super) fn for_days(days: u32) -> Option<Every> {
        match days {
            7 => Some(Every::Week),
            30 | 31 => Some(Every::Month),
            90..=92 => Some(Every::Quarter),
            360..=366 => Some(Every::Year),
            _ => None,
        }
    }

    fn parse(raw: &str) -> Option<Every> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "WEEK" => Some(Every::Week),
            "MONTH" => Some(Every::Month),
            "QUARTER" => Some(Every::Quarter),
            "YEAR" => Some(Every::Year),
            _ => None,
        }
    }

    fn wire(self) -> &'static str {
        match self {
            Every::Week => "WEEK",
            Every::Month => "MONTH",
            Every::Quarter => "QUARTER",
            Every::Year => "YEAR",
        }
    }

    fn code(self) -> String {
        self.wire().to_ascii_lowercase()
    }

    fn text(self) -> &'static str {
        match self {
            Every::Week => "раз в неделю",
            Every::Month => "раз в месяц",
            Every::Quarter => "раз в 3 месяца",
            Every::Year => "раз в год",
        }
    }

    fn cycle(self) -> Cycle {
        match self {
            Every::Week => Cycle::Days(7),
            Every::Month => Cycle::Months(1),
            Every::Quarter => Cycle::Months(3),
            Every::Year => Cycle::Months(12),
        }
    }
}

pub(super) fn term(days: u32, price: Money) -> Option<RenewalTerm> {
    if price.currency != Currency::Rub || price.minor <= 0 {
        return None;
    }
    Every::for_days(days).map(|every| RenewalTerm {
        periodicity: every.code(),
        every: every.text().to_string(),
    })
}

pub(super) fn cycle(periodicity: &str) -> Option<Cycle> {
    Every::parse(periodicity).map(Every::cycle)
}

pub(super) fn wanted(
    config: &ProviderConfig,
    request: &InvoiceRequest,
) -> PaymentResult<Option<Every>> {
    if request.method.as_deref() != Some(RECURRING_METHOD) {
        return Ok(None);
    }
    request
        .term_days
        .filter(|_| config.flag(RECURRING))
        .and_then(Every::for_days)
        .map(Some)
        .ok_or_else(|| PaymentError::Rejected(NO_RENEWAL.into()))
}

pub(super) fn terms(every: Every) -> Json {
    Json::object([
        ("type", Json::from(every.wire())),
        ("category", Json::from("SUBSCRIPTION")),
        ("delay", Json::from(0i64)),
        ("delay_type", Json::from("DAY")),
    ])
}

pub(super) fn note(every: Every, request: &InvoiceRequest, series: &str) -> serde_json::Value {
    serde_json::json!({
        "series": series,
        "periodicity": every.code(),
        "every": every.text(),
        "name": util::clip(&request.description, DESCRIPTION_MAX),
        "email": util::client_email(request).unwrap_or_default(),
        "amount": request.amount.minor,
        "currency": PayCurrency::Rub.code(),
        "check_minutes": PENDING_CHECK_MINUTES,
    })
}

fn made_at(payment: &Json) -> Option<DateTime<Utc>> {
    let raw = text(payment, "ctime")?;
    NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S%.f"))
        .ok()
        .map(|at| at.and_utc() - Duration::hours(CLOCK_HOURS))
}

fn day(raw: Option<&str>) -> Option<DateTime<Utc>> {
    let date = NaiveDate::parse_from_str(raw?.get(..10)?, "%Y-%m-%d").ok()?;
    let noon = date.and_time(NaiveTime::from_hms_opt(CHARGE_HOUR, 0, 0)?);
    Some(noon.and_utc() - Duration::hours(CLOCK_HOURS))
}

fn next_charge(recurrent: &Json) -> Option<DateTime<Utc>> {
    day(text(recurrent, "next_payment_date")).filter(|at| *at > Utc::now() - Duration::days(1))
}

fn standing(recurrent: &Json) -> RenewalStatus {
    match text(recurrent, "status")
        .unwrap_or_default()
        .to_ascii_uppercase()
        .as_str()
    {
        "CREATED" | "WAIT_CONFIRM" => RenewalStatus::Pending,
        "ACTIVE" | "PROCESSING" => RenewalStatus::Active,
        "ACTIVE_FAILED" => RenewalStatus::PastDue,
        "COMPLETE" | "CANCEL" | "PROVIDER_CANCEL" => RenewalStatus::Cancelled,
        "ERROR" => RenewalStatus::Failed,
        _ => RenewalStatus::Unknown,
    }
}

fn listed(recurrent: &Json) -> &[Json] {
    recurrent
        .get("payments")
        .and_then(Json::as_array)
        .unwrap_or_default()
}

fn opening<'a>(payments: &'a [Json], order: Option<&str>) -> Option<&'a Json> {
    payments
        .iter()
        .filter(|p| match (text(p, "order_id"), order) {
            (Some(own), Some(wanted)) => own.eq_ignore_ascii_case(wanted),
            (Some(own), None) => Uuid::parse_str(own).is_ok(),
            (None, _) => false,
        })
        .min_by_key(|p| text(p, "ctime").unwrap_or_default())
}

fn with_id<'a>(payments: &'a [Json], id: &str) -> Option<&'a Json> {
    payments.iter().find(|p| text(p, "payment_id") == Some(id))
}

fn succeeded(payment: &Json) -> bool {
    text(payment, "status").is_some_and(|s| s.eq_ignore_ascii_case("SUCCESS"))
}

pub(super) fn opening_outcome(payment: &Json, series: &str) -> PaymentResult<WebhookOutcome> {
    let id =
        util::safe_id(text(payment, "payment_id").ok_or_else(|| util::bad("нет payment_id"))?)?;
    let plain = payment_outcome(payment)?;
    if succeeded(payment) {
        return Ok(WebhookOutcome {
            signal: Some(OutcomeSignal::Renewal {
                event: RenewalEvent::Activated {
                    series: series.to_string(),
                    alias: text(payment, "recurrent_id").map(str::to_string),
                },
            }),
            ..util::skipped(
                format!("{id}:confirmed"),
                None,
                Some(id.to_string()),
                WebhookReply::ok(),
            )
        });
    }
    Ok(match plain.status {
        ProviderStatus::Refunded => util::skipped(
            plain.event_key,
            None,
            Some(id.to_string()),
            WebhookReply::ok(),
        ),
        _ => plain,
    })
}

fn charge_outcome(
    payment: &Json,
    recurrent: &Json,
    series: &str,
    alias: &str,
    charged_at: Option<DateTime<Utc>>,
) -> PaymentResult<WebhookOutcome> {
    let id =
        util::safe_id(text(payment, "payment_id").ok_or_else(|| util::bad("нет payment_id"))?)?;
    let plain = payment_outcome(payment)?;
    let own = Some(PaymentRef::ProviderTxid(id.to_string()));
    Ok(match plain.status {
        ProviderStatus::Paid => WebhookOutcome {
            payment: Some(PaymentRef::Renewal(RenewalRef {
                series: series.to_string(),
                txid: id.to_string(),
                alias: Some(alias.to_string()),
                charged_at,
                next_charge_at: next_charge(recurrent),
            })),
            ..plain
        },
        ProviderStatus::Failed => {
            let series = alias.to_string();
            let event = match standing(recurrent) {
                RenewalStatus::Failed => RenewalEvent::Failed {
                    series,
                    reason: None,
                },
                _ => RenewalEvent::PastDue { series },
            };
            WebhookOutcome {
                signal: Some(OutcomeSignal::Renewal { event }),
                ..util::skipped(
                    plain.event_key,
                    None,
                    Some(id.to_string()),
                    WebhookReply::ok(),
                )
            }
        }
        ProviderStatus::Canceled => util::skipped(
            plain.event_key,
            own,
            Some(id.to_string()),
            WebhookReply::ok(),
        ),
        _ if plain
            .notice()
            .is_some_and(|n| n.kind == NoticeKind::Chargeback) =>
        {
            WebhookOutcome {
                payment: own,
                signal: None,
                ..plain
            }
            .with_notice(
                NoticeKind::Chargeback,
                format!(
                    "Antilopay сообщила о чарджбэке по списанию {id} автопродления: банк покупателя отозвал оплату. \
                     Панель отменяет это автопродление. Решите, оставить ли клиенту оплаченные дни"
                ),
            )
        }
        _ => WebhookOutcome {
            payment: own,
            ..plain
        },
    })
}

struct Found {
    first: Option<Json>,
    recurrent: Option<Json>,
}

impl Found {
    fn state(&self, series: &str) -> RenewalState {
        let order = self.first.as_ref().map(|_| series);
        let payments = self.recurrent.as_ref().map(listed).unwrap_or_default();
        let start = opening(payments, order).or(self.first.as_ref());
        let start_id = start.and_then(|p| text(p, "payment_id"));
        let charges: Vec<RenewalCharge> = payments
            .iter()
            .filter_map(|p| {
                let id = text(p, "payment_id").filter(|id| Some(*id) != start_id)?;
                Some(RenewalCharge {
                    id: util::safe_id(id).ok()?.to_string(),
                    at: made_at(p),
                    paid: succeeded(p) && returned(p).is_ok_and(|r| r.total == 0),
                })
            })
            .collect();
        let status = match (&self.recurrent, &self.first) {
            (Some(recurrent), _) => standing(recurrent),
            (None, Some(first)) => match payment_outcome(first).map(|o| o.status) {
                Ok(ProviderStatus::Failed | ProviderStatus::Canceled) => RenewalStatus::Failed,
                _ => RenewalStatus::Pending,
            },
            (None, None) => RenewalStatus::Unknown,
        };
        let every = self
            .recurrent
            .as_ref()
            .and_then(|r| text(r, "type"))
            .and_then(Every::parse);
        RenewalState {
            status,
            alias: self
                .recurrent
                .as_ref()
                .and_then(|r| text(r, "recurrent_id"))
                .or_else(|| self.first.as_ref().and_then(|p| text(p, "recurrent_id")))
                .map(str::to_string),
            paid_until: self
                .recurrent
                .as_ref()
                .filter(|_| status == RenewalStatus::Active)
                .and_then(next_charge),
            cancelled_at: None,
            last_charge_at: charges.iter().filter(|c| c.paid).filter_map(|c| c.at).max(),
            charges,
            buyer_email: None,
            periodicity: every.map(Every::code),
            every: every.map(|e| e.text().to_string()),
            name: start
                .and_then(|p| text(p, "description"))
                .map(str::to_string),
            amount: start.and_then(|p| rubles(p, "original_amount").ok()),
            started_at: self
                .recurrent
                .as_ref()
                .and_then(|r| day(text(r, "start_date"))),
            paid_count: None,
        }
    }
}

impl Antilopay {
    async fn recurrent(&self, config: &ProviderConfig, id: &str) -> PaymentResult<Option<Json>> {
        let id = util::safe_id(id)?;
        let asked = self
            .call(
                config,
                "/payment/recurrent/check",
                &Json::object([
                    ("project_identificator", Json::from(project(config)?)),
                    ("recurrent_id", Json::from(id)),
                ]),
            )
            .await?;
        match asked {
            Answer::Done(found) => {
                if text(&found, "recurrent_id").is_some_and(|got| !got.eq_ignore_ascii_case(id)) {
                    return Err(util::bad("Antilopay вернула другую подписку"));
                }
                Ok(Some(found))
            }
            Answer::Refused {
                code: UNKNOWN_PAYMENT,
                ..
            } => Ok(None),
            Answer::Refused { code, message } => Err(check_refused(code, &message)),
        }
    }

    async fn found(&self, config: &ProviderConfig, series: &str) -> PaymentResult<Found> {
        let series = util::safe_id(series)?;
        let first = self.payment(config, series).await?;
        let id = match &first {
            Some(payment) => text(payment, "recurrent_id").map(str::to_string),
            None => Some(series.to_string()),
        };
        let recurrent = match id {
            Some(id) => self.recurrent(config, &id).await?,
            None => None,
        };
        Ok(Found { first, recurrent })
    }

    pub(super) async fn find_series(
        &self,
        config: &ProviderConfig,
        series: &str,
    ) -> PaymentResult<Option<RenewalState>> {
        let found = self.found(config, series).await?;
        if found.first.is_none() && found.recurrent.is_none() {
            return Ok(None);
        }
        Ok(Some(found.state(series)))
    }

    pub(super) async fn confirm_charge(
        &self,
        config: &ProviderConfig,
        series: &str,
        txid: &str,
    ) -> PaymentResult<Option<WebhookOutcome>> {
        let found = self.found(config, series).await?;
        let Some(recurrent) = &found.recurrent else {
            return Ok(None);
        };
        let payments = listed(recurrent);
        let start = opening(payments, found.first.as_ref().map(|_| series));
        let Some(payment) = with_id(payments, txid) else {
            return Ok(None);
        };
        if start.and_then(|p| text(p, "payment_id")) == Some(txid) {
            return Ok(None);
        }
        let alias = text(recurrent, "recurrent_id").unwrap_or(series);
        charge_outcome(payment, recurrent, series, alias, made_at(payment)).map(Some)
    }

    pub(super) async fn cancel_series(
        &self,
        config: &ProviderConfig,
        series: &str,
    ) -> PaymentResult<RenewalCancel> {
        let series = util::safe_id(series)?;
        let first = self.payment(config, series).await?;
        let (key, id) = match &first {
            None => ("recurrent_id", series),
            Some(payment) => match text(payment, "recurrent_id") {
                Some(id) => ("recurrent_id", id),
                None => (
                    "transaction_id",
                    text(payment, "payment_id").ok_or_else(|| util::bad("нет payment_id"))?,
                ),
            },
        };
        let asked = self
            .call(
                config,
                "/payment/recurrent/cancel",
                &Json::object([
                    ("project_identificator", Json::from(project(config)?)),
                    (key, Json::from(util::safe_id(id)?)),
                ]),
            )
            .await?;
        match asked {
            Answer::Done(_) => Ok(RenewalCancel::Cancelled),
            Answer::Refused {
                code: UNKNOWN_PAYMENT,
                ..
            } => Ok(RenewalCancel::Missing),
            Answer::Refused {
                code: NOT_ACTIVE,
                message,
            } => {
                let state = self.found(config, series).await?.state(series);
                if matches!(state.status, RenewalStatus::Active | RenewalStatus::PastDue) {
                    Err(check_refused(NOT_ACTIVE, &message))
                } else {
                    Ok(RenewalCancel::Cancelled)
                }
            }
            Answer::Refused { code, message } => Err(check_refused(code, &message)),
        }
    }

    pub(super) async fn recurrent_notice(
        &self,
        config: &ProviderConfig,
        body: &Json,
        recurrent_id: &str,
    ) -> PaymentResult<WebhookOutcome> {
        let id =
            util::safe_id(text(body, "payment_id").ok_or_else(|| util::bad("нет payment_id"))?)?;
        let order = text(body, "order_id").filter(|o| o.chars().count() <= ORDER_MAX);
        let recurrent = self
            .recurrent(config, recurrent_id)
            .await?
            .ok_or_else(|| util::bad("Antilopay не знает подписку из уведомления"))?;
        let payments = listed(&recurrent);
        let start = opening(payments, None);
        let known = with_id(payments, id);
        let asked = match (known, order) {
            (Some(_), _) => None,
            (None, Some(order)) => self
                .payment(config, order)
                .await?
                .filter(|p| text(p, "payment_id") == Some(id)),
            (None, None) => None,
        };
        let payment = known
            .or(asked.as_ref())
            .ok_or_else(|| util::bad("Antilopay не подтвердила платёж из уведомления"))?;
        let own = text(payment, "order_id").filter(|o| Uuid::parse_str(o).is_ok());
        let first = match (known, start) {
            (Some(_), Some(start)) => text(start, "payment_id") == Some(id),
            (Some(_), None) => false,
            (None, _) => own.is_some(),
        };
        let outcome = match own.filter(|_| first) {
            Some(series) => opening_outcome(payment, series)?,
            None => {
                let series = start
                    .and_then(|p| text(p, "order_id"))
                    .unwrap_or(recurrent_id);
                charge_outcome(payment, &recurrent, series, recurrent_id, None)?
            }
        };
        let claimed = text(body, "status").is_some_and(|s| s.eq_ignore_ascii_case("SUCCESS"));
        if claimed && outcome.status == ProviderStatus::Pending && outcome.signal.is_none() {
            return Err(unconfirmed("оплату", payment));
        }
        Ok(outcome)
    }
}
