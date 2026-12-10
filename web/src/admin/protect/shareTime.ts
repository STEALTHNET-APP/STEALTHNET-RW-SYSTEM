export type Span = { from: number; to: number };

export type Tick = { at: number; kind: 'time' | 'day' };

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

export function share(at: number, range: Span): number {
  const whole = range.to - range.from;
  if (whole <= 0) {
    return 0;
  }
  return Math.min(100, Math.max(0, ((at - range.from) / whole) * 100));
}

export function merged(spans: Span[]): Span[] {
  const out: Span[] = [];
  for (const span of [...spans].sort((a, b) => a.from - b.from)) {
    const last = out[out.length - 1];
    if (last && span.from <= last.to) {
      last.to = Math.max(last.to, span.to);
    } else {
      out.push({ ...span });
    }
  }
  return out;
}

export function common(bar: Span, spans: Span[]): Span[] {
  return spans
    .map((span) => ({ from: Math.max(bar.from, span.from), to: Math.min(bar.to, span.to) }))
    .filter((span) => span.from < span.to);
}

function stepOf(span: number, narrow: boolean): { hours: number } | { days: number } {
  if (span <= 36 * HOUR) {
    return { hours: narrow ? 6 : 3 };
  }
  if (span <= 4 * DAY) {
    return narrow ? { days: 1 } : { hours: 12 };
  }
  const days = Math.ceil(span / DAY / (narrow ? 3 : 7));
  return { days };
}

function nextMidnight(at: number): Date {
  const date = new Date(at);
  date.setHours(0, 0, 0, 0);
  if (date.getTime() < at) {
    date.setDate(date.getDate() + 1);
  }
  return date;
}

export function ticks(range: Span, narrow: boolean): Tick[] {
  const whole = range.to - range.from;
  if (whole <= 0) {
    return [];
  }
  const step = stepOf(whole, narrow);
  const edge = whole * (narrow ? 0.16 : 0.07);
  const start = whole * (narrow ? 0.07 : 0);
  const out: Tick[] = [];
  const push = (date: Date) => {
    const at = date.getTime();
    if (at >= range.from + start && at <= range.to - edge) {
      out.push({ at, kind: 'days' in step || (whole > 36 * HOUR && date.getHours() === 0) ? 'day' : 'time' });
    }
  };
  if ('days' in step) {
    const date = nextMidnight(range.from);
    while (date.getTime() < range.to) {
      push(date);
      date.setDate(date.getDate() + step.days);
    }
    return out;
  }
  const date = new Date(range.from);
  date.setMinutes(0, 0, 0);
  date.setHours(Math.floor(date.getHours() / step.hours) * step.hours);
  while (date.getTime() < range.to) {
    push(date);
    date.setHours(date.getHours() + step.hours);
  }
  return out;
}

export function captions(range: Span, narrow: boolean): Tick[] {
  const end = narrow ? 73 : 81;
  return ticks(range, narrow).filter((tick) => share(tick.at, range) <= end);
}

export function lasting(ms: number): string {
  const minutes = Math.floor(ms / MINUTE);
  if (minutes < 1) {
    return 'меньше минуты';
  }
  if (minutes < 60) {
    return `${minutes} мин`;
  }
  const hours = Math.floor(minutes / 60);
  if (hours < 24) {
    const rest = minutes % 60;
    return rest ? `${hours} ч ${rest} мин` : `${hours} ч`;
  }
  const days = Math.floor(hours / 24);
  return days === 1 ? 'больше суток' : `больше ${days} суток`;
}

export function sameDay(a: number, b: number): boolean {
  const one = new Date(a);
  const two = new Date(b);
  return one.getFullYear() === two.getFullYear() && one.getMonth() === two.getMonth() && one.getDate() === two.getDate();
}

export function ranges(keepDays: number): Array<{ hours: number; days: number }> {
  return [1, 3, 14, 30]
    .map((days) => Math.min(days, keepDays))
    .filter((days, index, all) => days > 0 && all.indexOf(days) === index)
    .slice(0, 3)
    .map((days) => ({ hours: days * 24, days }));
}

export type Forecast = { threshold: number; clients: number; paying: number };

export function forecastAt(list: Forecast[], threshold: number): Forecast | null {
  let best: Forecast | null = null;
  for (const item of list) {
    if (!best || Math.abs(item.threshold - threshold) < Math.abs(best.threshold - threshold)) {
      best = item;
    }
  }
  return best;
}

export function sinceDays(since: string | null, now: number): number | null {
  const at = since ? Date.parse(since) : Number.NaN;
  return Number.isNaN(at) ? null : Math.max(0, (now - at) / DAY);
}
