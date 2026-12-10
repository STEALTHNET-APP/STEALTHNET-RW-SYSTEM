import type { Line, Table } from './lines';
import type { Breakdown, BRow, Column, Row, Unit } from './model';

export type Cell = string | number | null;

type Cells = Array<number | null>;
type Text = (value: number | null | undefined, unit: Unit) => string;
type Share = (cells: Cells, col: Column, i: number) => string | null;

export function tableRows(d: Table, lines: Line<Row>[], text: Text, share: Share): Cell[][] {
  const subs = lines.some(({ row }) => row.sub || row.children?.some((ch) => ch.sub));
  const line = (label: string, sub: string | undefined, cells: Cells): Cell[] => [
    label,
    ...(subs ? [sub ?? ''] : []),
    ...d.columns.flatMap((col, i) => {
      const v = text(cells[i] ?? null, col.unit);
      return col.share_of === undefined ? [v] : [v, share(cells, col, i) ?? ''];
    }),
  ];
  return [
    ['', ...(subs ? [''] : []), ...d.columns.flatMap((col) => (col.share_of === undefined ? [col.title] : [col.title, `${col.title}, доля`]))],
    ...lines.flatMap(({ row }) => [line(row.label, row.sub, row.cells), ...(row.children ?? []).map((ch) => line(`  ${ch.label}`, ch.sub, ch.cells))]),
  ];
}

export function breakdownRows(b: Breakdown, lines: Line<BRow>[], unit: Unit, text: Text): Cell[][] {
  return [
    [b.title, 'Значение', 'Штук', 'Прошлый период'],
    ...lines.map(({ row }) => [row.label, text(row.value, unit), row.count ?? '', row.prev === undefined ? '' : text(row.prev, unit)]),
  ];
}
