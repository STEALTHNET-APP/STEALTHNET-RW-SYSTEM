import { groupDigits, money } from '../../lib/format';
import type { Currency } from '../../lib/types';

export type Sales = { reached: number; buyers: number; before: number; revenue?: number; counting: boolean };
export type OnceSales = Sales & { id: number };
export type RuleSales = { id: number; total: Sales; recent: Sales };
export type SalesList<T> = { currency: Currency; money: boolean; items: T[] };

const NB = '\u00a0';

export function revenueText(sales: Sales, currency: Currency): string | null {
  return sales.revenue === undefined ? null : money({ minor: sales.revenue, currency });
}

export function shareText(part: number, whole: number): string {
  if (whole <= 0) {
    return '—';
  }
  const share = (part / whole) * 100;
  const digits = share > 0 && share < 10 ? 1 : 0;
  return `${share.toFixed(digits).replace('.', ',').replace(/,0$/, '')}${NB}%`;
}

export function boughtText(sales: Sales, currency: Currency): string {
  const revenue = revenueText(sales, currency);
  const head = `купили ${groupDigits(sales.buyers)}`;
  return sales.buyers > 0 && revenue !== null ? `${head} на${NB}${revenue}` : head;
}

export function onceLine(sales: Sales, currency: Currency): string {
  const text = boughtText(sales, currency);
  const line = `${text.charAt(0).toUpperCase()}${text.slice(1)}`;
  return sales.counting ? `${line}, ещё считаем` : line;
}

export function ruleLine(sales: RuleSales, currency: Currency): string {
  const total = boughtText(sales.total, currency);
  if (sales.total.buyers === 0) {
    return total;
  }
  return `${total}, за${NB}30${NB}дней ${boughtText(sales.recent, currency).replace('купили ', '')}`;
}

export function missing(ids: number[], known: Iterable<number>): number[] {
  const have = new Set(known);
  return ids.filter((id) => !have.has(id)).slice(0, 200);
}
