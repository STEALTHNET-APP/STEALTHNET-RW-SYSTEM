import { days as daysText, money, type Money } from '../../lib/format';
import type { Currency } from '../../lib/types';

export type FirstPayments = { percent: number; payments: number };
export type FriendBonus = { kind: 'percent'; percent: number; payments: number } | { kind: 'days'; days: number };
export type BonusKind = 'none' | 'days' | 'percent';

export type BonusTerms = {
  model: 'percent' | 'gift';
  levels?: number[];
  antibot?: boolean;
  first?: FirstPayments | null;
  friend?: FriendBonus | null;
};

export const BONUS_KINDS: Array<[BonusKind, string]> = [
  ['none', 'Ничего'],
  ['days', 'Дни'],
  ['percent', 'Процент на баланс'],
];

export const PAYMENTS_MAX = 100;
export const DAYS_MAX = 365;
export const COUNTED = 'Считаются оплаты тарифов, докупок и пополнения баланса, прошлые тоже. Покупки с баланса и звёзды не считаются.';

export type FirstDraft = { on: boolean; percent: string; payments: string };
export type FriendDraft = { kind: BonusKind; days: string; percent: string; payments: string };
export type BonusErrors = Partial<Record<'percent' | 'payments' | 'days', string>>;
type Built<T> = { value: T; errors: BonusErrors };

export function firstDraft(terms: BonusTerms): FirstDraft {
  const first = terms.first ?? null;
  return { on: first !== null, percent: String(first?.percent ?? 50), payments: String(first?.payments ?? 1) };
}

export function friendDraft(terms: BonusTerms): FriendDraft {
  const friend = terms.friend ?? null;
  return {
    kind: friend?.kind ?? 'none',
    days: String(friend?.kind === 'days' ? friend.days : 7),
    percent: String(friend?.kind === 'percent' ? friend.percent : 10),
    payments: String(friend?.kind === 'percent' ? friend.payments : 1),
  };
}

function whole(raw: string, max: number): number | null {
  const clean = raw.trim();
  const value = /^\d{1,4}$/.test(clean) ? Number(clean) : 0;
  return value >= 1 && value <= max ? value : null;
}

function share(percent: string, payments: string): { percent: number; payments: number; errors: BonusErrors } {
  const errors: BonusErrors = {};
  const value = whole(percent, 100);
  const times = whole(payments, PAYMENTS_MAX);
  if (value === null) {
    errors.percent = 'От 1 до 100';
  }
  if (times === null) {
    errors.payments = `От 1 до ${PAYMENTS_MAX}`;
  }
  return { percent: value ?? 0, payments: times ?? 0, errors };
}

export function buildFirst(draft: FirstDraft): Built<FirstPayments | null> {
  if (!draft.on) {
    return { value: null, errors: {} };
  }
  const { errors, ...value } = share(draft.percent, draft.payments);
  return { value, errors };
}

export function buildFriend(draft: FriendDraft): Built<FriendBonus | null> {
  if (draft.kind === 'none') {
    return { value: null, errors: {} };
  }
  if (draft.kind === 'days') {
    const days = whole(draft.days, DAYS_MAX);
    return { value: { kind: 'days', days: days ?? 0 }, errors: days === null ? { days: `От 1 до ${DAYS_MAX} дней` } : {} };
  }
  const { errors, ...value } = share(draft.percent, draft.payments);
  return { value: { kind: 'percent', ...value }, errors };
}

export function sameDraft<T extends object>(a: T, b: T): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

export function firstPaymentsText(payments: number): string {
  return payments === 1 ? 'с первой оплаты' : `с каждой из первых ${payments} оплат`;
}

export function friendText(friend: FriendBonus | null | undefined): string {
  if (!friend) {
    return 'Приглашённому ничего не даётся.';
  }
  return friend.kind === 'days'
    ? `Приглашённому ${daysText(friend.days)} к подписке после первой покупки.`
    : `Приглашённому ${friend.percent}% на баланс ${firstPaymentsText(friend.payments)}.`;
}

export function exampleText(terms: BonusTerms, friend: FriendBonus | null, currency: Currency): string | null {
  if (friend?.kind !== 'percent') {
    return null;
  }
  const paid = currency === 'RUB' ? 100_000 : 1000;
  const sum = (percent: number): Money => ({ minor: Math.floor((paid * percent) / 100), currency });
  const parts: string[] = [];
  let left = paid - sum(friend.percent).minor;
  const add = (who: string, percent: number) => {
    if (percent > 0) {
      parts.push(`${who} ${money(sum(percent))}`);
      left -= sum(percent).minor;
    }
  };
  const [direct = 0, second = 0, third = 0] = terms.levels ?? [];
  const percents = terms.model === 'percent';
  if (percents) {
    add('пригласившему', terms.first?.percent ?? direct);
  }
  parts.push(`приглашённому ${money(sum(friend.percent))}`);
  if (percents) {
    add('второму уровню', second);
    add('третьему уровню', third);
  }
  return left < 0 ? null : `С первой оплаты в ${money({ minor: paid, currency })}: ${parts.join(', ')}. Вам остаётся ${money({ minor: left, currency })}.`;
}

