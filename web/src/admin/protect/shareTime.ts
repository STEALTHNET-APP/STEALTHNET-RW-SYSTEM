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
  const point = bar.from === bar.to;
  return spans
    .map((span) => ({ from: Math.max(bar.from, span.from), to: Math.min(bar.to, span.to) }))
    .filter((span) => span.from < span.to || (point && span.from === span.to));
}

export function without(bar: Span, spans: Span[]): Span[] {
  return spans.reduce(
    (parts, span) =>
      parts.flatMap((part) =>
        common(part, [span]).length
          ? [
              { from: part.from, to: span.from },
              { from: span.to, to: part.to },
            ].filter((left) => left.from < left.to)
          : [part],
      ),
    [bar],
  );
}

export function fitted(range: Span, spans: Span[]): Span {
  if (!spans.length) {
    return range;
  }
  const first = Math.min(...spans.map((span) => span.from));
  const lead = Math.max(5 * MINUTE, (range.to - first) * 0.05);
  return { from: Math.max(range.from, Math.min(first - lead, range.to - HOUR)), to: range.to };
}

export function focused(range: Span, hot: Span[]): Span | null {
  const last = hot[hot.length - 1];
  if (!last) {
    return null;
  }
  let first = last.from;
  for (const span of [...hot].reverse()) {
    if (first - span.to <= HOUR) {
      first = Math.min(first, span.from);
    }
  }
  const lead = Math.max(10 * MINUTE, (last.to - first) * 0.15);
  const lack = Math.max(0, HOUR - (last.to - first) - lead * 2) / 2;
  const end = last.to + lead + lack;
  const to = range.to - end < Math.max(lead, 30 * MINUTE) ? range.to : end;
  const from = Math.max(range.from, Math.min(first - lead - lack, to - HOUR));
  return { from, to: Math.min(range.to, Math.max(to, from + HOUR)) };
}

const STEPS = [10, 15, 20, 30, 60, 120, 180, 360, 720];

function stepOf(span: number, narrow: boolean): { minutes: number } | { days: number } {
  const most = narrow ? 5 : 8;
  const minutes = STEPS.find((step) => span <= step * MINUTE * most);
  return minutes === undefined ? { days: Math.ceil(span / DAY / most) } : { minutes };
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
  const passed = date.getHours() * 60 + date.getMinutes();
  date.setHours(0, Math.floor(passed / step.minutes) * step.minutes, 0, 0);
  while (date.getTime() < range.to) {
    push(date);
    date.setMinutes(date.getMinutes() + step.minutes);
  }
  return out;
}

export function captions(range: Span, narrow: boolean, dated = false): Tick[] {
  const end = (narrow ? 73 : 81) - (dated ? 13 : 0);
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
