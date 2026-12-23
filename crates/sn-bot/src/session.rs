use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::ids::{CategoryId, PeriodId, SubscriptionId, TariffId};
use sn_services::Services;
use sn_store::{Db, StoreResult};

pub const TTL_MINUTES: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Awaiting {
    PromoCode,
    PromoForCart,
    PromoForGift,
    TopUpAmount,
    SupportMessage,
    WithdrawalAmount,
    WithdrawalBank,
    WithdrawalRecipient,
    WithdrawalDetails,
    TransferAmount,
    GiftCode,
    EmailAddress,
    EmailProof,
    EmailCode,
    SitePassword,
    ReceiptEmail,
    PayerPhone,
    LeavingWords,
    SurveyWords,
}

impl Awaiting {
    pub fn secret(self) -> bool {
        matches!(
            self,
            Awaiting::EmailProof | Awaiting::SitePassword | Awaiting::PayerPhone
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cart {
    pub subscription_id: Option<SubscriptionId>,
    pub tariff_id: Option<TariffId>,
    pub period_id: Option<PeriodId>,
    pub extra_devices: u32,
    #[serde(default)]
    pub category_renew: bool,
    #[serde(default)]
    pub from_list: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu_category: Option<CategoryId>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub autopay: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicePick {
    pub subscription_id: SubscriptionId,
    pub hwids: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawalDraft {
    pub method: Option<String>,
    pub amount: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bank: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub root: String,
    pub back: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    #[serde(default)]
    pub awaiting: Option<Awaiting>,
    #[serde(default)]
    pub cart: Option<Cart>,
    #[serde(default)]
    pub promo: Option<String>,
    #[serde(default)]
    pub days_code: Option<String>,
    #[serde(default)]
    pub pending_start: Option<String>,
    #[serde(default)]
    pub login_token: Option<String>,
    #[serde(default)]
    pub devices: Option<DevicePick>,
    #[serde(default)]
    pub topup_minor: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub balance_from_buy: bool,
    #[serde(default)]
    pub withdrawal: Option<WithdrawalDraft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer: Option<String>,
    #[serde(default)]
    pub support_ticket: Option<i64>,
    #[serde(default)]
    pub gift_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gift_promo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gift_pick: Option<String>,
    #[serde(default)]
    pub promo_link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_resume: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_back: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaving: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub survey: Option<(i64, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_search: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
}

impl Session {
    pub fn promo_spent(&mut self) {
        let used = self.promo.take();
        if self.gift_promo == used {
            self.gift_promo = None;
        }
    }

    pub fn gift_promo_spent(&mut self) {
        let used = self.gift_promo.take();
        if self.promo == used {
            self.promo = None;
        }
    }

    pub async fn load(services: &Services, chat_id: i64) -> StoreResult<Session> {
        let mut conn = services.store().conn().await?;
        let state = match services.extra_bot_id() {
            Some(bot) => conn.multi_bots().dialog(bot, chat_id).await?,
            None => conn.bot_state().dialog(chat_id).await?,
        };
        Ok(state
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default())
    }

    pub async fn save(&self, services: &Services, chat_id: i64) -> StoreResult<()> {
        let mut conn = services.store().conn().await?;
        let bot = services.extra_bot_id();
        if self == &Session::default() {
            return match bot {
                Some(bot) => conn.multi_bots().clear_dialog(bot, chat_id).await,
                None => conn.bot_state().clear_dialog(chat_id).await,
            };
        }
        let value = serde_json::to_value(self)?;
        let expires_at = services.now() + Duration::minutes(TTL_MINUTES);
        match bot {
            Some(bot) => {
                conn.multi_bots()
                    .set_dialog(bot, chat_id, &value, expires_at)
                    .await
            }
            None => {
                conn.bot_state()
                    .set_dialog(chat_id, &value, expires_at)
                    .await
            }
        }
    }

    pub fn wait_for(&mut self, awaiting: Awaiting) {
        self.awaiting = Some(awaiting);
    }
}
