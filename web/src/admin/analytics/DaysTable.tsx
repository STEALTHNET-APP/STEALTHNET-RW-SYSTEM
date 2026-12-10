import './days.css';
import { useState } from 'react';
import { Icon } from '../../lib/icons';
import type { Currency } from '../../lib/types';
import { bucketLabel, stepNames, stepsFor } from './days';
import { format, periodText, type DayColumn, type DayRow, type Days, type ListRef, type Query, type Step, type TabReport, type Unit } from './model';

type Props = {
  days: Days;
  report: TabReport;
  setQ: (next: Partial<Query>) => void;
  onList: (ref: ListRef, title: string) => void;
  busy: boolean;
  phone?: boolean;
};

const PARTS: Array<[string, number[]]> = [
  ['Деньги', [0, 1, 2]],
  ['Клиенты', [3, 4, 5]],
  ['Продления', [6, 7]],
];

const SHORT: Record<string, string> = { 'Средний чек': 'Чек', 'Новые клиенты': 'Новые', 'Первые оплаты': 'Первые' };

function cellText(value: number | null | undefined, unit: Unit, currency: Currency): string {
  if (unit !== 'count' || typeof value !== 'number' || Number.isInteger(value)) {
    return format(value, unit, currency);
  }
  return value < 100 ? value.toFixed(1).replace('.', ',') : format(Math.round(value), unit, currency);
}

function Steps({ report, setQ, phone }: { report: TabReport; setQ: Props['setQ']; phone?: boolean }) {
  const { from, to, step } = report.range;
  const steps = stepsFor(from, to);
  if (steps.length < 2) {
    return null;
  }
  if (phone) {
    return (
      <label className="anp-chip wide">
        <select value={step} onChange={(e) => setQ({ step: e.target.value as Step })} aria-label="Шаг таблицы">
          {steps.map(([s, name]) => (
            <option key={s} value={s}>
              {name}
            </option>
          ))}
        </select>
        <Icon name="chevron-down" size={16} stroke={2.2} />
      </label>
    );
  }
  return (
    <div className="segs small" role="group" aria-label="Шаг таблицы">
      {steps.map(([s, name]) => (
        <button key={s} type="button" aria-pressed={step === s} onClick={() => setQ({ step: s })}>
          {name}
        </button>
      ))}
    </div>
  );
}

export function DaysTable({ days, report, setQ, onList, busy, phone }: Props) {
  const [part, setPart] = useState(0);
  const { currency, range } = report;
  const names = stepNames(range.step);
  const shown = phone ? (PARTS[part]?.[1] ?? []) : days.columns.map((_, i) => i);
  const top = Math.max(1, ...days.rows.map((r) => r.cells[0] ?? 0));
  const value = (cells: Array<number | null>, i: number, col: DayColumn, from: string, to: string) => {
    const text = cellText(cells[i], col.unit, currency);
    const list = col.list;
    return list && cells[i] ? (
      <button type="button" className="dt-num" onClick={() => onList({ ...list, from, to }, `${col.title} · ${periodText(from, to)}`)}>
        {text}
      </button>
    ) : (
      text
    );
  };
  const line = (cells: Array<number | null>, from: string, to: string, bar: boolean) =>
    shown.map((i) => {
      const col = days.columns[i];
      return col ? (
        <td key={i} className={cells[i] === 0 ? 'r num dt-zero' : 'r num'}>
          {value(cells, i, col, from, to)}
          {bar && phone && i === 0 ? (
            <span className="dt-bar" aria-hidden="true">
              <span style={{ width: `${(Math.max(0, cells[0] ?? 0) / top) * 100}%` }} />
            </span>
          ) : null}
        </td>
      ) : null;
    });
  const label = (r: DayRow) => {
    const l = bucketLabel(r.from, r.to, range.step, range.today);
    return (
      <span className="dt-day">
        {l.main}
        {l.week ? <span className="dt-week">{l.week}</span> : null}
        {r.live ? <span className="dt-live">идёт</span> : null}
      </span>
    );
  };
  const table = (
    <table className={phone ? 'dt dt-ptable' : 'dt'}>
      <thead>
        <tr>
          <th scope="col">{names.head}</th>
          {shown.map((i) => (
            <th key={i} scope="col" className="r">
              {phone ? (SHORT[days.columns[i]?.title ?? ''] ?? days.columns[i]?.title) : days.columns[i]?.title}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        <tr className="dt-total">
          <td>Итого</td>
          {line(days.total, range.from, range.to, false)}
        </tr>
        {days.average ? (
          <tr className="dt-avg">
            <td>{phone ? names.average : names.averageLong}</td>
            {shown.map((i) => (
              <td key={i} className="r num">
                {cellText(days.average?.[i], days.columns[i]?.unit ?? 'count', currency)}
              </td>
            ))}
          </tr>
        ) : null}
        {days.rows.map((r) => (
          <tr key={r.from}>
            <td>{label(r)}</td>
            {line(r.cells, r.from, r.to, true)}
          </tr>
        ))}
      </tbody>
    </table>
  );
  if (phone) {
    return (
      <div className={busy ? 'anp-body busy' : 'anp-body'} aria-busy={busy}>
        <Steps report={report} setQ={setQ} phone />
        <div className="segs dt-parts" role="group" aria-label="Столбцы">
          {PARTS.map(([name], i) => (
            <button key={name} type="button" aria-pressed={part === i} onClick={() => setPart(i)}>
              {name}
            </button>
          ))}
        </div>
        <div className="hp-card dt-pcard">{table}</div>
        {days.note ? <p className="anp-note">{days.note}</p> : null}
      </div>
    );
  }
  return (
    <section className={busy ? 'card dt-card busy' : 'card dt-card'} aria-busy={busy}>
      <div className="dt-top">
        <span className="ax-sub">{periodText(range.from, range.to)}</span>
        <Steps report={report} setQ={setQ} />
      </div>
      {table}
      {days.note ? <p className="ax-note muted dt-note">{days.note}</p> : null}
    </section>
  );
}
