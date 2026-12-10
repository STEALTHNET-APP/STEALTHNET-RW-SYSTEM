import type { Evidence, Lane } from './shareModel';
import { common, fitted, focused, merged, without, type Span } from './shareTime';

export type Strip = { lane: Lane; bars: Span[]; weak: Span[] };

export type Chart = { range: Span; now: boolean; hot: Span[]; strips: Strip[] };

export function spanOf(span: { from: string; to: string }): Span {
  return { from: Date.parse(span.from), to: Date.parse(span.to) };
}

export function chartOf(evidence: Evidence, close: boolean): Chart {
  const whole = spanOf(evidence);
  const hot = merged(evidence.hot.map(spanOf));
  const draw = (range: Span): Chart => {
    const inside = (span: Span) => common(span, [range]).length > 0;
    const strips = evidence.lanes.map((lane) => {
      const spans = (counted: boolean) => lane.bars.filter((bar) => bar.counted === counted).map(spanOf);
      const bars = spans(true);
      return { lane, bars: bars.filter(inside), weak: spans(false).flatMap((bar) => without(bar, bars)).filter(inside) };
    });
    return {
      range,
      now: range.to === whole.to,
      hot: hot.filter(inside),
      strips: [...strips.filter((strip) => strip.bars.length > 0), ...strips.filter((strip) => strip.bars.length === 0 && strip.weak.length > 0)],
    };
  };
  const spot = close ? focused(whole, hot) : null;
  const near = spot ? draw(spot) : null;
  return near?.strips.length ? near : draw(fitted(whole, [...hot, ...evidence.lanes.flatMap((lane) => lane.bars.map(spanOf))]));
}
