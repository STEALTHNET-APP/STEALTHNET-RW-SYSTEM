import { useCallback, useEffect, useRef, useState } from 'react';
import { api, ApiError } from './api';
import { count, days, money, plural, type Money } from './format';
import { answerOf, startWork, type CheckPrompt } from './humanCheck';
import { lang, t } from './i18n';

export type Prize =
  | { kind: 'days'; days: number }
  | { kind: 'balance'; amount: Money }
  | { kind: 'promo'; percent: number; valid_days: number }
  | { kind: 'empty' };

export type Sector = { index: number; prize: Prize; kind: string; title: string; custom: boolean; weight: number | null; chance: number | null };

export type HistoryItem = { id: number; sector: number; title: string; prize: Prize; state: string; note: string | null; code: string | null; at: string };

export type RouletteState = {
  ready: boolean;
  version: number;
  sectors: Sector[];
  spins: { free_ready: boolean; free_next_at: string | null; free_blocked: string | null; purchase: number; total: number };
  free_every_days: number | null;
  free_mode?: 'interval' | 'daily';
  free_zone?: string | null;
  free_for: 'all' | 'subscribers' | 'paid';
  per_purchase: boolean;
  purchase_min: Money | null;
  history: HistoryItem[];
};

export type SpinResult = { spin: HistoryItem; state: RouletteState };

export type SpinReply = SpinResult | { confirm: CheckPrompt };

export const STATE_PATH = '/api/client/m/roulette/state';
export const SPIN_PATH = '/api/client/m/roulette/spin';

export const COPIES = 10;
export const SPIN_MS = 3600;
export const TICK_MS = 20_000;
export const RECHECK_MS = 60_000;

export function recheckDue(due: string | null, now: number, asked: number): boolean {
  if (!due) {
    return false;
  }
  const at = Date.parse(due);
  return Number.isFinite(at) && at <= now && now - asked >= RECHECK_MS;
}

export type Face = { big: string; small: string; empty: boolean; long: boolean };

export function tile(s: Sector): Face {
  if (s.custom) {
    return { big: s.title, small: '', empty: s.prize.kind === 'empty', long: s.title.length > 7 };
  }
  switch (s.prize.kind) {
    case 'days':
      return { big: `+${s.prize.days}`, small: plural(s.prize.days, 'день', 'дня', 'дней'), empty: false, long: false };
    case 'balance': {
      const text = money(s.prize.amount, true);
      return { big: text, small: t('на баланс'), empty: false, long: text.length > 6 };
    }
    case 'promo':
      return { big: `−${s.prize.percent}%`, small: t('скидка'), empty: false, long: false };
    default:
      return { big: t('Пусто'), small: '', empty: true, long: false };
  }
}

export function left(iso: string, now: number = Date.now()): string {
  const ms = new Date(iso).getTime() - now;
  if (ms <= 0) {
    return t('совсем скоро');
  }
  const hours = Math.floor(ms / 3_600_000);
  const whole = Math.floor(hours / 24);
  if (whole >= 1) {
    const rest = hours % 24;
    return rest ? t('через {days} {hours}', { days: count(whole, 'день', 'дня', 'дней'), hours: count(rest, 'час', 'часа', 'часов') }) : t('через {time}', { time: count(whole, 'день', 'дня', 'дней') });
  }
  if (hours >= 1) {
    const minutes = Math.floor((ms % 3_600_000) / 60_000);
    return minutes
      ? t('через {hours} {minutes}', { hours: count(hours, 'час', 'часа', 'часов'), minutes: count(minutes, 'минуту', 'минуты', 'минут') })
      : t('через {time}', { time: count(hours, 'час', 'часа', 'часов') });
  }
  return t('через {time}', { time: count(Math.max(1, Math.floor(ms / 60_000)), 'минуту', 'минуты', 'минут') });
}

export function freeDue(state: RouletteState | null): string | null {
  return state && !state.spins.free_ready ? state.spins.free_next_at : null;
}

export function spinsLine(state: RouletteState, now: number = Date.now()): { head: string; sub: string; next: string | null } {
  const s = state.spins;
  const due = freeDue(state);
  if (s.total > 0) {
    const parts: string[] = [];
    if (s.free_ready) {
      parts.push(t('1 бесплатное'));
    }
    if (s.purchase) {
      parts.push(t('{n} за {purchases}', { n: s.purchase, purchases: plural(s.purchase, 'покупку', 'покупки', 'покупки') }));
    }
    return {
      head: plural(s.total, 'вращение есть', 'вращения есть', 'вращений есть'),
      sub: parts.join(` ${t('и')} `),
      next: due ? t('Следующее бесплатное — {when}', { when: left(due, now) }) : null,
    };
  }
  if (due) {
    return { head: t('вращений нет'), sub: t('Бесплатное — {when}', { when: left(due, now) }), next: null };
  }
  if (s.free_blocked) {
    return { head: t('вращений нет'), sub: s.free_blocked, next: null };
  }
  return { head: t('вращений нет'), sub: state.per_purchase ? t('Вращение даётся за каждую покупку') : t('Загляните позже'), next: null };
}

export function zoneLabel(zone: string, now: number = Date.now()): string {
  if (zone === 'Europe/Moscow') {
    return lang() === 'en' ? 'Moscow time' : 'МСК';
  }
  try {
    const parts = new Intl.DateTimeFormat('en-US', { timeZone: zone, timeZoneName: 'shortOffset' }).formatToParts(new Date(now));
    const offset = parts.find((p) => p.type === 'timeZoneName')?.value ?? '';
    return offset.startsWith('GMT') ? offset.replace('GMT', 'UTC') : zone;
  } catch {
    return zone;
  }
}

function dailyRule(state: RouletteState, zone: string): string {
  const vars = { zone: zoneLabel(zone) };
  switch (state.free_for) {
    case 'paid':
      return t('Бесплатная попытка каждый день в 00:00 ({zone}), клиентам с купленной или подаренной подпиской.', vars);
    case 'subscribers':
      return t('Бесплатная попытка каждый день в 00:00 ({zone}), клиентам с подпиской.', vars);
    default:
      return t('Бесплатная попытка каждый день в 00:00 ({zone}).', vars);
  }
}

export function rules(state: RouletteState): string[] {
  const out: string[] = [];
  if (state.free_every_days && state.free_mode === 'daily' && state.free_zone) {
    out.push(dailyRule(state, state.free_zone));
  } else if (state.free_every_days) {
    const period = days(state.free_every_days);
    out.push(
      state.free_for === 'paid'
        ? t('Бесплатно — раз в {period}, клиентам с купленной или подаренной подпиской.', { period })
        : state.free_for === 'subscribers'
          ? t('Бесплатно — раз в {period}, клиентам с подпиской.', { period })
          : t('Бесплатно — раз в {period}.', { period }),
    );
  }
  if (state.per_purchase) {
    out.push(state.purchase_min ? t('За каждую оплату от {amount} — ещё одно вращение.', { amount: money(state.purchase_min) }) : t('За каждую оплату — ещё одно вращение.'));
  }
  const chances = new Map<string, number>();
  for (const s of state.sectors) {
    if (!s.chance || s.chance <= 0) {
      continue;
    }
    const face = tile(s);
    const name = face.empty ? t('пусто') : `${face.big}${face.small ? ` ${face.small}` : ''}`;
    chances.set(name, Math.round(((chances.get(name) ?? 0) + s.chance) * 10) / 10);
  }
  if (chances.size) {
    out.push(t('Шансы: {list}.', { list: [...chances.entries()].map(([name, chance]) => `${name} — ${chance}%`).join(', ') }));
  }
  return out;
}

export function errorText(err: unknown): string {
  if (err instanceof ApiError) {
    return err.code === 'module.disabled' ? t('Рулетка сейчас выключена') : err.message;
  }
  return t('Сервер не ответил');
}

export function prizeGiven(spin: HistoryItem): boolean {
  return spin.prize.kind === 'balance' || spin.prize.kind === 'days';
}

function reduced(): boolean {
  try {
    return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  } catch {
    return false;
  }
}

export function requestId(): string {
  if (typeof crypto !== 'undefined' && 'randomUUID' in crypto) {
    return crypto.randomUUID();
  }
  const hex = Array.from({ length: 32 }, () => Math.floor(Math.random() * 16).toString(16)).join('');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-4${hex.slice(13, 16)}-a${hex.slice(17, 20)}-${hex.slice(20, 32)}`;
}

export type Roulette = {
  state: RouletteState | null;
  error: string | null;
  at: number;
  moving: boolean;
  busy: boolean;
  lit: number | null;
  won: HistoryItem | null;
  check: CheckPrompt | null;
  fast: boolean;
  spin: () => void;
  confirm: () => void;
};

export function useRoulette(subscriptionId: number | null, onPrize: (spin: HistoryItem) => void): Roulette {
  const [state, setState] = useState<RouletteState | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [at, setAt] = useState(0);
  const [moving, setMoving] = useState(false);
  const [busy, setBusy] = useState(false);
  const [lit, setLit] = useState<number | null>(null);
  const [won, setWon] = useState<HistoryItem | null>(null);
  const [check, setCheck] = useState<CheckPrompt | null>(null);
  const work = useRef<Promise<string | null> | null>(null);
  const [fast] = useState(reduced);
  const timer = useRef(0);
  const prize = useRef(onPrize);
  prize.current = onPrize;
  const [clock, setClock] = useState(() => Date.now());
  const asked = useRef(0);
  const due = freeDue(state);

  useEffect(() => {
    let alive = true;
    api<RouletteState>(STATE_PATH)
      .then((next) => {
        if (alive) {
          setState(next);
          setAt(Math.max(next.sectors.length, 1) * 2);
        }
      })
      .catch((err) => alive && setError(errorText(err)));
    return () => {
      alive = false;
      window.clearTimeout(timer.current);
    };
  }, []);

  useEffect(() => {
    if (!due) {
      return;
    }
    const id = window.setInterval(() => setClock(Date.now()), TICK_MS);
    return () => window.clearInterval(id);
  }, [due]);

  useEffect(() => {
    if (busy || !recheckDue(due, clock, asked.current)) {
      return;
    }
    asked.current = clock;
    let alive = true;
    api<RouletteState>(STATE_PATH)
      .then((next) => alive && setState(next))
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [due, busy, clock]);

  const land = useCallback((result: SpinResult, target: number) => {
    setMoving(false);
    setBusy(false);
    setLit(target);
    setWon(result.spin);
    setState(result.state);
    if (prizeGiven(result.spin)) {
      prize.current(result.spin);
    }
  }, []);

  const spin = async (answer?: { confirm: string; proof?: string }) => {
    if (!state || (busy && !answer)) {
      return;
    }
    setError(null);
    setWon(null);
    setLit(null);
    setBusy(true);
    try {
      const reply = await api<SpinReply>(SPIN_PATH, {
        method: 'POST',
        body: { request_id: requestId(), subscription_id: subscriptionId, ...(answer ?? {}) },
      });
      if ('confirm' in reply) {
        setCheck(reply.confirm);
        work.current = startWork(reply.confirm);
        setBusy(false);
        return;
      }
      setCheck(null);
      const result = reply;
      const sectors = result.state.sectors.length ? result.state.sectors : state.sectors;
      const n = Math.max(sectors.length, 1);
      setState((s) => (s ? { ...s, sectors } : s));
      setMoving(false);
      setAt((current) => n * 2 + (((current % n) + n) % n));
      const target = n * (COPIES - 3) + result.spin.sector;
      window.requestAnimationFrame(() =>
        window.requestAnimationFrame(() => {
          setMoving(true);
          setAt(target);
        }),
      );
      timer.current = window.setTimeout(() => land(result, target), fast ? 700 : SPIN_MS + 150);
    } catch (err) {
      setBusy(false);
      setCheck(null);
      setError(errorText(err));
      try {
        setState(await api<RouletteState>(STATE_PATH));
      } catch {
        return;
      }
    }
  };

  const confirm = async () => {
    if (!check) {
      return;
    }
    setBusy(true);
    await spin(await answerOf(check, work.current));
  };

  return { state, error, at, moving, busy, lit: busy ? null : lit, won, check, fast, spin: () => void spin(), confirm: () => void confirm() };
}
