import type { ClientPath } from '../clients/filters';
import type { Cell } from './csvTable';

export type PathList = { kind: 'payments' | 'clients'; set: string; slice?: string; from?: string; to?: string; title?: string };
export type Stop = { key: string; count: number; text: string; lost: boolean; most: boolean; list?: PathList; write?: ClientPath };
export type PathStep = { key: string; title: string; value: number; share?: number; passed?: number; note?: string; stops: Stop[] };
export type PurchaseRow = { key: string; title: string; total: number; channels: number[]; stop?: Stop };
export type PathReport = {
  journey: { steps: PathStep[]; clicks?: { clicks: number; came: number }; note?: string };
  purchases: { first: PurchaseRow[]; again: PurchaseRow[]; channels: string[]; since?: string; complete: boolean };
  ignored?: string;
};

export type Passed = { share: number | null; low: boolean };

const LOW_GAP = 10;
const LOW_BASE = 20;

function part(value: number, base: number): number | null {
  return base > 0 ? (value / base) * 100 : null;
}

export function column(row: PurchaseRow, i: number): number {
  return i === 0 ? row.total : (row.channels[i - 1] ?? 0);
}

export function passed(rows: PurchaseRow[], at: number, col: number): Passed {
  const now = rows[at];
  const before = rows[at - 1];
  if (!now || !before) {
    return { share: null, low: false };
  }
  const share = part(column(now, col), column(before, col));
  const all = part(now.total, before.total);
  const low = col > 0 && share !== null && all !== null && column(before, col) >= LOW_BASE && all - share >= LOW_GAP;
  return { share, low };
}

export function writeQuery(path: ClientPath): string {
  return new URLSearchParams({ path: JSON.stringify(path) }).toString();
}

export function sinceText(p: PathReport['purchases'], day: (iso: string) => string): string | null {
  if (!p.complete) {
    return p.since
      ? `Здесь пока только счета и оплаты: первые шаги записываются с ${day(p.since)}.`
      : 'Здесь пока только счета и оплаты: первые шаги начали записываться после обновления и появятся, как только клиенты откроют тарифы.';
  }
  return p.since ? `Шаги покупки записываются с ${day(p.since)}, поэтому более ранние дни сюда не вошли.` : null;
}

function percent(value: number | null | undefined): string {
  return value === null || value === undefined ? '' : value.toFixed(1).replace('.', ',');
}

export function pathRows(path: PathReport): Cell[][] {
  const out: Cell[][] = [['Путь клиента'], ['Шаг', 'Дошли', 'От пришедших, %', 'С прошлого шага, %', 'Остановились', 'Сколько']];
  path.journey.steps.forEach((s, i) => {
    out.push([s.title, s.value, percent(s.share), percent(path.journey.steps[i - 1]?.passed), '', '']);
    s.stops.forEach((stop) => out.push(['', '', '', '', stop.text, stop.count]));
  });
  const block = (title: string, rows: PurchaseRow[]) => {
    out.push([], [title], ['Шаг', 'Всего', ...path.purchases.channels, 'Бросили', 'Сколько']);
    rows.forEach((r) => out.push([r.title, r.total, ...r.channels, r.stop?.text ?? '', r.stop?.count ?? '']));
  };
  block('Путь покупки: первая покупка', path.purchases.first);
  block('Путь покупки: продление', path.purchases.again);
  return out;
}
