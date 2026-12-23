import type { Money } from '../lib/format';

export const ENTERED_KEY = 'sn.guest.entered';

export type BuyPick = { tariff: number; period: number };

export type BuyMethod = { provider: string; method?: string | null; title: string; hint?: string | null; needs_phone?: boolean };

export type BuyQuote = {
  tariff: string;
  days: number;
  devices: number;
  traffic: { limit_bytes?: number | null };
  price: Money;
  total: Money;
  promo_code: string | null;
  methods: BuyMethod[];
  invitation?: { percent: number; total: Money };
};

export type OrderState = 'waiting' | 'preparing' | 'ready' | 'review' | 'failed' | 'refunded' | 'closed';

export type BuyOrder = {
  state: OrderState;
  number: number;
  tariff: string | null;
  tariff_id: number | null;
  period_id: number | null;
  days: number;
  devices: number | null;
  amount: Money;
  email: string | null;
  payment_id: string | null;
  pay_url: string | null;
  expire_at: string | null;
  key: string | null;
  letter: 'queued' | 'sent' | 'failed' | null;
  can_change: boolean;
  entered: boolean;
};

const DOMAINS = ['gmail.com', 'mail.ru', 'yandex.ru', 'ya.ru', 'bk.ru', 'inbox.ru', 'list.ru', 'rambler.ru', 'outlook.com', 'hotmail.com', 'icloud.com', 'yahoo.com', 'proton.me'];

function near(a: string, b: string): boolean {
  if (a === b || Math.abs(a.length - b.length) > 1) {
    return false;
  }
  let at = 0;
  while (at < a.length && at < b.length && a[at] === b[at]) {
    at += 1;
  }
  const swapped = a[at] === b[at + 1] && a[at + 1] === b[at] && a.slice(at + 2) === b.slice(at + 2);
  return swapped || a.slice(at + 1) === b.slice(at + 1) || a.slice(at) === b.slice(at + 1) || a.slice(at + 1) === b.slice(at);
}

export function emailFix(raw: string): string | null {
  const email = raw.trim();
  const cut = email.lastIndexOf('@');
  if (cut < 1) {
    return null;
  }
  const domain = email.slice(cut + 1).toLowerCase();
  if (domain.length < 5 || DOMAINS.includes(domain)) {
    return null;
  }
  const right = DOMAINS.find((known) => near(domain, known));
  return right ? `${email.slice(0, cut)}@${right}` : null;
}

export function pickFrom(search: string): BuyPick | null {
  const params = new URLSearchParams(search);
  const tariff = Number(params.get('tariff'));
  const period = Number(params.get('period'));
  return Number.isSafeInteger(tariff) && Number.isSafeInteger(period) && tariff > 0 && period > 0 ? { tariff, period } : null;
}

export function buyPath(pick: BuyPick, guest: boolean): string {
  return `${guest ? '/buy' : '/cabinet/pay'}?tariff=${pick.tariff}&period=${pick.period}`;
}

export function enterToken(hash: string): string | null {
  const token = hash.replace(/^#/, '');
  return /^[0-9a-f]{64}$/i.test(token) ? token : null;
}

export function pollPause(state: OrderState, letter: BuyOrder['letter'], turn: number): number | null {
  if (state === 'waiting' || state === 'preparing') {
    return turn < 40 ? 3000 : 10_000;
  }
  return state === 'ready' && letter === 'queued' && turn < 40 ? 5000 : null;
}
