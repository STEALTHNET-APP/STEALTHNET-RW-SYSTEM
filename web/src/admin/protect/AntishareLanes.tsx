import { Fragment, useEffect, useMemo, useRef, useState, type CSSProperties, type FocusEvent, type KeyboardEvent, type MouseEvent } from 'react';
import { count, dayMonthNumeric, timeHM } from '../../lib/format';
import { AntishareTip, type Anchor } from './AntishareTip';
import { chartOf, spanOf, type Chart, type Piece, type Strip } from './shareLanes';
import { countryText, dayText, laneKey, laneName, laneSub, type Evidence } from './shareModel';
import { barTip, drawn, LEAST, legendOf, momentAt, momentTip, nearest, spanText, timeAt, type BarTip, type LegendItem, type MomentTip } from './shareTip';
import { captions, common, share, ticks, type Span } from './shareTime';

const NEAR_Y = 8;
const NEAR_X = 5;
const FINGER = 16;

type Props = { evidence: Evidence; limit: number; close: boolean; phone?: boolean };

type Shown = { tip: BarTip | MomentTip; anchor: Anchor; at: number; lane: string; piece: Piece | null; by: 'mouse' | 'touch' | 'keys' };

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

function Ticks({ range, narrow }: { range: Span; narrow: boolean }) {
  return ticks(range, narrow).map((mark) => <span key={mark.at} className="as-tick" style={{ left: `${share(mark.at, range)}%` }} />);
}

function Cross({ at, range }: { at: number | null; range: Span }) {
  return at === null ? null : <span className="as-cross" style={{ left: `${share(at, range)}%` }} />;
}

type BarsProps = { strip: Strip; chart: Chart; phone: boolean; at: number | null; picked: Piece | null };

function Bars({ strip, chart: { range, hot }, phone, at, picked }: BarsProps) {
  return (
    <span className="as-bars" aria-hidden="true">
      {phone ? <Ticks range={range} narrow /> : null}
      {strip.bars.map((bar) => (
        <Fragment key={bar.from}>
          <span className="as-bar" style={place(bar, range)} />
          {common(bar, hot).map((part) => (
            <span key={part.from} className="as-bar on" style={place(part, range)} />
          ))}
        </Fragment>
      ))}
      {strip.weak.map((bar) => (
        <span key={bar.from} className="as-bar weak" style={place(bar, range)} />
      ))}
      {picked ? <span className="as-pick" style={place(picked, range)} /> : null}
      {phone ? <Cross at={at} range={range} /> : null}
    </span>
  );
}

function heard({ bars, weak }: Strip, whole: Span): string {
  return `В сети: ${[...bars, ...weak].map((bar) => spanText(bar, whole) || 'всё время').join(', ')}`;
}

function Legend({ items }: { items: LegendItem[] }) {
  return items.length ? (
    <div className="as-legend" aria-hidden="true">
      {items.map(({ look, text }) => (
        <span key={look}>
          <i className={`as-key ${look}`} />
          {text}
        </span>
      ))}
    </div>
  ) : null;
}

export function AntishareLanes({ evidence, limit, close, phone = false }: Props) {
  const [open, setOpen] = useState(false);
  const [shown, setShown] = useState<Shown | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const chart = useMemo(() => chartOf(evidence, close), [evidence, close]);
  const { range, now, hot, strips } = chart;
  const whole = spanOf(evidence);
  const counted = strips.filter((strip) => strip.bars.length > 0);
  const rest = strips.length - counted.length;
  const folded = phone && counted.length > 0 && rest > 0;
  const tipped = shown !== null;
  const hide = () => setShown(null);

  useEffect(() => {
    const node = box.current;
    if (!node) {
      return;
    }
    const observer = new ResizeObserver(() => setShown(null));
    observer.observe(node);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!tipped) {
      return;
    }
    const away = (event: Event) => {
      if (!(event.target instanceof Node && box.current?.contains(event.target))) {
        setShown(null);
      }
    };
    const escape = (event: globalThis.KeyboardEvent) => {
      if (event.key === 'Escape') {
        setShown(null);
      }
    };
    document.addEventListener('pointerdown', away);
    document.addEventListener('keydown', escape);
    return () => {
      document.removeEventListener('pointerdown', away);
      document.removeEventListener('keydown', escape);
    };
  }, [tipped]);

  const frame = (row: Element) => {
    const bars = row.querySelector('.as-bars')?.getBoundingClientRect();
    const name = row.querySelector('.as-lane-who')?.getBoundingClientRect();
    const origin = box.current?.getBoundingClientRect();
    if (!bars || !name || !origin) {
      return null;
    }
    const top = (phone ? name.top : bars.top) - origin.top;
    return { bars, origin, at: (x: number) => ({ x: bars.left - origin.left + x, top, bottom: bars.bottom - origin.top }) };
  };

  const point = (event: MouseEvent<HTMLLIElement>, strip: Strip) => {
    const found = frame(event.currentTarget);
    if (!found) {
      return;
    }
    const { bars, origin } = found;
    const x = event.clientX - bars.left;
    if (!phone && x < -NEAR_X) {
      hide();
      return;
    }
    const named = event.target instanceof Element && event.target.closest('.as-lane-who') !== null;
    const level = event.clientY >= bars.top - NEAR_Y && event.clientY <= bars.bottom + NEAR_Y;
    const reach = phone ? (named ? Infinity : FINGER) : level ? NEAR_X : -1;
    const lane = laneKey(strip.lane);
    const by = event.type === 'pointermove' || shown?.by === 'mouse' ? 'mouse' : 'touch';
    const hit = nearest(strip.pieces, range, bars.width, x, reach);
    if (hit) {
      setShown({ tip: barTip(strip, hit.piece, evidence), anchor: found.at(hit.x), at: hit.at, lane, piece: hit.piece, by });
      return;
    }
    const moment = momentAt(chart, timeAt(x, range, bars.width), (LEAST / Math.max(1, bars.width)) * (range.to - range.from));
    const spot = found.at(Math.min(bars.width, Math.max(0, x)));
    const y = event.clientY - origin.top;
    setShown({ tip: momentTip(moment, evidence, limit), anchor: phone ? spot : { ...spot, top: y, bottom: y }, at: moment.at, lane, piece: null, by });
  };

  const pick = (row: HTMLElement, strip: Strip, piece: Piece | undefined) => {
    const found = frame(row);
    if (!found || !piece) {
      return;
    }
    const { left, right } = drawn(piece, range, found.bars.width);
    setShown({ tip: barTip(strip, piece, evidence), anchor: found.at((left + right) / 2), at: piece.from, lane: laneKey(strip.lane), piece, by: 'keys' });
  };

  const main = ({ pieces }: Strip) => pieces.find((piece) => piece.look === 'hot') ?? pieces[0];

  const focus = (event: FocusEvent<HTMLLIElement>, strip: Strip) => {
    if (event.currentTarget.matches(':focus-visible')) {
      pick(event.currentTarget, strip, main(strip));
    }
  };

  const step = (event: KeyboardEvent<HTMLLIElement>, strip: Strip) => {
    const by = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0;
    if (!by || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) {
      return;
    }
    event.preventDefault();
    const last = shown?.lane === laneKey(strip.lane) ? shown.piece : null;
    const index = last ? strip.pieces.findIndex((piece) => piece.from === last.from && piece.look === last.look) : -1;
    pick(event.currentTarget, strip, index < 0 ? main(strip) : strip.pieces[Math.min(strip.pieces.length - 1, Math.max(0, index + by))]);
  };

  const at = shown && shown.by !== 'keys' ? shown.at : null;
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
      <Legend items={legendOf(chart, evidence, phone)} />
      <div ref={box} className={phone ? 'as-lanes phone' : 'as-lanes'}>
        {phone ? (
          axis
        ) : (
          <div className="as-back" aria-hidden="true">
            {hot.map((span) => (
              <span key={span.from} className="as-hot" style={place(span, range)} />
            ))}
            <Ticks range={range} narrow={false} />
            <Cross at={at} range={range} />
          </div>
        )}
        <ul className="as-rows" onPointerLeave={() => (shown?.by === 'mouse' ? hide() : undefined)}>
          {(folded && !open ? counted : strips).map((strip) => {
            const { lane } = strip;
            const key = laneKey(lane);
            return (
              <li
                key={key}
                className="as-lane"
                tabIndex={0}
                onPointerMove={(event) => (event.pointerType === 'touch' ? undefined : point(event, strip))}
                onClick={(event) => point(event, strip)}
                onFocus={(event) => focus(event, strip)}
                onKeyDown={(event) => step(event, strip)}
                onBlur={hide}
              >
                <span className="as-lane-who">
                  <b>{laneName(lane)}</b>
                  <span className={phone ? 'hp-note muted' : 'pr-sub'}>
                    {phone ? countryText(lane.country) : strip.bars.length ? laneSub(lane) : `${laneSub(lane)}. Не в счёт`}
                  </span>
                  <span className="sr-only">
                    {strip.bars.length ? '' : 'Не в счёт. '}
                    {heard(strip, whole)}
                  </span>
                </span>
                <Bars strip={strip} chart={chart} phone={phone} at={at} picked={shown?.lane === key ? shown.piece : null} />
              </li>
            );
          })}
        </ul>
        {phone ? null : axis}
        {shown ? <AntishareTip tip={shown.tip} anchor={shown.anchor} phone={phone} onClose={hide} /> : null}
        <span className="sr-only" aria-live="polite">
          {shown?.by === 'keys' && 'when' in shown.tip ? `${shown.tip.when}. ${shown.tip.text}` : ''}
        </span>
      </div>
      {folded ? (
        <button type="button" className="as-fold press" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? 'Свернуть' : `Ещё ${count(rest, 'сеть', 'сети', 'сетей')} не в счёт`}
        </button>
      ) : null}
      {evidence.more_lanes > 0 ? <p className="as-more muted">И ещё {count(evidence.more_lanes, 'сеть', 'сети', 'сетей')}, адреса ниже</p> : null}
    </>
  );
}
