use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ActiveCut {
    pub id: i64,
    pub subscription_id: i64,
    pub cut_squad: Uuid,
    pub fallback_squad: Option<Uuid>,
    pub gave_fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CutPlan {
    Change { squads: Vec<Uuid>, gave: bool },
    Missing,
    OnlySquad,
}

pub fn same(a: &[Uuid], b: &[Uuid]) -> bool {
    let sorted = |list: &[Uuid]| {
        let mut list = list.to_vec();
        list.sort_unstable();
        list.dedup();
        list
    };
    sorted(a) == sorted(b)
}

pub fn plan_cut(
    current: &[Uuid],
    squad: Uuid,
    fallback: Option<Uuid>,
    others: &[ActiveCut],
) -> CutPlan {
    if !current.contains(&squad) && !others.iter().any(|o| o.cut_squad == squad) {
        return CutPlan::Missing;
    }
    let mut squads: Vec<Uuid> = current.iter().copied().filter(|s| *s != squad).collect();
    let give = fallback.filter(|y| {
        *y != squad && !squads.contains(y) && !others.iter().any(|o| o.cut_squad == *y)
    });
    squads.extend(give);
    if squads.is_empty() {
        return CutPlan::OnlySquad;
    }
    CutPlan::Change {
        squads,
        gave: give.is_some(),
    }
}

pub fn give_back(current: &[Uuid], closing: &[ActiveCut], left: &[ActiveCut]) -> Vec<Uuid> {
    let mut squads: Vec<Uuid> = current
        .iter()
        .copied()
        .filter(|squad| {
            !closing
                .iter()
                .any(|c| c.gave_fallback && c.fallback_squad == Some(*squad))
                || left.iter().any(|o| o.fallback_squad == Some(*squad))
        })
        .collect();
    for cut in closing {
        if !squads.contains(&cut.cut_squad) && !left.iter().any(|o| o.cut_squad == cut.cut_squad) {
            squads.push(cut.cut_squad);
        }
    }
    squads
}

pub fn inherits(closing: &ActiveCut, left: &[ActiveCut]) -> Option<i64> {
    closing
        .fallback_squad
        .filter(|_| closing.gave_fallback)
        .and_then(|squad| {
            left.iter()
                .find(|o| o.fallback_squad == Some(squad))
                .map(|o| o.id)
        })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shown {
    pub squads: Vec<Uuid>,
    pub kept: Vec<(i64, bool)>,
    pub closed: Vec<i64>,
}

pub fn show(target: &[Uuid], cuts: &[ActiveCut]) -> Shown {
    let mut squads = target.to_vec();
    let mut kept = Vec::new();
    let mut closed = Vec::new();
    for cut in cuts {
        let others: Vec<ActiveCut> = cuts
            .iter()
            .filter(|o| o.id != cut.id && target.contains(&o.cut_squad))
            .cloned()
            .collect();
        if !target.contains(&cut.cut_squad) {
            closed.push(cut.id);
            continue;
        }
        match plan_cut(&squads, cut.cut_squad, cut.fallback_squad, &others) {
            CutPlan::Change { squads: next, gave } => {
                squads = next;
                kept.push((cut.id, gave));
            }
            CutPlan::Missing | CutPlan::OnlySquad => closed.push(cut.id),
        }
    }
    Shown {
        squads,
        kept,
        closed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn cut(n: i64, squad: u128, fallback: Option<u128>, gave: bool) -> ActiveCut {
        ActiveCut {
            id: n,
            subscription_id: 1,
            cut_squad: id(squad),
            fallback_squad: fallback.map(id),
            gave_fallback: gave,
        }
    }

    #[test]
    fn снимается_только_выбранный_сквад_и_возвращается_на_место() {
        let current = [id(1), id(2)];
        let plan = plan_cut(&current, id(2), Some(id(9)), &[]);
        let CutPlan::Change { squads, gave } = plan else {
            panic!("{plan:?}");
        };
        assert_eq!((squads.as_slice(), gave), ([id(1), id(9)].as_slice(), true));
        let back = give_back(&squads, &[cut(1, 2, Some(9), true)], &[]);
        assert!(same(&back, &current), "{back:?}");
        assert_eq!(
            give_back(&current, &[cut(1, 2, Some(9), true)], &[]),
            current,
            "повторный возврат ничего не меняет"
        );
    }

    #[test]
    fn своя_заглушка_клиента_и_единственный_сквад_не_пропадают() {
        let plan = plan_cut(&[id(1), id(2), id(9)], id(2), Some(id(9)), &[]);
        assert_eq!(
            plan,
            CutPlan::Change {
                squads: vec![id(1), id(9)],
                gave: false
            }
        );
        let back = give_back(&[id(1), id(9)], &[cut(1, 2, Some(9), false)], &[]);
        assert!(same(&back, &[id(1), id(2), id(9)]));
        assert_eq!(plan_cut(&[id(2)], id(2), None, &[]), CutPlan::OnlySquad);
        assert_eq!(plan_cut(&[id(1)], id(2), None, &[]), CutPlan::Missing);
    }

    #[test]
    fn два_правила_на_один_сквад_возвращают_его_после_последнего() {
        let first = cut(1, 2, Some(9), true);
        let plan = plan_cut(
            &[id(1), id(9)],
            id(2),
            Some(id(9)),
            std::slice::from_ref(&first),
        );
        assert_eq!(
            plan,
            CutPlan::Change {
                squads: vec![id(1), id(9)],
                gave: false
            }
        );
        let second = cut(2, 2, Some(9), false);
        let kept = give_back(
            &[id(1), id(9)],
            std::slice::from_ref(&first),
            std::slice::from_ref(&second),
        );
        assert_eq!(kept, [id(1), id(9)]);
        assert_eq!(inherits(&first, std::slice::from_ref(&second)), Some(2));
        let last = cut(2, 2, Some(9), true);
        assert!(same(&give_back(&kept, &[last], &[]), &[id(1), id(2)]));
    }

    #[test]
    fn новые_сквады_тарифа_показываются_с_учётом_снятых() {
        let cuts = [cut(1, 2, Some(9), true), cut(2, 3, None, false)];
        let shown = show(&[id(1), id(2), id(4)], &cuts);
        assert!(same(&shown.squads, &[id(1), id(4), id(9)]));
        assert_eq!(shown.kept, [(1, true)]);
        assert_eq!(shown.closed, [2], "сквада больше нет в тарифе");
        let only = show(&[id(3)], &cuts[1..]);
        assert_eq!(only.squads, [id(3)]);
        assert_eq!(only.closed, [2]);
    }
}
