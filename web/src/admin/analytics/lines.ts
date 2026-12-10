import type { BRow, Breakdown, Detail, Row } from './model';

export type Table = Extract<Detail, { type: 'table' }>;
export type Line<T> = { row: T; total: boolean };

export const TOTAL = 'Итого';

export function tableLines(d: Table): Line<Row>[] {
  const rows = d.rows.map((row) => ({ row, total: false }));
  return d.total ? [{ row: d.total, total: true }, ...rows] : rows;
}

export function breakdownLines(b: Breakdown): Line<BRow>[] {
  const rows = b.rows.map((row) => ({ row, total: false }));
  return b.total ? [{ row: { key: 'total', label: TOTAL, ...b.total }, total: true }, ...rows] : rows;
}
