import { ApiError } from '../lib/api';
import { count, dateLong, type Money } from '../lib/format';
import { t } from '../lib/i18n';
import type { SubscriptionNames } from '../lib/types';
import type { Term } from '../lib/offers';
import type { PeriodOffer } from './model';

export const GIFTS = '/api/client/m/gifts';

export type GiftOffer = {
  tariff: { id: number; category_id: number; name: string; description: string | null; traffic?: { limit_bytes: number | null } };
  periods: PeriodOffer[];
};

export type GiftOffers = { offers: GiftOffer[]; code_days: number; separate_redeem?: boolean; promo?: boolean; featured?: Term | null };

export type GiftStatus = 'active' | 'redeemed' | 'expired' | 'canceled';

export type MyGift = {
  id: number;
  code: string;
  tariff_name: string;
  days: number;
  status: GiftStatus;
  expires_at: string | null;
  redeemed_at: string | null;
  created_at: string;
  term: string;
  links: { bot: string | null; cabinet: string | null };
  refund?: Money;
  withdrawn?: boolean;
  others_only?: boolean;
};

export type GiftCanceled = { amount: Money | null; pending: boolean };

export type GrantCurrent = { subscription_id: number; number?: number; tariff: string | null; kind: string; expire_at: string | null; active: boolean };

export function giftName(c: GrantCurrent, names?: SubscriptionNames): string {
  if (!c.number) {
    return c.tariff ?? t('подписку');
  }
  const name = c.tariff ?? t('Подписка');
  if (names === 'number') {
    return t('Подписка №{n}', { n: c.number });
  }
  return `${name} · ${c.number}`;
}

export function giftUntil(c: GrantCurrent, names?: SubscriptionNames): string {
  if (!c.number || !c.expire_at) {
    return t('Срок добавится к этой подписке');
  }
  const date = dateLong(c.expire_at, names === 'bot');
  return c.active ? t('Активна до {date}', { date }) : t('Истекла {date}', { date });
}

export type RedeemPreview = {
  gift: { code: string; tariff: string; days: number; term: string; expires_at: string | null; own: boolean };
  plan: 'new' | 'renewal' | 'change';
  multi: boolean;
  current: GrantCurrent | null;
  choices: GrantCurrent[];
  new_allowed?: boolean;
};

export function firstTarget(p: RedeemPreview): GiftTarget {
  if (!(p.multi && p.choices.length > 0 && !p.current)) {
    return 'auto';
  }
  return p.new_allowed === false ? (p.choices[0]?.subscription_id ?? 'auto') : 'new';
}

export function limitNote(p: RedeemPreview): string | null {
  return p.new_allowed === false && p.choices.length > 1 && !p.current ? t('Новую подписку этой категории оформить нельзя: срок добавится к одной из ваших подписок.') : null;
}

export type Redeemed = { gift: RedeemPreview['gift']; order_id: string; plan: RedeemPreview['plan']; subscription_id: number | null };

export type GiftTarget = 'auto' | 'new' | number;

export function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function giftItem(tariffId: number, periodId: number, promo: string | null = null) {
  return { module: 'gifts', kind: 'gift', payload: { tariff_id: tariffId, period_id: periodId }, ...(promo ? { promo_code: promo } : {}) };
}

export function term(days: number): string {
  if (days >= 28) {
    return count(Math.max(1, Math.round((days * 12) / 365)), 'месяц', 'месяца', 'месяцев');
  }
  return count(days, 'день', 'дня', 'дней');
}

export function codeDaysText(days: number): string {
  return days > 0 ? t('Код действует {term} с момента оплаты.', { term: term(days) }) : t('Код действует без срока.');
}

export function giftState(g: MyGift): { text: string; tone: 'ink2' | 'warn' | 'muted' } {
  switch (g.status) {
    case 'active':
      return { text: g.expires_at ? t('Ждёт активации до {date}', { date: dateLong(g.expires_at, true) }) : t('Ждёт активации'), tone: 'warn' };
    case 'redeemed':
      return { text: g.redeemed_at ? t('Активирован {date}', { date: dateLong(g.redeemed_at, true) }) : t('Активирован'), tone: 'ink2' };
    case 'expired':
      return { text: g.expires_at ? t('Срок кода истёк {date}', { date: dateLong(g.expires_at, true) }) : t('Срок кода истёк'), tone: 'muted' };
    case 'canceled':
      return { text: g.withdrawn ? t('Отменён') : t('Отменён: деньги вернули'), tone: 'muted' };
  }
}

function currentName(c: GrantCurrent | null): string {
  return c?.tariff ?? t('текущая подписка');
}

export function planText(p: RedeemPreview, target: GiftTarget): { text: string; tone: 'muted' | 'warn' } {
  if (p.multi && target === 'new') {
    return { text: t('Это будет отдельная подписка со своей ссылкой, текущие останутся как есть.'), tone: 'muted' };
  }
  if (p.plan === 'renewal') {
    return { text: t('Срок добавится к подписке «{name}».', { name: currentName(p.current) }), tone: 'muted' };
  }
  if (p.plan === 'change' && p.current?.kind === 'trial') {
    return { text: t('Пробный период закончится, подписка «{name}» начнёт работать сразу.', { name: p.gift.tariff }), tone: 'muted' };
  }
  if (p.plan === 'change') {
    return {
      text: t('Будет переход на тариф «{name}». Текущая подписка ({current}) будет заменена, оставшиеся дни не переносятся.', { name: p.gift.tariff, current: currentName(p.current) }),
      tone: 'warn',
    };
  }
  return { text: t('Подписка начнёт работать сразу после активации.'), tone: 'muted' };
}

export function targetBody(code: string, target: GiftTarget) {
  return {
    code,
    subscription_id: typeof target === 'number' ? target : null,
    new: target === 'new',
  };
}

export function priceOf(p: PeriodOffer, starsMode: boolean): Money | number {
  return starsMode && p.stars ? p.stars : p.price;
}

export async function shareLink(url: string, text: string): Promise<'shared' | 'copied' | 'failed'> {
  const nav = navigator as Navigator & { share?: (data: { url: string; text: string }) => Promise<void> };
  if (typeof nav.share === 'function') {
    try {
      await nav.share({ url, text });
      return 'shared';
    } catch {
      return 'failed';
    }
  }
  try {
    await navigator.clipboard.writeText(url);
    return 'copied';
  } catch {
    return 'failed';
  }
}
