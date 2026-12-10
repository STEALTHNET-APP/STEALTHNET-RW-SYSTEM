import type { BRow, Breakdown, Column, Detail, ListRef, Row } from './model';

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

export function linkColumn(columns: Column[]): number {
  return columns.find((col) => col.share_of !== undefined)?.share_of ?? 0;
}

export function cellList(row: Row, columns: Column[], i: number): ListRef | undefined {
  const value = row.cells[i];
  if (!row.list || value === null || value === undefined) {
    return undefined;
  }
  const set = columns[i]?.list;
  if (set) {
    return value > 0 ? { ...row.list, set } : undefined;
  }
  return i === linkColumn(columns) ? row.list : undefined;
}
