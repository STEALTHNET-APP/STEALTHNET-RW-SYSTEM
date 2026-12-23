import { count, NBSP, plural } from '../../lib/format';

export type FriendDiscount = { percent: number; payments: number | null; days: number | null; ends_at: string | null; until?: string | null };

export type Scope = 'first' | 'some' | 'all';
export type FriendTerm = 'none' | 'days' | 'date';

export type FriendDraft = {
  on: boolean;
  percent: string;
  scope: Scope;
  payments: string;
  term: FriendTerm;
  days: string;
  date: string;
};

export type Zone = { offset_minutes: number; now: string };

export const FRIEND_PERCENT_MAX = 90;
export const PAYMENTS_MAX = 100;
export const DAYS_MAX = 3650;

export function whole(raw: string, max: number): number | null {
  const value = Number(raw.trim());
  return /^\d{1,4}$/.test(raw.trim()) && value >= 1 && value <= max ? value : null;
}

function dayInput(iso: string, minutes: number): string {
  return new Date(Date.parse(iso) - 1000 + minutes * 60_000).toISOString().slice(0, 10);
}

function dayEnd(date: string, minutes: number): string | null {
  const parts = /^(\d{4})-(\d{2})-(\d{2})$/.exec(date);
  return parts ? new Date(Date.UTC(Number(parts[1]), Number(parts[2]) - 1, Number(parts[3]), 23, 59, 59) - minutes * 60_000).toISOString() : null;
}

export function draftOf(friend: FriendDiscount | null, zone: Zone): FriendDraft {
  if (!friend) {
    return { on: false, percent: '', scope: 'first', payments: '3', term: 'none', days: '30', date: '' };
  }
  return {
    on: true,
    percent: String(friend.percent),
    scope: friend.payments === null ? 'all' : friend.payments === 1 ? 'first' : 'some',
    payments: friend.payments !== null && friend.payments > 1 ? String(friend.payments) : '3',
    term: friend.days !== null ? 'days' : friend.ends_at ? 'date' : 'none',
    days: friend.days !== null ? String(friend.days) : '30',
    date: friend.ends_at ? dayInput(friend.ends_at, zone.offset_minutes) : '',
  };
}

export function friendProblem(draft: FriendDraft, zone: Zone, before: FriendDiscount | null = null): string | null {
  if (!draft.on) {
    return null;
  }
  if (whole(draft.percent, FRIEND_PERCENT_MAX) === null) {
    return draft.percent.trim() ? `Скидка от 1 до ${FRIEND_PERCENT_MAX}${NBSP}%` : 'Укажите размер скидки';
  }
  if (draft.scope === 'some' && whole(draft.payments, PAYMENTS_MAX) === null) {
    return `Число оплат от 1 до ${PAYMENTS_MAX}`;
  }
  if (draft.term === 'days' && whole(draft.days, DAYS_MAX) === null) {
    return `Число дней от 1 до ${DAYS_MAX}`;
  }
  if (draft.term === 'date') {
    const end = dayEnd(draft.date, zone.offset_minutes);
    if (!end) {
      return 'Выберите дату';
    }
    const kept = before?.ends_at ? dayInput(before.ends_at, zone.offset_minutes) === draft.date : false;
    if (!kept && Date.parse(end) <= Date.parse(zone.now)) {
      return 'Эта дата уже прошла';
    }
  }
  return null;
}

export function friendOf(draft: FriendDraft, zone: Zone, before: FriendDiscount | null = null): FriendDiscount | null {
  const percent = whole(draft.percent, FRIEND_PERCENT_MAX);
  if (!draft.on || percent === null) {
    return null;
  }
  const kept = before?.ends_at && dayInput(before.ends_at, zone.offset_minutes) === draft.date ? before.ends_at : null;
  return {
    percent,
    payments: draft.scope === 'all' ? null : draft.scope === 'first' ? 1 : whole(draft.payments, PAYMENTS_MAX),
    days: draft.term === 'days' ? whole(draft.days, DAYS_MAX) : null,
    ends_at: draft.term === 'date' ? (kept ?? dayEnd(draft.date, zone.offset_minutes)) : null,
  };
}

export function sameFriend(left: FriendDiscount | null, right: FriendDiscount | null): boolean {
  if (!left || !right) {
    return left === right;
  }
  const end = (friend: FriendDiscount) => (friend.ends_at ? Date.parse(friend.ends_at) : null);
  return left.percent === right.percent && left.payments === right.payments && left.days === right.days && end(left) === end(right);
}

export function paymentsWord(raw: string): string {
  return `${plural(Number(raw) || 0, 'оплата', 'оплаты', 'оплат')} подписки`;
}

export function daysWord(raw: string): string {
  return `${plural(Number(raw) || 0, 'день', 'дня', 'дней')} с регистрации друга`;
}

export function friendTermsText(friend: FriendDiscount): string {
  const uses = friend.payments === null ? 'все оплаты' : friend.payments === 1 ? 'первая оплата' : `первые ${count(friend.payments, 'оплата', 'оплаты', 'оплат')}`;
  const term = friend.days !== null ? count(friend.days, 'день', 'дня', 'дней') : (friend.until ?? null);
  return term ? `${uses}, ${term}` : uses;
}

export function friendCardText(friend: FriendDiscount): string {
  const uses = friend.payments === null ? 'на все оплаты' : friend.payments === 1 ? 'на первую оплату' : `на первые ${count(friend.payments, 'оплату', 'оплаты', 'оплат')}`;
  const term = friend.days !== null ? `${count(friend.days, 'день', 'дня', 'дней')} с регистрации` : (friend.until ?? null);
  return `Скидка ${uses}${term ? `, ${term}` : ''}`;
}

export function invitedNote(draft: FriendDraft, invited: number): string {
  const friends = count(invited, 'друг', 'друга', 'друзей');
  if (!draft.on) {
    return `${friends}. Без отметки выданные скидки останутся`;
  }
  const spent = draft.scope === 'all' ? '' : '. Уже сделанные покупки идут в счёт';
  return `${friends}. Без отметки их цены не изменятся${spent}`;
}

export function savedText(applied: { granted: number; changed: number; revoked: number } | null): string {
  const touched = applied ? applied.granted + applied.changed + applied.revoked : 0;
  return touched ? `Условия сохранены, цены изменились у ${count(touched, 'друга', 'друзей', 'друзей')}` : 'Условия сохранены';
}

export type Sample = { full: number; discounted: number; reward: number };

export function sample(friend: number | null, partner: number | null): Sample {
  const full = 100_000;
  const discounted = full - Math.round((full * (friend ?? 0)) / 100);
  return { full, discounted, reward: Math.round((discounted * (partner ?? 0)) / 100) };
}
