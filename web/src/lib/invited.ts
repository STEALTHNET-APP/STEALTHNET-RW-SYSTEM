import { count, days, type Money } from './format';
import { lang, msg, t } from './i18n';

export type InvitedSummary = { invited: number; paid: number; active: number };
export type InvitedConsent = { alias: number; name: string | null };
export type InvitedGlance = { summary: InvitedSummary | null; list: { open: boolean; opens_at: number } | null; consent: InvitedConsent | null };

export type InvitedStatus = 'active' | 'unpaid' | 'trial' | 'expired' | 'nothing';
export type InvitedCounts = Record<InvitedStatus, number> & { deleted: number };
export type InvitedGift = { days: number; plan: string | null; waiting: boolean };
export type InvitedFriend = { alias: number; name: string | null; month: string; status: InvitedStatus; payments: number; earned: Money; gift: InvitedGift | null };
export type InvitedPage = { items: InvitedFriend[]; next: string | null; gifts: boolean; counts: InvitedCounts; rest: { deeper: Money; other: Money } };
export type InvitedFilter = InvitedStatus | 'all';

export const NAME_MAX = 40;
const DASH = '—';
const ORDER: InvitedStatus[] = ['active', 'expired', 'trial', 'unpaid', 'nothing'];
const STATUS: Record<InvitedStatus, string> = {
  active: msg('Активна'),
  unpaid: msg('Без оплаты'),
  trial: msg('Пробная'),
  expired: msg('Истекла'),
  nothing: msg('Не оформлена'),
};
const MONTHS = ['Январь', 'Февраль', 'Март', 'Апрель', 'Май', 'Июнь', 'Июль', 'Август', 'Сентябрь', 'Октябрь', 'Ноябрь', 'Декабрь'];
const MONTHS_EN = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];

export function conversionText(summary: InvitedSummary): string {
  if (summary.invited <= 0) {
    return DASH;
  }
  if (summary.paid <= 0) {
    return '0%';
  }
  const share = Math.round((summary.paid * 100) / summary.invited);
  if (share < 1) {
    return '<1%';
  }
  return `${summary.paid < summary.invited ? Math.min(share, 99) : 100}%`;
}

export function monthTitle(month: string): string {
  const [year, index] = month.split('-');
  const name = (lang() === 'en' ? MONTHS_EN : MONTHS)[Number(index) - 1];
  return name ? `${name} ${year}` : month;
}

export function statusText(status: InvitedStatus): string {
  return t(STATUS[status]);
}

export function aliasText(alias: number): string {
  return t('Участник {n}', { n: alias });
}

export function friendTitle(friend: Pick<InvitedFriend, 'alias' | 'name'>): string {
  return friend.name ?? aliasText(friend.alias);
}

export function filters(counts: InvitedCounts, chosen: InvitedFilter): Array<{ key: InvitedFilter; label: string; count: number }> {
  const all = ORDER.reduce((sum, key) => sum + counts[key], 0);
  return [{ key: 'all' as InvitedFilter, label: t('Все'), count: all }, ...ORDER.filter((key) => counts[key] > 0 || key === chosen).map((key) => ({ key: key as InvitedFilter, label: statusText(key), count: counts[key] }))];
}

export function rewardText(friend: InvitedFriend, gifts: boolean, money: (value: Money) => string): string {
  if (friend.earned.minor > 0 || (!gifts && !friend.gift)) {
    return money(friend.earned);
  }
  if (!friend.gift) {
    return DASH;
  }
  return friend.gift.waiting ? t('ждёт выдачи') : days(friend.gift.days);
}

function giftText(gift: InvitedGift): string {
  const what = gift.plan ? t('«{plan}» на {days}', { plan: gift.plan, days: days(gift.days) }) : days(gift.days);
  return gift.waiting ? t('Подарок ждёт выдачи: {gift}.', { gift: what }) : t('Подарок вам: {gift}.', { gift: what });
}

export function detailText(friend: InvitedFriend, gifts: boolean, money: (value: Money) => string): string {
  const paid = friend.payments > 0 ? t('{payments} подписки, считая продления.', { payments: count(friend.payments, 'оплата', 'оплаты', 'оплат') }) : t('Оплат подписки нет.');
  const earned = friend.earned.minor > 0 || (!gifts && !friend.gift) ? t('Вам начислено {amount}.', { amount: money(friend.earned) }) : null;
  return [paid, earned, friend.gift ? giftText(friend.gift) : null].filter(Boolean).join(' ');
}

export function restLines(page: Pick<InvitedPage, 'rest' | 'counts'>, money: (value: Money) => string): string[] {
  const { rest, counts } = page;
  return [
    rest.deeper.minor > 0 ? t('С оплат друзей ваших друзей: {amount}', { amount: money(rest.deeper) }) : null,
    rest.other.minor > 0 ? t('Начислено за тех, кого в списке нет: {amount}', { amount: money(rest.other) }) : null,
    counts.deleted > 0 ? t('Удалённые аккаунты: {count}', { count: counts.deleted }) : null,
  ].filter((line): line is string => line !== null);
}

export function joinFriends(before: InvitedFriend[], added: InvitedFriend[]): InvitedFriend[] {
  const known = new Set(before.map((friend) => friend.alias));
  return [...before, ...added.filter((friend) => !known.has(friend.alias))];
}
