use crate::access::Permission;
use crate::client::RegistrationSource;
use crate::ids::{ClientId, OrderId, PaymentId, SubscriptionId, TariffId, TicketId};
use crate::ledger::{LedgerKind, Wallet};
use crate::module::ModuleId;
use crate::money::{Amount, Money};
use crate::order::{Order, OrderKind, PurchaseIntent};
use crate::payment::{Payment, ProviderId};
use crate::subscription::{SubscriptionKind, SubscriptionStatus};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DomainEvent {
    ClientRegistered {
        client_id: ClientId,
        source: RegistrationSource,
        start_param: Option<String>,
    },
    ClientBlocked {
        client_id: ClientId,
        reason: Option<String>,
    },
    ClientUnblocked {
        client_id: ClientId,
    },
    PaymentPaid {
        payment_id: PaymentId,
        order_id: OrderId,
        client_id: ClientId,
        order_kind: OrderKind,
        amount: Amount,
        provider: ProviderId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item: Option<PaidItem>,
    },
    PaymentRefunded {
        payment_id: PaymentId,
        order_id: OrderId,
        client_id: ClientId,
        amount: Amount,
    },
    OrderFulfilled {
        order_id: OrderId,
        client_id: ClientId,
        order_kind: OrderKind,
        subscription_id: Option<SubscriptionId>,
        #[serde(default)]
        days: u32,
        #[serde(default)]
        devices: u32,
    },
    ClientTelegramLinked {
        client_id: ClientId,
        telegram_id: i64,
    },
    SubscriptionCreated {
        subscription_id: SubscriptionId,
        client_id: ClientId,
        kind: SubscriptionKind,
    },
    SubscriptionRenewed {
        subscription_id: SubscriptionId,
        client_id: ClientId,
        expire_at: DateTime<Utc>,
    },
    TariffChanged {
        subscription_id: SubscriptionId,
        client_id: ClientId,
        from: Option<TariffId>,
        to: TariffId,
    },
    SubscriptionStatusChanged {
        subscription_id: SubscriptionId,
        client_id: ClientId,
        from: Option<SubscriptionStatus>,
        to: SubscriptionStatus,
    },
    SubscriptionChanged {
        subscription_id: SubscriptionId,
        client_id: ClientId,
        changed: Vec<SubscriptionField>,
    },
    SubscriptionEnded {
        subscription_id: SubscriptionId,
        client_id: ClientId,
        reason: SubscriptionEndReason,
    },
    BalanceChanged {
        client_id: ClientId,
        wallet: Wallet,
        kind: LedgerKind,
        delta: Money,
    },
    TicketOpened {
        ticket_id: TicketId,
        client_id: ClientId,
    },
    TicketAnswered {
        ticket_id: TicketId,
        client_id: ClientId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaidItem {
    pub module: ModuleId,
    pub kind: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionField {
    ExpireAt,
    TrafficLimit,
    DeviceLimit,
    Link,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionEndReason {
    Deleted,
    Expired,
    Canceled,
}

impl PaidItem {
    pub fn of(order: &Order) -> Option<Self> {
        match &order.intent {
            PurchaseIntent::Module { module, kind, .. } => Some(PaidItem {
                module: *module,
                kind: kind.clone(),
            }),
            _ => None,
        }
    }
}

impl DomainEvent {
    pub const ON_DEMAND: [&'static str; 2] = ["subscription_changed", "subscription_ended"];

    pub fn payment_paid(order: &Order, payment: &Payment) -> Self {
        DomainEvent::PaymentPaid {
            payment_id: payment.id,
            order_id: order.id,
            client_id: payment.client_id,
            order_kind: order.kind,
            amount: payment.amount,
            provider: payment.provider.clone(),
            item: PaidItem::of(order),
        }
    }

    pub fn order_fulfilled(order: &Order, subscription_id: Option<SubscriptionId>) -> Self {
        DomainEvent::OrderFulfilled {
            order_id: order.id,
            client_id: order.client_id,
            order_kind: order.kind,
            subscription_id,
            days: order.quote.days,
            devices: order.bought_devices(),
        }
    }

    pub const fn kind(&self) -> &'static str {
        match self {
            DomainEvent::ClientRegistered { .. } => "client_registered",
            DomainEvent::ClientBlocked { .. } => "client_blocked",
            DomainEvent::ClientUnblocked { .. } => "client_unblocked",
            DomainEvent::ClientTelegramLinked { .. } => "client_telegram_linked",
            DomainEvent::PaymentPaid { .. } => "payment_paid",
            DomainEvent::PaymentRefunded { .. } => "payment_refunded",
            DomainEvent::OrderFulfilled { .. } => "order_fulfilled",
            DomainEvent::SubscriptionCreated { .. } => "subscription_created",
            DomainEvent::SubscriptionRenewed { .. } => "subscription_renewed",
            DomainEvent::TariffChanged { .. } => "tariff_changed",
            DomainEvent::SubscriptionStatusChanged { .. } => "subscription_status_changed",
            DomainEvent::SubscriptionChanged { .. } => "subscription_changed",
            DomainEvent::SubscriptionEnded { .. } => "subscription_ended",
            DomainEvent::BalanceChanged { .. } => "balance_changed",
            DomainEvent::TicketOpened { .. } => "ticket_opened",
            DomainEvent::TicketAnswered { .. } => "ticket_answered",
        }
    }

    pub const fn permission(&self) -> Permission {
        match self {
            DomainEvent::PaymentPaid { .. }
            | DomainEvent::PaymentRefunded { .. }
            | DomainEvent::BalanceChanged { .. } => Permission::Money,
            DomainEvent::TicketOpened { .. } | DomainEvent::TicketAnswered { .. } => {
                Permission::Support
            }
            DomainEvent::ClientRegistered { .. }
            | DomainEvent::ClientBlocked { .. }
            | DomainEvent::ClientUnblocked { .. }
            | DomainEvent::ClientTelegramLinked { .. }
            | DomainEvent::OrderFulfilled { .. }
            | DomainEvent::SubscriptionCreated { .. }
            | DomainEvent::SubscriptionRenewed { .. }
            | DomainEvent::TariffChanged { .. }
            | DomainEvent::SubscriptionStatusChanged { .. }
            | DomainEvent::SubscriptionChanged { .. }
            | DomainEvent::SubscriptionEnded { .. } => Permission::ClientsRead,
        }
    }

    pub const fn client_id(&self) -> ClientId {
        match self {
            DomainEvent::ClientRegistered { client_id, .. }
            | DomainEvent::ClientBlocked { client_id, .. }
            | DomainEvent::ClientUnblocked { client_id }
            | DomainEvent::ClientTelegramLinked { client_id, .. }
            | DomainEvent::PaymentPaid { client_id, .. }
            | DomainEvent::PaymentRefunded { client_id, .. }
            | DomainEvent::OrderFulfilled { client_id, .. }
            | DomainEvent::SubscriptionCreated { client_id, .. }
            | DomainEvent::SubscriptionRenewed { client_id, .. }
            | DomainEvent::TariffChanged { client_id, .. }
            | DomainEvent::SubscriptionStatusChanged { client_id, .. }
            | DomainEvent::SubscriptionChanged { client_id, .. }
            | DomainEvent::SubscriptionEnded { client_id, .. }
            | DomainEvent::BalanceChanged { client_id, .. }
            | DomainEvent::TicketOpened { client_id, .. }
            | DomainEvent::TicketAnswered { client_id, .. } => *client_id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::money::PayCurrency;

    #[test]
    fn покупка_выдана_несёт_срок_и_докупленные_устройства() {
        let stored = serde_json::json!({
            "type": "order_fulfilled",
            "order_id": 4,
            "client_id": 3,
            "order_kind": "renewal",
            "subscription_id": 2
        });
        match serde_json::from_value::<DomainEvent>(stored).unwrap() {
            DomainEvent::OrderFulfilled { days, devices, .. } => {
                assert_eq!((days, devices), (0, 0));
            }
            other => panic!("{other:?}"),
        }
        let linked = DomainEvent::ClientTelegramLinked {
            client_id: ClientId(3),
            telegram_id: 5_093_118_422,
        };
        assert_eq!(linked.kind(), "client_telegram_linked");
        assert_eq!(linked.permission(), Permission::ClientsRead);
        assert_eq!(linked.client_id(), ClientId(3));
        let json = serde_json::to_value(&linked).unwrap();
        assert_eq!(json["telegram_id"], 5_093_118_422_i64);
    }

    #[test]
    fn изменение_и_окончание_подписки_несут_поля_и_причину() {
        let changed = DomainEvent::SubscriptionChanged {
            subscription_id: SubscriptionId(2),
            client_id: ClientId(3),
            changed: vec![SubscriptionField::ExpireAt, SubscriptionField::Link],
        };
        let ended = DomainEvent::SubscriptionEnded {
            subscription_id: SubscriptionId(2),
            client_id: ClientId(3),
            reason: SubscriptionEndReason::Deleted,
        };
        assert_eq!(
            serde_json::to_value(&changed).unwrap(),
            serde_json::json!({
                "type": "subscription_changed", "subscription_id": 2, "client_id": 3,
                "changed": ["expire_at", "link"]
            })
        );
        assert_eq!(
            serde_json::to_value(&ended).unwrap(),
            serde_json::json!({
                "type": "subscription_ended", "subscription_id": 2, "client_id": 3,
                "reason": "deleted"
            })
        );
        assert_eq!([changed.kind(), ended.kind()], DomainEvent::ON_DEMAND);
    }

    #[test]
    fn событие_сериализуется_с_типом() {
        let event = DomainEvent::PaymentPaid {
            payment_id: PaymentId(5),
            order_id: OrderId(4),
            client_id: ClientId(3),
            order_kind: OrderKind::Renewal,
            amount: Amount::new(699, PayCurrency::Usd),
            provider: ProviderId::from("cryptopay"),
            item: None,
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["type"], "payment_paid");
        assert_eq!(json["amount"]["currency"], "USD");
        assert!(json.get("item").is_none());
        assert_eq!(serde_json::from_value::<DomainEvent>(json).unwrap(), event);
        assert_eq!(event.kind(), "payment_paid");
        assert_eq!(event.client_id(), ClientId(3));
    }

    #[test]
    fn оплата_товара_модуля_называет_модуль_и_товар() {
        let event = DomainEvent::PaymentPaid {
            payment_id: PaymentId(5),
            order_id: OrderId(4),
            client_id: ClientId(3),
            order_kind: OrderKind::Module,
            amount: Amount::new(150, PayCurrency::Rub),
            provider: ProviderId::from("balance"),
            item: Some(PaidItem {
                module: ModuleId::Options,
                kind: "devices".into(),
            }),
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["order_kind"], "module");
        assert_eq!(
            json["item"],
            serde_json::json!({"module": "options", "kind": "devices"})
        );
        assert_eq!(serde_json::from_value::<DomainEvent>(json).unwrap(), event);

        let stored = serde_json::json!({
            "type": "payment_paid",
            "payment_id": 5,
            "order_id": 4,
            "client_id": 3,
            "order_kind": "module",
            "amount": {"minor": 150, "currency": "RUB"},
            "provider": "balance"
        });
        match serde_json::from_value::<DomainEvent>(stored).unwrap() {
            DomainEvent::PaymentPaid { item, .. } => assert_eq!(item, None),
            other => panic!("{other:?}"),
        }
    }
}
