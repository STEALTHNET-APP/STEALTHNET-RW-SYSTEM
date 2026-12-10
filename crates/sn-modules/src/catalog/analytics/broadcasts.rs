use super::labels;
use super::lists::BUYERS_SET;
use super::metric::{Column, Detail, Group, ListRef, Metric, Row, Unit, num};
use super::query::local_day;
use super::tab::Ctx;
use crate::catalog::broadcast::sales::{self, PeriodRow, Source, Span};
use sn_store::StoreResult;

const NOTE: &str = "Сообщения, отправленные за период, и кто оплатил за 7 дней после них. Если клиент за это время получил несколько рассылок, покупка засчитывается последней. Рассылки последних 7 дней ещё считаем.";

pub async fn build(c: &Ctx<'_>) -> StoreResult<Option<Group>> {
    let mut conn = c.store.conn().await?;
    if !sales::any(&mut conn).await? {
        return Ok(None);
    }
    let offset = c.range.offset;
    let span = Span {
        from: c.range.start(),
        to: c.range.end(),
    };
    let rows = sales::period(&mut conn, span, c.currency, |at| {
        labels::date_text(local_day(at, offset))
    })
    .await?;
    let before = match c.range.prev_window() {
        Some((from, to)) => Some(num(sales::bought(&mut conn, Span { from, to }).await?)),
        None => None,
    };
    let bought: i64 = rows.iter().map(|r| r.buyers).sum();
    let revenue: i64 = rows.iter().map(|r| r.revenue).sum();
    let table = Detail::table(
        vec![
            Column::new("Получили", Unit::Count),
            Column::new("Купили", Unit::Count).share_of(0),
            Column::new("Выручка", Unit::Money),
        ],
        rows.iter().map(|r| line(r, c)).collect(),
    )
    .summed()
    .footnote(Some(NOTE.into()));
    let metric = Metric::new(
        "broadcasts",
        "Купили после рассылок",
        Unit::Count,
        Some(num(bought)),
    )
    .prev(before)
    .note_opt(
        (revenue > 0).then(|| format!("на {}", labels::money_short(num(revenue), c.currency))),
    )
    .note_opt(c.filters.ignored(&[]))
    .detail(table);
    Ok(Some(Group::new(Some("Рассылки"), vec![metric])))
}

fn line(r: &PeriodRow, c: &Ctx<'_>) -> Row {
    let slice = match r.source {
        Source::Once(id) => format!("once:{id}"),
        Source::Rule(id) => format!("rule:{id}"),
    };
    Row {
        label: r.label.clone(),
        sub: r.sub.clone(),
        cells: vec![
            Some(num(r.reached)),
            Some(num(r.buyers)),
            Some(num(r.revenue)),
        ],
        list: (r.buyers > 0).then(|| {
            ListRef::clients(BUYERS_SET)
                .slice(slice)
                .dates(c.range.dates.from, c.range.dates.to)
        }),
        children: Vec::new(),
    }
}
