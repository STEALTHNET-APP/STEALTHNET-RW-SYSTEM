import type { Currency } from '../../lib/types';
import { csvCell } from './csvCell';
import { breakdownRows, tableRows, type Cell } from './csvTable';
import { daysRows } from './days';
import { breakdownLines, tableLines } from './lines';
import { pathRows } from './path';
import { format, shareOf, type Metric, type TabReport } from './model';

function plain(value: number | null | undefined, unit: Metric['unit'], currency: Currency): string {
  if (value === null || value === undefined) {
    return '';
  }
  if (unit === 'money') {
    const major = value / 100;
    return currency === 'RUB' ? String(Math.round(major)) : major.toFixed(2).replace('.', ',');
  }
  if (unit === 'percent') {
    return value.toFixed(1).replace('.', ',');
  }
  return format(value, unit, currency).replace(/\s/g, '');
}

export function saveFile(title: string, ext: string, blob: Blob): void {
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = `${title.replace(/[\\/:*?"<>|]+/g, ' ').trim() || 'analytics'}.${ext}`;
  document.body.appendChild(a);
  a.click();
  a.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function downloadRows(title: string, rows: Cell[][]): void {
  const text = `﻿${rows.map((r) => r.map(csvCell).join(';')).join('\r\n')}\r\n`;
  saveFile(title, 'csv', new Blob([text], { type: 'text/csv;charset=utf-8' }));
}

export function metricRows(metric: Metric, report: TabReport): Cell[][] {
  const c = report.currency;
  const d = metric.detail;
  if (d.type === 'days') {
    return daysRows(d, report.range.step, (v, unit) => (unit === 'count' && v !== null && !Number.isInteger(v) ? String(v).replace('.', ',') : plain(v, unit, c)));
  }
  const out: Cell[][] = [[metric.title, plain(metric.value, metric.unit, c), metric.note ?? '']];
  switch (d.type) {
    case 'series':
      out.push([]);
      out.push(['Дата', 'Значение', d.prev.length ? 'Прошлый период' : '']);
      d.points.forEach((p, i) => out.push([p.at, plain(p.value, metric.unit, c), d.prev[i] ? plain(d.prev[i].value, metric.unit, c) : '']));
      for (const b of d.breakdowns) {
        out.push([]);
        out.push(...breakdownRows(b, breakdownLines(b), metric.unit, (v, unit) => plain(v, unit, c)));
      }
      break;
    case 'table':
      out.push([]);
      out.push(...tableRows(d, tableLines(d), (v, unit) => plain(v, unit, c), shareOf));
      break;
    case 'bars':
      out.push([]);
      d.bars.forEach((b) => out.push([b.label, b.value]));
      break;
    case 'cohorts':
      out.push([]);
      out.push(['Месяц первой оплаты', 'Клиентов', ...Array.from({ length: d.columns }, (_, k) => `Через ${k + 1} мес., клиентов`)]);
      d.rows.forEach((r) => out.push([r.month, r.size, ...r.kept.map((v) => v ?? '')]));
      out.push([]);
      out.push(['Месяц первой оплаты', 'Клиентов', ...Array.from({ length: d.columns }, (_, k) => `Через ${k + 1} мес., выручка`)]);
      d.rows.forEach((r) => out.push([r.month, r.size, ...r.money.map((v) => (v === null ? '' : plain(v, 'money', c)))]));
      break;
    default:
      break;
  }
  return out;
}

export function tabRows(report: TabReport): Cell[][] {
  if (report.path) {
    return pathRows(report.path);
  }
  const c = report.currency;
  const out: Cell[][] = [['Показатель', 'Значение', 'Прошлый период', 'Заметка']];
  for (const g of report.groups) {
    for (const m of g.metrics) {
      out.push([g.title ? `${g.title}: ${m.title}` : m.title, plain(m.value, m.unit, c), plain(m.prev ?? null, m.unit, c), m.note ?? '']);
    }
  }
  return out;
}
