import { count, dateLong, days, timeHM } from '../../lib/format';
import { hotOf, spanOf, type Chart, type Look, type Piece, type Strip } from './shareLanes';
import { countryText, laneName, laneSub, upper, type Evidence, type Lane, type Mark } from './shareModel';
import { common, lasting, sameDay, share, type Span } from './shareTime';

const MINUTE = 60_000;
const GAP = 12;

export const LEAST = 4;

export type BarTip = { title: string; sub: string; when: string; look: Look; text: string };

export type MomentTip = {
  title: string;
  lanes: Array<{ name: string; sub: string }>;
  weak: string;
  text: string;
  notes: string[];
};

type Moment = { at: number; hot: Span | null; lanes: Lane[]; weak: Lane[] };

export type LegendItem = { look: Look | 'back'; text: string };

type Box = { left: number; top: number; right: number; bottom: number };

function clock(at: number): string {
  return timeHM(new Date(at).toISOString());
}

function date(at: number): string {
  return dateLong(new Date(at).toISOString(), false);
}

function stamp(at: number, now: number): string {
  return sameDay(at, now) ? clock(at) : `${date(at)}, ${clock(at)}`;
}

export function spanText({ from, to }: Span, whole: Span): string {
  const now = whole.to;
  const live = to >= now;
  if (from <= whole.from) {
    return live ? '' : `до ${stamp(to, now)}`;
  }
  if (live) {
    return `с ${stamp(from, now)}`;
  }
  if (!sameDay(from, to)) {
    return `${date(from)}, ${clock(from)} – ${date(to)}, ${clock(to)}`;
  }
  const times = clock(from) === clock(to) ? clock(from) : `${clock(from)}–${clock(to)}`;
  return sameDay(to, now) ? times : `${date(to)}, ${times}`;
}

export function lengthText({ from, to }: Span): string {
  const minutes = Math.floor(to / MINUTE) - Math.floor(from / MINUTE);
  const hours = Math.floor(minutes / 60);
  const hourText = (n: number) => (n ? count(n, 'час', 'часа', 'часов') : '');
  const minuteText = (n: number) => (n ? count(n, 'минута', 'минуты', 'минут') : '');
  const parts = hours < 24 ? [hourText(hours), minuteText(minutes % 60)] : [days(Math.floor(hours / 24)), hourText(hours % 24)];
  return parts.filter(Boolean).join(' ');
}

export function whenText(bar: Span, whole: Span): string {
  const text = upper(spanText(bar, whole));
  const live = bar.to >= whole.to;
  if (bar.from <= whole.from) {
    return live ? `${upper(lasting(whole.to - whole.from))}, до сих пор` : `${text}, подключение началось раньше`;
  }
  const length = lengthText(bar);
  if (live) {
    return [`${text} до сих пор`, length].filter(Boolean).join(', ');
  }
  return `${text}, ${length || 'замечена один раз'}`;
}

function kindsIn(evidence: Evidence, span: Span): string[] {
  return [...new Set(evidence.hot.filter((hot) => common(span, [spanOf(hot)]).length > 0).map((hot) => hot.kind))];
}

function causeText(kinds: string[]): string {
  const networks = kinds.includes('networks');
  if (kinds.includes('countries')) {
    return networks ? 'сетей больше, чем устройств в тарифе, и страны разные' : 'подключения сразу из разных стран';
  }
  return networks ? 'сетей больше, чем устройств в тарифе' : '';
}

function hotText(hot: Span, kinds: string[], whole: Span): string {
  const when = ['Нарушение', spanText(hot, whole)].filter(Boolean).join(' ');
  return [when, causeText(kinds)].filter(Boolean).join(': ');
}

const WHY: Record<Mark, string> = {
  counted: '',
  mobile: 'мобильный интернет, это может быть тот же телефон',
  shared: 'общий адрес, с него выходят и другие клиенты',
  hosting: 'хостинг или другой VPN',
  cdn: 'служебный адрес',
};

function whyNot(lane: Lane): string {
  return ['Не в счёт', WHY[lane.mark]].filter(Boolean).join(': ');
}

function pieceText(lane: Lane, piece: Piece, evidence: Evidence): string {
  if (piece.look === 'weak') {
    return whyNot(lane);
  }
  const whole = spanOf(evidence);
  if (piece.look === 'hot') {
    const hot = hotOf(evidence).find((span) => common(piece, [span]).length > 0) ?? piece;
    return hotText(hot, kindsIn(evidence, piece), whole);
  }
  const part = piece.from > piece.bar.from || piece.to < piece.bar.to;
  return part ? `${upper(spanText(piece, whole))} без нарушения` : 'Без нарушения';
}

export function barTip({ lane }: Strip, piece: Piece, evidence: Evidence): BarTip {
  return {
    title: laneName(lane),
    sub: laneSub(lane),
    when: whenText(piece.bar, spanOf(evidence)),
    look: piece.look,
    text: pieceText(lane, piece, evidence),
  };
}

function inside({ from, to }: Span, at: number): boolean {
  return from <= at && at <= to;
}

export function momentAt({ range, hot, strips }: Chart, aimed: number, slack = 0): Moment {
  const thin = strips
    .flatMap((strip) => [...strip.bars, ...strip.weak])
    .filter((span) => span.to < aimed && aimed <= span.from + slack)
    .map((span) => span.to);
  const seen = thin.length ? Math.max(...thin) : aimed;
  const at = aimed >= range.to - slack ? range.to : seen;
  const on = strips.filter((strip) => strip.bars.some((span) => inside(span, at)));
  return {
    at,
    hot: hot.find((span) => inside(span, at)) ?? null,
    lanes: on.map((strip) => strip.lane),
    weak: strips.filter((strip) => !on.includes(strip) && strip.weak.some((span) => inside(span, at))).map((strip) => strip.lane),
  };
}

export function momentTip({ at, hot, lanes, weak }: Moment, evidence: Evidence, limit: number): MomentTip {
  const whole = spanOf(evidence);
  const time = `${sameDay(at, whole.to) ? '' : `${date(at)} `}в ${clock(at)}`;
  const twin = (lane: Lane) => lanes.filter((other) => laneName(other) === laneName(lane)).length > 1;
  const kinds = kindsIn(evidence, { from: at, to: at });
  const lands = new Set(lanes.map((lane) => lane.country).filter(Boolean));
  const plain = (kinds.includes('networks') && lanes.length > limit) || (kinds.includes('countries') && lands.size > 1);
  return {
    title: lanes.length + weak.length ? `Подключены ${time}` : `${upper(time)} подключений не видно`,
    lanes: lanes.map((lane) => ({ name: laneName(lane), sub: twin(lane) ? laneSub(lane) : countryText(lane.country) })),
    weak: weak.length ? `Не в счёт: ${weak.map(laneName).join('; ')}` : '',
    text: hot ? hotText(hot, kinds.length ? kinds : kindsIn(evidence, hot), whole) : '',
    notes: [hot && !plain ? 'Перерывы короче получаса нарушение не прерывают' : '', evidence.more_lanes > 0 ? 'Показаны не все сети' : ''].filter(Boolean),
  };
}

const CAUSES = [
  ['networks', 'сетей больше, чем устройств'],
  ['countries', 'разные страны в одно время'],
] as const;

export function legendOf({ range, hot, strips }: Chart, evidence: Evidence, phone: boolean): LegendItem[] {
  const looks = new Set(strips.flatMap((strip) => strip.pieces.map((piece) => piece.look)));
  const kinds = kindsIn(evidence, range);
  const causes = CAUSES.filter(([kind]) => kinds.includes(kind)).map(([, text]) => text);
  const main = ['нарушение', causes.join(', или ')].filter(Boolean).join(': ');
  const out: LegendItem[] = [];
  if (looks.has('hot')) {
    out.push({ look: 'hot', text: main });
  }
  if (hot.length > 0 && !phone) {
    out.push({ look: 'back', text: looks.has('hot') ? 'всё время нарушения' : main });
  }
  if (looks.has('calm')) {
    out.push({ look: 'calm', text: 'без нарушения' });
  }
  if (looks.has('weak')) {
    out.push({ look: 'weak', text: 'не в счёт' });
  }
  return out;
}

export function timeAt(x: number, range: Span, width: number): number {
  return range.from + Math.min(1, Math.max(0, x / Math.max(1, width))) * (range.to - range.from);
}

export function drawn(span: Span, range: Span, width: number): { left: number; right: number } {
  const px = (at: number) => (share(at, range) / 100) * width;
  const left = Math.min(px(span.from), Math.max(0, width - LEAST));
  return { left, right: Math.max(px(span.to), left + LEAST) };
}

const ORDER: Look[] = ['hot', 'weak', 'calm'];

export function nearest(pieces: Piece[], range: Span, width: number, x: number, reach: number): { piece: Piece; at: number; x: number } | null {
  let best: Piece | null = null;
  let least = reach;
  for (const piece of pieces) {
    const { left, right } = drawn(piece, range, width);
    const far = Math.max(left - x, x - right, 0);
    if (far < least || (far === least && (!best || ORDER.indexOf(piece.look) < ORDER.indexOf(best.look)))) {
      best = piece;
      least = far;
    }
  }
  if (!best) {
    return null;
  }
  const { left, right } = drawn(best, range, width);
  const at = Math.min(best.to, range.to, Math.max(best.from, range.from, timeAt(x, range, width)));
  return { piece: best, at, x: Math.min(right, Math.max(left, x)) };
}

function fit(value: number, length: number, from: number, to: number): number {
  return Math.max(from, Math.min(value, to - length));
}

export function placed(
  anchor: { x: number; top: number; bottom: number },
  size: { width: number; height: number },
  room: Box,
  moment: boolean,
  phone: boolean,
): { left: number; top: number } {
  if (moment && !phone) {
    const top = fit((anchor.top + anchor.bottom - size.height) / 2, size.height, room.top, room.bottom);
    const after = anchor.x + GAP;
    const before = anchor.x - GAP - size.width;
    if (after + size.width <= room.right) {
      return { left: after, top };
    }
    if (before >= room.left) {
      return { left: before, top };
    }
  }
  const above = anchor.top - GAP - size.height;
  const below = anchor.bottom + GAP;
  const high = above >= room.top || (below + size.height > room.bottom && anchor.top - room.top >= room.bottom - anchor.bottom);
  const top = high ? above : below;
  return {
    left: fit(anchor.x - size.width / 2, size.width, room.left, room.right),
    top: moment ? fit(top, size.height, room.top, room.bottom) : top,
  };
}
