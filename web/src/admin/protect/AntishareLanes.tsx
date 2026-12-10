import type { CSSProperties } from 'react';
import { count, dayMonthNumeric, timeHM } from '../../lib/format';
import { countryText, ipsText, laneName, type Evidence, type Lane } from './shareModel';
import { captions, common, merged, share, ticks, type Span } from './shareTime';

type Props = { evidence: Evidence; phone?: boolean };

function spanOf(span: { from: string; to: string }): Span {
  return { from: Date.parse(span.from), to: Date.parse(span.to) };
}

function place(span: Span, range: Span): CSSProperties {
  const left = share(span.from, range);
  return { left: `${left}%`, width: `${share(span.to, range) - left}%` };
}

function clock(at: number, long: boolean): string {
  const iso = new Date(at).toISOString();
  return long ? `${dayMonthNumeric(iso)} ${timeHM(iso)}` : timeHM(iso);
}

function between(span: Span, long: boolean): string {
  return `${clock(span.from, long)}–${clock(span.to, long)}`;
}

function Bars({ lane, range, hot, long }: { lane: Lane; range: Span; hot: Span[]; long: boolean }) {
  return (
    <span className="as-bars" aria-hidden="true">
      {lane.bars.map((raw) => {
        const bar = spanOf(raw);
        const title = between(bar, long);
        return raw.counted ? (
          <span key={`b${bar.from}`}>
            <span className="as-bar" style={place(bar, range)} title={title} />
            {common(bar, hot).map((part) => (
              <span key={part.from} className="as-bar on" style={place(part, range)} title={title} />
            ))}
          </span>
        ) : (
          <span key={`w${bar.from}`} className="as-bar weak" style={place(bar, range)} title={title} />
        );
      })}
    </span>
  );
}

function laneSub(lane: Lane): string {
  return [countryText(lane.country), ipsText(lane.ips)].filter(Boolean).join(', ');
}

function heard(lane: Lane, long: boolean): string {
  return lane.bars.length ? `В сети: ${lane.bars.map((bar) => between(spanOf(bar), long)).join(', ')}` : 'В сети не было';
}

export function AntishareLanes({ evidence, phone = false }: Props) {
  const range = spanOf(evidence);
  const long = range.to - range.from > 36 * 3_600_000;
  const hot = merged(evidence.hot.map(spanOf));
  return (
    <div className={phone ? 'as-lanes phone' : 'as-lanes'}>
      <div className="as-back" aria-hidden="true">
        {hot.map((span) => (
          <span key={span.from} className="as-hot" style={place(span, range)} />
        ))}
        {phone ? null : ticks(range, false).map((mark) => <span key={mark.at} className="as-tick" style={{ left: `${share(mark.at, range)}%` }} />)}
      </div>
      <ul className="as-rows">
        {evidence.lanes.map((lane) => (
          <li key={`${lane.name ?? ''}${lane.country ?? ''}${lane.kind}${lane.ips[0] ?? ''}`} className="as-lane">
            <span className="as-lane-who">
              <b>{laneName(lane)}</b>
              <span className={phone ? 'hp-note muted' : 'pr-sub'}>
                {phone ? (lane.counted ? countryText(lane.country) : 'не в счёт') : lane.counted ? laneSub(lane) : `${laneSub(lane)}. Не в счёт`}
              </span>
              <span className="sr-only">{heard(lane, long)}</span>
            </span>
            <Bars lane={lane} range={range} hot={hot} long={long} />
          </li>
        ))}
      </ul>
      <div className="as-axis" aria-hidden="true">
        {captions(range, phone).map((mark) => (
          <span key={mark.at} style={{ left: `${share(mark.at, range)}%` }}>
            {mark.kind === 'day' ? dayMonthNumeric(new Date(mark.at).toISOString()) : timeHM(new Date(mark.at).toISOString())}
          </span>
        ))}
        <span className="as-axis-now">сейчас</span>
      </div>
      {evidence.more_lanes > 0 ? <p className="as-more muted">И ещё {count(evidence.more_lanes, 'сеть', 'сети', 'сетей')}, адреса ниже</p> : null}
    </div>
  );
}
