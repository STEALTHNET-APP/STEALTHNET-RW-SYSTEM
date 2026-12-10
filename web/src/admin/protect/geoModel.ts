import { count, dateLong, days, NBSP, plural } from '../../lib/format';
import { PLACES, WORLD } from './geoLand';
import type { NetKind } from './shareModel';

export const GEOGRAPHY_LEAD = 'Откуда подключаются клиенты. Считается по адресам, которые собирает «Анти-шаринг».';

export const COUNTRIES_SHORT = 8;
export const OPERATORS_SHORT = 8;
export const HOSTS_SHORT = 5;

export type Period = 'day' | 'week' | 'all';

export type Country = { code: string; clients: number };

export type Operator = { name: string; country: string | null; kind: NetKind; clients: number };

export type Host = { name: string; clients: number };

export type Geography = {
  clients: number;
  hosted: number;
  lost: number;
  countries: Country[];
  operators: Operator[];
  hosts: Host[];
  since: string | null;
  keep_days: number;
  ready: boolean;
  problem: string | null;
};

const DAY_MS = 86_400_000;

export function periods(keepDays: number): Array<{ key: Period; label: string }> {
  const out: Array<{ key: Period; label: string }> = [{ key: 'day', label: 'Сутки' }];
  if (keepDays > 7) {
    out.push({ key: 'week', label: 'Неделя' });
  }
  if (keepDays > 1) {
    out.push({ key: 'all', label: days(keepDays) });
  }
  return out;
}

export function settled(period: Period, keepDays: number): Period {
  if (periods(keepDays).some((choice) => choice.key === period)) {
    return period;
  }
  return keepDays > 1 ? 'all' : 'day';
}

function spanText(period: Period, found: Geography, now: number): string {
  const shown = settled(period, found.keep_days);
  const span = shown === 'day' ? 1 : shown === 'week' ? 7 : found.keep_days;
  if (found.since && now - Date.parse(found.since) < span * DAY_MS) {
    return `С ${dateLong(found.since)}`;
  }
  return shown === 'day' ? 'За сутки' : shown === 'week' ? 'За неделю' : `За ${days(found.keep_days)}`;
}

export function headText(found: Geography, period: Period, now = Date.now()): string {
  if (!found.clients) {
    return found.since ? `${spanText(period, found, now)} никто не подключался` : 'Пока пусто: адреса появятся после первой проверки';
  }
  const from = found.countries.length ? ` из ${count(found.countries.length, 'страны', 'стран', 'стран')}` : '';
  const came = plural(found.clients, 'подключался', 'подключались', 'подключались');
  return `${spanText(period, found, now)} ${came} ${count(found.clients, 'клиент', 'клиента', 'клиентов')}${from}`;
}

export function shareText(clients: number, of: number): string {
  const percent = of > 0 ? (clients / of) * 100 : 0;
  return percent > 0 && percent < 1 ? `<1${NBSP}%` : `${Math.round(percent)}${NBSP}%`;
}

function shortNames(): Intl.DisplayNames | null {
  try {
    return new Intl.DisplayNames(['ru'], { type: 'region', style: 'short' });
  } catch {
    return null;
  }
}

const NAMES = shortNames();
const SHORTER: Record<string, string> = { ZA: 'ЮАР', CF: 'ЦАР' };

export function placeName(code: string): string {
  try {
    return SHORTER[code] ?? NAMES?.of(code) ?? code;
  } catch {
    return code;
  }
}

export function lostText(clients: number): string {
  return `У ${count(clients, 'клиента', 'клиентов', 'клиентов')} страна не определилась`;
}

export function hostedText(clients: number): string {
  return `${count(clients, 'клиент', 'клиента', 'клиентов')}. Откуда такие подключения на самом деле, не видно`;
}

export function bridgeLikely(found: Geography): boolean {
  return found.hosted >= 10 && found.hosted * 5 >= found.clients;
}

export function operatorNote(operator: Operator, home: string | null): string {
  const kind = operator.kind === 'home' ? 'домашний' : operator.kind === 'mobile' ? 'мобильный' : '';
  const place = operator.country && operator.country !== home ? placeName(operator.country) : '';
  return [kind, place].filter(Boolean).join(', ');
}

export function operatorsIn(found: Geography, code: string | null): Operator[] {
  return code ? found.operators.filter((operator) => operator.country === code) : found.operators;
}

export type Frame = { x: number; y: number; width: number; height: number };

export type Dot = Country & { x: number; y: number; r: number };

export type Label = { code: string; text: string; x: number; y: number; anchor: 'start' | 'middle' | 'end'; inside: boolean };

export type Plan = { frame: Frame; unit: number; font: number; dots: Dot[]; labels: Label[] };

type Box = { left: number; right: number; top: number; bottom: number };

const RATIO = WORLD.width / WORLD.height;
const FRAME_LEAST = 900;
const FRAME_PAD = 120;
const DOT_LEAST = 2.8;
const DOT_MOST = 38;
const NARROW = 500;
const LABELS_FIRST = 3;
const LABEL_ROOM = 44;
const LABEL_GAP = 6;

function within(value: number, low: number, high: number): number {
  return Math.min(Math.max(value, low), high);
}

export function frameOf(spots: Array<{ x: number; y: number }>): Frame {
  if (!spots.length) {
    return { x: 0, y: 0, width: WORLD.width, height: WORLD.height };
  }
  const xs = spots.map((spot) => spot.x);
  const ys = spots.map((spot) => spot.y);
  const [left, right] = [Math.min(...xs) - FRAME_PAD, Math.max(...xs) + FRAME_PAD];
  const [top, bottom] = [Math.min(...ys) - FRAME_PAD, Math.max(...ys) + FRAME_PAD];
  const width = Math.min(WORLD.width, Math.max(FRAME_LEAST, right - left, (bottom - top) * RATIO));
  const height = width / RATIO;
  return {
    x: within((left + right - width) / 2, 0, WORLD.width - width),
    y: within((top + bottom - height) / 2, 0, WORLD.height - height),
    width,
    height,
  };
}

function apart(a: Box, b: Box): boolean {
  return a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top;
}

function around(x: number, y: number, r: number): Box {
  return { left: x - r, right: x + r, top: y - r, bottom: y + r };
}

type Circle = { code: string; x: number; y: number; r: number };

function named(circles: Circle[]): Circle[] {
  const room = (dot: Circle) => Math.min(...circles.filter((other) => other !== dot).map((other) => Math.hypot(other.x - dot.x, other.y - dot.y) - other.r));
  const lonely = circles
    .slice(LABELS_FIRST)
    .map((dot) => ({ dot, room: room(dot) }))
    .filter((one) => one.room > LABEL_ROOM)
    .sort((a, b) => b.room - a.room);
  return [...circles.slice(0, LABELS_FIRST), ...lonely.map((one) => one.dot)];
}

function labelsOf(dots: Dot[], frame: Frame, unit: number, font: number, most: number): Label[] {
  const edge: Box = { left: 0, right: frame.width / unit, top: 0, bottom: frame.height / unit };
  const circles: Circle[] = dots.map((dot) => ({ code: dot.code, x: (dot.x - frame.x) / unit, y: (dot.y - frame.y) / unit, r: dot.r / unit }));
  const taken: Box[] = [];
  const out: Label[] = [];
  for (const dot of named(circles)) {
    if (out.length === most) {
      break;
    }
    const text = placeName(dot.code);
    const wide = text.length * font * 0.62;
    const step = dot.r + 5;
    const spots: Array<{ x: number; y: number; anchor: Label['anchor'] }> = [
      { x: dot.x + step, y: dot.y, anchor: 'start' },
      { x: dot.x - step, y: dot.y, anchor: 'end' },
      { x: dot.x, y: dot.y - step - font / 2, anchor: 'middle' },
      { x: dot.x, y: dot.y + step + font / 2, anchor: 'middle' },
    ];
    if (wide + 8 <= dot.r * 2) {
      spots.unshift({ x: dot.x, y: dot.y, anchor: 'middle' });
    }
    for (const spot of spots) {
      const left = spot.anchor === 'start' ? spot.x : spot.anchor === 'end' ? spot.x - wide : spot.x - wide / 2;
      const box: Box = { left, right: left + wide, top: spot.y - font * 0.6, bottom: spot.y + font * 0.6 };
      const wider: Box = { ...box, left: box.left - LABEL_GAP, right: box.right + LABEL_GAP };
      const inside = box.left >= edge.left && box.right <= edge.right && box.top >= edge.top && box.bottom <= edge.bottom;
      if (inside && taken.every((other) => apart(other, wider)) && circles.every((other) => other === dot || apart(around(other.x, other.y, other.r), box))) {
        taken.push(box);
        out.push({ code: dot.code, text, x: frame.x + spot.x * unit, y: frame.y + spot.y * unit, anchor: spot.anchor, inside: spot.x === dot.x && spot.y === dot.y });
        break;
      }
    }
  }
  return out;
}

export function plan(countries: Country[], px: number): Plan {
  const spots = countries.flatMap((country) => {
    const place = PLACES[country.code];
    return place ? [{ ...country, x: place[0], y: place[1] }] : [];
  });
  const frame = frameOf(spots);
  const unit = frame.width / px;
  const top = Math.max(1, ...spots.map((spot) => spot.clients));
  const widest = Math.max(DOT_LEAST * 2, Math.min(DOT_MOST, px / 23) * Math.min(1, Math.sqrt(top / 60)));
  const dots = spots
    .map((spot) => ({ ...spot, r: (DOT_LEAST + (widest - DOT_LEAST) * Math.sqrt(spot.clients / top)) * unit }))
    .sort((a, b) => b.r - a.r);
  const font = px < NARROW ? 12 : 14;
  return { frame, unit, font, dots, labels: labelsOf(dots, frame, unit, font, px < NARROW ? 4 : 8) };
}
