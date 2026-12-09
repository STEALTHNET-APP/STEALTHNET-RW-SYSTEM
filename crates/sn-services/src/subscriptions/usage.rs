use chrono::NaiveDate;
use serde::Serialize;
use sn_remnawave::{DateRange, UserUsage};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsageView {
    pub from: NaiveDate,
    pub days: Vec<u64>,
    pub nodes: Vec<NodeUsageView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeUsageView {
    pub name: String,
    pub country_code: String,
    pub total_bytes: u64,
    pub days: Vec<u64>,
}

fn bytes(value: f64) -> u64 {
    value.max(0.0) as u64
}

pub(super) fn usage_view(usage: &UserUsage, range: DateRange) -> UsageView {
    let length = usize::try_from((range.end - range.start).num_days()).map_or(1, |days| days + 1);
    let place = |index: usize| match usage.categories.get(index) {
        Some(day) => match NaiveDate::parse_from_str(day, "%Y-%m-%d") {
            Ok(date) => usize::try_from((date - range.start).num_days()).ok(),
            Err(_) => Some(index),
        },
        None => Some(index),
    };
    let by_day = |values: &[f64]| {
        let mut days = vec![0; length];
        for (index, value) in values.iter().enumerate() {
            if let Some(day) = place(index).and_then(|day| days.get_mut(day)) {
                *day = bytes(*value);
            }
        }
        days
    };
    UsageView {
        from: range.start,
        days: by_day(&usage.sparkline_data),
        nodes: usage
            .series
            .iter()
            .map(|node| NodeUsageView {
                name: node.name.clone(),
                country_code: node.country_code.clone(),
                total_bytes: bytes(node.total),
                days: by_day(&node.data),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sn_remnawave::NodeUsageSeries;
    use uuid::Uuid;

    fn day(value: &str) -> NaiveDate {
        value.parse().unwrap()
    }

    fn node(name: &str, total: f64, data: Vec<f64>) -> NodeUsageSeries {
        NodeUsageSeries {
            uuid: Uuid::from_u128(1),
            name: name.into(),
            country_code: "NL".into(),
            total,
            data,
        }
    }

    fn range() -> DateRange {
        DateRange {
            start: day("2026-11-29"),
            end: day("2026-12-02"),
        }
    }

    #[test]
    fn дни_встают_на_свои_даты_а_пропуски_остаются_нулями() {
        let usage = UserUsage {
            categories: vec!["2026-11-30".into(), "2026-12-02".into()],
            sparkline_data: vec![300.0, 50.9],
            series: vec![node("NL-1", 350.0, vec![300.0, 50.9])],
            ..Default::default()
        };
        let view = usage_view(&usage, range());
        assert_eq!(view.from, day("2026-11-29"));
        assert_eq!(view.days, vec![0, 300, 0, 50]);
        assert_eq!(view.nodes[0].days, vec![0, 300, 0, 50]);
        assert_eq!(view.nodes[0].total_bytes, 350);
    }

    #[test]
    fn лишние_дни_и_отрицательные_значения_не_ломают_сводку() {
        let usage = UserUsage {
            categories: vec!["2026-11-28".into(), "2026-11-29".into()],
            sparkline_data: vec![900.0, -5.0, 7.0, 8.0, 9.0, 10.0],
            ..Default::default()
        };
        let view = usage_view(&usage, range());
        assert_eq!(view.days, vec![0, 0, 7, 8]);
        assert!(view.nodes.is_empty());
    }

    #[test]
    fn без_данных_все_дни_нулевые() {
        let view = usage_view(&UserUsage::default(), range());
        assert_eq!(view.days, vec![0, 0, 0, 0]);
    }
}
