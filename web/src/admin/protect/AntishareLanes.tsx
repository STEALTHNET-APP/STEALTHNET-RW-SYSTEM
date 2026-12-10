import { Fragment, useState, type CSSProperties } from 'react';
import { count, dayMonthNumeric, timeHM } from '../../lib/format';
import { chartOf, type Strip } from './shareLanes';
import { countryText, dayText, ipsText, laneName, type Evidence, type Lane } from './shareModel';
import { captions, common, sameDay, share, ticks, type Span } from './shareTime';

type Props = { evidence: Evidence; close: boolean; phone?: boolean };

function place(span: Span, range: Span): CSSProperties {
  const left = share(span.from, range);
  return { left: `min(${left}%, 100% - var(--as-least))`, width: `${share(span.to, range) - left}%` };
}

function day(at: number): string {
  return dayMonthNumeric(new Date(at).toISOString());
}

function clock(at: number): string {
  return timeHM(new Date(at).toISOString());
}

function between(span: Span, dated: boolean): string {
  const text = (at: number) => (dated ? `${day(at)} ${clock(at)}` : clock(at));
  return `${text(span.from)}–${text(span.to)}`;
}

function Ticks({ range, narrow }: { range: Span; narrow: boolean }) {
  return ticks(range, narrow).map((mark) => <span key={mark.at} className="as-tick" style={{ left: `${share(mark.at, range)}%` }} />);
}

type BarsProps = { strip: Strip; range: Span; hot: Span[]; dated: boolean; phone: boolean };

function Bars({ strip, range, hot, dated, phone }: BarsProps) {
  return (
    <span className="as-bars" aria-hidden="true">
      {phone ? <Ticks range={range} narrow /> : null}
      {strip.bars.map((bar) => {
        const title = between(bar, dated);
        return (
          <Fragment key={bar.from}>
            <span className="as-bar" style={place(bar, range)} title={title} />
            {common(bar, hot).map((part) => (
              <span key={part.from} className="as-bar on" style={place(part, range)} title={title} />
            ))}
          </Fragment>
        );
      })}
      {strip.weak.map((bar) => (
        <span key={bar.from} className="as-bar weak" style={place(bar, range)} title={between(bar, dated)} />
      ))}
    </span>
  );
}

function laneSub(lane: Lane): string {
  return [countryText(lane.country), ipsText(lane.ips)].filter(Boolean).join(', ');
}

function heard({ bars, weak }: Strip, dated: boolean): string {
  return `В сети: ${[...bars, ...weak].map((bar) => between(bar, dated)).join(', ')}`;
}

function Legend({ hot, strips }: { hot: Span[]; strips: Strip[] }) {
  return (
    <div className="as-legend" aria-hidden="true">
      {hot.length ? (
        <span>
          <i className="on" />
          сетей больше, чем устройств
        </span>
      ) : null}
      {strips.some((strip) => strip.bars.length) ? (
        <span>
          <i />в пределах тарифа
        </span>
      ) : null}
      {strips.some((strip) => strip.weak.length) ? (
        <span>
          <i className="weak" />
          не в счёт
        </span>
      ) : null}
    </div>
  );
}

export function AntishareLanes({ evidence, close, phone = false }: Props) {
  const [open, setOpen] = useState(false);
  const { range, now, hot, strips } = chartOf(evidence, close);
  const dated = range.to - range.from > 36 * 3_600_000 || !sameDay(range.to, Date.parse(evidence.to));
  const counted = strips.filter((strip) => strip.bars.length > 0);
  const rest = strips.length - counted.length;
  const folded = phone && counted.length > 0 && rest > 0;
  const legend = <Legend hot={hot} strips={strips} />;
  const axis = (
    <div className="as-axis" aria-hidden="true">
      {captions(range, phone, !now).map((mark) => (
        <span key={mark.at} style={{ left: `${share(mark.at, range)}%` }}>
          {mark.kind === 'day' ? day(mark.at) : clock(mark.at)}
        </span>
      ))}
      <span className="as-axis-now">{now ? 'сейчас' : dayText(new Date(range.to).toISOString())}</span>
    </div>
  );
  return (
    <>
      {phone ? legend : null}
      <div className={phone ? 'as-lanes phone' : 'as-lanes'}>
        {phone ? (
          axis
        ) : (
          <div className="as-back" aria-hidden="true">
            {hot.map((span) => (
              <span key={span.from} className="as-hot" style={place(span, range)} />
            ))}
            <Ticks range={range} narrow={false} />
          </div>
        )}
        <ul className="as-rows">
          {(folded && !open ? counted : strips).map((strip) => {
            const { lane } = strip;
            return (
              <li key={`${lane.name ?? ''}${lane.country ?? ''}${lane.kind}${lane.ips[0] ?? ''}`} className="as-lane">
                <span className="as-lane-who">
                  <b>{laneName(lane)}</b>
                  <span className={phone ? 'hp-note muted' : 'pr-sub'}>
                    {phone ? countryText(lane.country) : strip.bars.length ? laneSub(lane) : `${laneSub(lane)}. Не в счёт`}
                  </span>
                  <span className="sr-only">
                    {strip.bars.length ? '' : 'Не в счёт. '}
                    {heard(strip, dated)}
                  </span>
                </span>
                <Bars strip={strip} range={range} hot={hot} dated={dated} phone={phone} />
              </li>
            );
          })}
        </ul>
        {phone ? null : axis}
      </div>
      {folded ? (
        <button type="button" className="as-fold press" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? 'Свернуть' : `Ещё ${count(rest, 'сеть', 'сети', 'сетей')} не в счёт`}
        </button>
      ) : null}
      {evidence.more_lanes > 0 ? <p className="as-more muted">И ещё {count(evidence.more_lanes, 'сеть', 'сети', 'сетей')}, адреса ниже</p> : null}
      {phone ? null : legend}
    </>
  );
}
