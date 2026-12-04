import type { ClientBonus, ClientPayment } from './payments';

export type HistoryRow = { kind: 'payment'; payment: ClientPayment } | { kind: 'bonus'; bonus: ClientBonus };

function at(iso: string): number {
  return new Date(iso).getTime();
}

export function historyRows(items: ClientPayment[], bonuses: ClientBonus[], more: boolean): HistoryRow[] {
  const queue = [...bonuses].sort((a, b) => at(b.created_at) - at(a.created_at));
  const rows: HistoryRow[] = [];
  for (const payment of items) {
    const when = at(payment.created_at);
    let bonus = queue[0];
    while (bonus && at(bonus.created_at) >= when) {
      rows.push({ kind: 'bonus', bonus });
      queue.shift();
      bonus = queue[0];
    }
    rows.push({ kind: 'payment', payment });
  }
  if (!more) {
    for (const bonus of queue) {
      rows.push({ kind: 'bonus', bonus });
    }
  }
  return rows;
}
