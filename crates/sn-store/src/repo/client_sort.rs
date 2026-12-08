use super::subscriptions::{PAID_LIKE, effective_status};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClientSortKey {
    #[default]
    Created,
    Subscription,
    DaysLeft,
    Devices,
    Balance,
    Paid,
}

impl ClientSortKey {
    pub const ALL: [ClientSortKey; 6] = [
        ClientSortKey::Created,
        ClientSortKey::Subscription,
        ClientSortKey::DaysLeft,
        ClientSortKey::Devices,
        ClientSortKey::Balance,
        ClientSortKey::Paid,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            ClientSortKey::Created => "created",
            ClientSortKey::Subscription => "subscription",
            ClientSortKey::DaysLeft => "days_left",
            ClientSortKey::Devices => "devices",
            ClientSortKey::Balance => "balance",
            ClientSortKey::Paid => "paid",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortDirection {
    Asc,
    #[default]
    Desc,
}

impl SortDirection {
    pub const fn as_str(self) -> &'static str {
        match self {
            SortDirection::Asc => "asc",
            SortDirection::Desc => "desc",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClientSort {
    pub key: ClientSortKey,
    pub direction: SortDirection,
}

impl ClientSort {
    pub fn parse(value: &str) -> Option<Self> {
        let (key, direction) = value.trim().rsplit_once('_')?;
        let direction = match direction {
            "asc" => SortDirection::Asc,
            "desc" => SortDirection::Desc,
            _ => return None,
        };
        let key = ClientSortKey::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == key)?;
        Some(ClientSort { key, direction })
    }

    pub fn as_string(self) -> String {
        format!("{}_{}", self.key.as_str(), self.direction.as_str())
    }

    pub const fn keyed(self) -> bool {
        !matches!(self.key, ClientSortKey::Created)
    }
}

const MISSING: i64 = -(1 << 62);

fn rank() -> String {
    format!(
        "CASE WHEN c.status = 'blocked' THEN 5 WHEN s.id IS NULL THEN 6 ELSE CASE {est} \
         WHEN 'active' THEN CASE WHEN s.kind = 'trial' THEN 2 WHEN s.expire_at <= $2 THEN 1 ELSE 0 END \
         WHEN 'limited' THEN 3 WHEN 'expired' THEN 4 WHEN 'disabled' THEN 5 ELSE 6 END END",
        est = effective_status("s", "$1")
    )
}

pub(super) fn sort_key(sort: ClientSort) -> Option<String> {
    let (value, present) = match sort.key {
        ClientSortKey::Created => return None,
        ClientSortKey::Subscription => (rank(), None),
        ClientSortKey::DaysLeft => (
            "floor(extract(epoch FROM s.expire_at))".to_string(),
            Some(format!("s.expire_at IS NOT NULL AND {} <= 3", rank())),
        ),
        ClientSortKey::Devices => (
            "COALESCE(s.devices_count, 0)".to_string(),
            Some(format!("s.hwid_limit IS NOT NULL AND {} <> 6", rank())),
        ),
        ClientSortKey::Balance => ("COALESCE(b.amount_minor, 0)".to_string(), None),
        ClientSortKey::Paid => ("COALESCE(pt.paid, 0)".to_string(), None),
    };
    let signed = match sort.direction {
        SortDirection::Desc => format!("({value})::bigint"),
        SortDirection::Asc => format!("-(({value})::bigint)"),
    };
    Some(match present {
        Some(present) => format!("CASE WHEN {present} THEN {signed} ELSE {MISSING} END"),
        None => signed,
    })
}

pub(super) fn sort_joins(sort: ClientSort) -> String {
    match sort.key {
        ClientSortKey::Balance => "LEFT JOIN client_balances b ON b.client_id = c.id \
                                   AND b.wallet = 'main' AND b.currency = $3"
            .to_string(),
        ClientSortKey::Paid => format!(
            "LEFT JOIN (SELECT p.client_id, sum(p.amount_minor - p.refunded_minor) AS paid \
             FROM payments p WHERE p.currency = $3 AND p.status IN {PAID_LIKE} \
             AND p.provider <> 'balance' GROUP BY p.client_id) pt ON pt.client_id = c.id"
        ),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn сортировка_пишется_и_читается_одинаково() {
        for key in ClientSortKey::ALL {
            for direction in [SortDirection::Asc, SortDirection::Desc] {
                let sort = ClientSort { key, direction };
                assert_eq!(ClientSort::parse(&sort.as_string()), Some(sort));
            }
        }
        assert_eq!(
            ClientSort::parse(" days_left_asc "),
            Some(ClientSort {
                key: ClientSortKey::DaysLeft,
                direction: SortDirection::Asc,
            })
        );
        for wrong in [
            "",
            "paid",
            "paid_up",
            "_desc",
            "left_desc",
            "Paid_desc",
            "paid_desc_x",
        ] {
            assert_eq!(ClientSort::parse(wrong), None, "{wrong}");
        }
        assert_eq!(ClientSort::default().as_string(), "created_desc");
        assert!(!ClientSort::default().keyed());
    }

    #[test]
    fn у_даты_регистрации_нет_отдельного_ключа() {
        for direction in [SortDirection::Asc, SortDirection::Desc] {
            let sort = ClientSort {
                key: ClientSortKey::Created,
                direction,
            };
            assert_eq!(sort_key(sort), None);
            assert_eq!(sort_joins(sort), "");
        }
        let paid = ClientSort {
            key: ClientSortKey::Paid,
            direction: SortDirection::Asc,
        };
        assert!(sort_key(paid).unwrap().starts_with("-(("));
        assert!(sort_joins(paid).contains("GROUP BY p.client_id"));
    }
}
