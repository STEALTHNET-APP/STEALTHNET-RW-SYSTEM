import { useState, type PointerEvent } from 'react';
import { groupDigits, NBSP, timeHM } from '../../lib/format';
import { useWidth } from '../analytics/charts';
import { packetsText, percent, speed, type DaySeries } from './servers';

type Values = Array<number | null>;

const MEGABIT = 8 / 1e6;

export function Spark({ values, bad }: { values: Values; bad: boolean }) {
  const width = 120;
  const height = 28;
  const max = Math.max(1, ...values.map((v) => v ?? 0));
  const x = (i: number) => (i / Math.max(1, values.length - 1)) * (width - 6) + 1;
  const y = (v: number) => height - 3 - (v / max) * (height - 6);
  const last = values[values.length - 1];
  return (
    <svg className={bad ? 'sv-spark bad' : 'sv-spark'} width={width} height={height} aria-hidden="true">
      <path d={linePath(values, x, y)} />
      {last !== null && last !== undefined ? <circle cx={x(values.length - 1)} cy={y(last)} r={3} /> : null}
    </svg>
  );
}

function linePath(values: Values, x: (i: number) => number, y: (v: number) => number): string {
  let out = '';
  let pen = false;
  values.forEach((v, i) => {
    if (v === null || v === undefined) {
      pen = false;
      return;
    }
    out += `${pen ? 'L' : 'M'}${x(i).toFixed(1)},${y(v).toFixed(1)}`;
    pen = true;
  });
  return out;
}

function areaPath(values: Values, x: (i: number) => number, y: (v: number) => number, base: number): string {
  let out = '';
  let start = -1;
  const close = (end: number) => {
    if (start >= 0) {
      out += `L${x(end).toFixed(1)},${base}L${x(start).toFixed(1)},${base}Z`;
      start = -1;
    }
  };
  values.forEach((v, i) => {
    if (v === null || v === undefined) {
      close(i - 1);
      return;
    }
    out += `${start < 0 ? 'M' : 'L'}${x(i).toFixed(1)},${y(v).toFixed(1)}`;
    if (start < 0) {
      start = i;
    }
  });
  close(values.length - 1);
  return out;
}

function megabits(value: number): string {
  return value >= 10 ? groupDigits(Math.round(value)) : String(Math.round(value * 10) / 10).replace('.', ',');
}

function niceCeil(value: number): number {
  const power = 10 ** Math.floor(Math.log10(Math.max(value, 1)));
  for (const k of [1, 2, 2.5, 4, 5, 8, 10]) {
    if (k * power >= value) {
      return k * power;
    }
  }
  return 10 * power;
}

type Series = { label: string; values: Values; kind: 'main' | 'second' | 'peak' };

type ChartProps = {
  title: string;
  series: Series[];
  show: (value: number) => string;
  axis: (value: number) => string;
  fixed?: number;
  unit?: number;
  day: DaySeries;
  hover: number | null;
  onHover: (index: number | null) => void;
};

function Chart({ title, series, show, axis, fixed, unit = 1, day, hover, onHover }: ChartProps) {
  const [ref, width] = useWidth<HTMLDivElement>();
  const n = day.cpu.length;
  const left = 62;
  const top = 6;
  const plot = 104;
  const height = top + plot + 22;
  const inner = Math.max(0, width - left - 6);
  const peak = Math.max(0, ...series.flatMap((s) => s.values.map((v) => v ?? 0)));
  const ceil = fixed ?? niceCeil((peak || 1) * unit) / unit;
  const x = (i: number) => left + (n > 1 ? (i / (n - 1)) * inner : 0);
  const y = (v: number) => top + plot - (Math.min(v, ceil) / ceil) * plot;
  const start = Date.parse(day.from);
  const at = (i: number) => new Date(start + i * day.step * 1000).toISOString();
  const place = (iso: string) => Math.max(0, Math.min(n - 1, (Date.parse(iso) - start) / (day.step * 1000)));
  const ticks: number[] = [];
  for (let i = 0; i < n; i += 1) {
    const date = new Date(start + i * day.step * 1000);
    if (date.getMinutes() === 0 && date.getHours() % (width < 420 ? 6 : 4) === 0) {
      ticks.push(i);
    }
  }
  const index = hover === null ? null : Math.max(0, Math.min(n - 1, hover));
  const move = (event: PointerEvent<SVGSVGElement>) => {
    const box = event.currentTarget.getBoundingClientRect();
    const ratio = (event.clientX - box.left - left) / Math.max(1, inner);
    onHover(Math.max(0, Math.min(n - 1, Math.round(ratio * (n - 1)))));
  };
  const latest = (values: Values) => [...values].reverse().find((v) => v !== null && v !== undefined) ?? null;
  return (
    <figure className="sv-chart">
      <figcaption>
        <span className="sv-ctitle">{title}</span>
        <span className="sv-keys">
          {series
            .filter((s) => s.kind !== 'peak' || index !== null)
            .map((s) => {
              const value = index === null ? latest(s.values) : (s.values[index] ?? null);
              return (
                <span key={s.label} className={`sv-key ${s.kind}`}>
                  <i aria-hidden="true" />
                  {s.label} <b>{value === null ? '—' : show(value)}</b>
                </span>
              );
            })}
        </span>
      </figcaption>
      <div ref={ref} className="sv-plot" style={{ height }}>
        {width > 0 ? (
          <svg width={width} height={height} role="img" aria-label={`${title} за сутки`} onPointerMove={move} onPointerLeave={() => onHover(null)}>
            {day.spans.map((span) => {
              const a = x(place(span.from));
              const b = x(span.to ? place(span.to) : n - 1);
              return <rect key={span.from} x={a} y={top} width={Math.max(3, b - a)} height={plot} className={`sv-band ${span.kind}`} />;
            })}
            {[0, 0.5, 1].map((k) => (
              <g key={k}>
                <line x1={left} x2={width - 6} y1={y(ceil * k)} y2={y(ceil * k)} className={k === 0 ? 'an-grid strong' : 'an-grid'} />
                <text x={left - 8} y={y(ceil * k) + 4} textAnchor="end" className="an-axis">
                  {axis(ceil * k)}
                </text>
              </g>
            ))}
            {ticks.map((i) => (
              <text key={i} x={x(i)} y={height - 4} textAnchor="middle" className="an-axis">
                {timeHM(at(i))}
              </text>
            ))}
            {series
              .filter((s) => s.kind === 'peak')
              .map((s) => (
                <path key={s.label} d={areaPath(s.values, x, y, top + plot)} className="sv-peak" />
              ))}
            {series
              .filter((s) => s.kind !== 'peak')
              .reverse()
              .map((s) => (
                <path key={s.label} d={linePath(s.values, x, y)} className={`sv-line ${s.kind}`} />
              ))}
            {index !== null ? <line x1={x(index)} x2={x(index)} y1={top} y2={top + plot} className="sv-cross" /> : null}
            {index !== null
              ? series
                  .filter((s) => s.kind !== 'peak')
                  .map((s) => {
                    const v = s.values[index];
                    return v === null || v === undefined ? null : <circle key={s.label} cx={x(index)} cy={y(v)} r={4} className={`sv-dot ${s.kind}`} />;
                  })
              : null}
          </svg>
        ) : null}
      </div>
    </figure>
  );
}

export function DayCharts({ day }: { day: DaySeries }) {
  const [hover, setHover] = useState<number | null>(null);
  const common = { day, hover, onHover: setHover };
  const moment = hover === null ? null : new Date(Date.parse(day.from) + Math.min(hover, day.cpu.length - 1) * day.step * 1000).toISOString();
  const spans = [
    day.spans.some((s) => s.kind === 'attack') ? { kind: 'attack', label: 'атака' } : null,
    day.spans.some((s) => s.kind === 'lost') ? { kind: 'lost', label: 'не было связи' } : null,
  ].filter((s) => s !== null);
  return (
    <div className="inf-col" style={{ gap: 12 }}>
      <div className="sv-dayhead">
        <h3>{moment ? `За сутки · ${timeHM(moment)}` : 'За сутки'}</h3>
        {spans.map((s) => (
          <span key={s.kind} className="sv-key">
            <i className={`band ${s.kind}`} aria-hidden="true" />
            {s.label}
          </span>
        ))}
      </div>
      <div className="sv-charts">
        <Chart
          {...common}
          title="Сеть, Мбит/с"
          series={[
            { label: 'принято', values: day.rx, kind: 'main' },
            { label: 'отдано', values: day.tx, kind: 'second' },
            { label: 'пик', values: day.rx_peak, kind: 'peak' },
          ]}
          show={speed}
          axis={(v) => megabits(v * MEGABIT)}
          unit={MEGABIT}
        />
        <Chart
          {...common}
          title="Процессор"
          series={[
            { label: 'занят', values: day.cpu, kind: 'main' },
            { label: 'забрал хостер', values: day.steal, kind: 'second' },
            { label: 'пик', values: day.cpu_peak, kind: 'peak' },
          ]}
          show={percent}
          axis={(v) => `${v}${NBSP}%`}
          fixed={100}
        />
        <Chart {...common} title="Входящие пакеты" series={[{ label: 'в секунду', values: day.packets, kind: 'main' }]} show={packetsText} axis={(v) => (v === 0 ? '0' : packetsText(v))} />
        <Chart {...common} title="Память" series={[{ label: 'занято', values: day.memory, kind: 'main' }]} show={percent} axis={(v) => `${v}${NBSP}%`} fixed={100} />
      </div>
    </div>
  );
}
