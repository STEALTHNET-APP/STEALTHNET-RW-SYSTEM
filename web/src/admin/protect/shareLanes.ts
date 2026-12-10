import type { Evidence, Lane } from './shareModel';
import { common, fitted, focused, merged, without, type Span } from './shareTime';

export type Look = 'hot' | 'calm' | 'weak';

export type Piece = Span & { look: Look; bar: Span };

export type Strip = { lane: Lane; bars: Span[]; weak: Span[]; pieces: Piece[] };

export type Chart = { range: Span; now: boolean; hot: Span[]; strips: Strip[] };

export function spanOf(span: { from: string; to: string }): Span {
  return { from: Date.parse(span.from), to: Date.parse(span.to) };
}

export function hotOf(evidence: Evidence): Span[] {
  return merged(evidence.hot.map(spanOf));
}

function pieces(bars: Span[], weak: Span[], hot: Span[]): Piece[] {
  return [
    ...bars.flatMap((bar) => [
      ...common(bar, hot).map((part) => ({ ...part, look: 'hot' as const, bar })),
      ...without(bar, hot).map((part) => ({ ...part, look: 'calm' as const, bar })),
    ]),
    ...weak.map((bar) => ({ ...bar, look: 'weak' as const, bar })),
  ].sort((a, b) => a.from - b.from || a.to - b.to);
}

export function chartOf(evidence: Evidence, close: boolean): Chart {
  const whole = spanOf(evidence);
  const hot = hotOf(evidence);
  const draw = (range: Span): Chart => {
    const inside = (span: Span) => common(span, [range]).length > 0;
    const strips = evidence.lanes.map((lane) => {
      const spans = (counted: boolean) => lane.bars.filter((bar) => bar.counted === counted).map(spanOf);
      const all = spans(true);
      const bars = all.filter(inside);
      const weak = spans(false)
        .flatMap((bar) => without(bar, all))
        .filter(inside);
      return { lane, bars, weak, pieces: pieces(bars, weak, hot).filter(inside) };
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
