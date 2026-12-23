import { count, days } from './format';
import { t } from './i18n';
import type { Sheet } from './qrFiles';
import { cleanReferralCode } from './referralCode';
import { REF_COOKIE, takeCookie } from './siteCookies';

const KEY = 'sn.ref';
const TTL_MS = 30 * 24 * 3600 * 1000;

type Saved = { code: string; at: number };

function read(): Saved | null {
  try {
    const raw = window.localStorage.getItem(KEY);
    if (!raw) {
      return null;
    }
    const saved = JSON.parse(raw) as Saved;
    if (cleanReferralCode(saved.code) !== saved.code || typeof saved.at !== 'number' || Date.now() - saved.at > TTL_MS) {
      return null;
    }
    return saved;
  } catch {
    return null;
  }
}

export function captureReferral(search: string = window.location.search) {
  const fromSite = takeCookie(REF_COOKIE);
  const code = cleanReferralCode(new URLSearchParams(search).get('ref')) ?? cleanReferralCode(fromSite);
  if (!code || read()) {
    return;
  }
  try {
    window.localStorage.setItem(KEY, JSON.stringify({ code, at: Date.now() }));
  } catch {
    return;
  }
}

export function storedReferral(): string | null {
  return read()?.code ?? null;
}

export function siteInviteLink(code: string, origin = window.location.origin): string {
  return `${origin.replace(/\/+$/, '')}/?ref=${encodeURIComponent(code)}`;
}

export function inviteSheet(brand: string, code: string, siteLink: string, bot: string | null): Sheet {
  return {
    brand,
    footer: t('Код приглашения: {code}', { code }),
    items: [{ label: t('Сайт'), url: siteLink }, ...(bot ? [{ label: t('Telegram-бот'), url: bot }] : [])],
  };
}

export function inviteShareUrl(link: string, brand: string): string {
  const text = t('Пользуюсь {brand} — подключайся по моей ссылке', { brand });
  return `https://t.me/share/url?url=${encodeURIComponent(link)}&text=${encodeURIComponent(text)}`;
}

export function botLink(username: string, start?: string | null): string {
  const base = `https://t.me/${username.replace(/^@/, '')}`;
  return start ? `${base}?start=${encodeURIComponent(start)}` : base;
}

export type FriendGift = { kind: 'days' | 'tariff' | 'custom'; days: number; plan: string | null; skip_promo: boolean; received: number; waiting: number };

export function giftLabel(gift: Pick<FriendGift, 'days' | 'plan'>): string {
  return gift.plan ? t('«{plan}» на {days}', { plan: gift.plan, days: days(gift.days) }) : t('{days} к подписке', { days: days(gift.days) });
}

export function giftTerms(gift: Pick<FriendGift, 'days' | 'plan' | 'skip_promo'>): string {
  const main = t('За первую оплату друга вы получите {gift}.', { gift: giftLabel(gift) });
  return gift.skip_promo ? `${main} ${t('Если друг оплатит с промокодом, подарка не будет.')}` : main;
}

export type FirstPayments = { percent: number; payments: number };
export type FriendBonus = { kind: 'percent'; percent: number; payments: number } | { kind: 'days'; days: number };
export type WelcomeBonus = FriendBonus & { left: number };

export type LevelRow = { label: string; percent: number };

export function levelRows(levels: readonly number[], first?: FirstPayments | null): LevelRow[] {
  const [direct = 0, second = 0, third = 0] = levels;
  const own = first
    ? [
        { label: first.payments === 1 ? t('С первой оплаты друга') : t('С первых {count} оплат друга', { count: first.payments }), percent: first.percent },
        { label: t('Со следующих оплат друга'), percent: direct },
      ]
    : [{ label: t('С оплат друзей'), percent: direct }];
  return [...own, { label: t('С оплат их друзей'), percent: second }, { label: t('С оплат друзей их друзей'), percent: third }].filter((row) => row.percent > 0);
}

export function friendBonusText(bonus: FriendBonus): string {
  if (bonus.kind === 'days') {
    return t('Другу тоже бонус: {days} к подписке после первой покупки.', { days: days(bonus.days) });
  }
  return bonus.payments === 1
    ? t('Другу тоже бонус: {percent}% на баланс с первой оплаты.', { percent: bonus.percent })
    : t('Другу тоже бонус: {percent}% на баланс с каждой из первых {count} оплат.', { percent: bonus.percent, count: bonus.payments });
}

export type FriendDiscount = { percent: number; payments: number | null; days: number | null; until: string | null };
export type Invitation = { percent: number; left: number | null; until: string | null };

export function friendDiscountText(discount: FriendDiscount): string {
  const values = { percent: discount.percent, count: discount.payments ?? 0 };
  const main =
    discount.payments === null
      ? t('Друг получит скидку {percent}% на все оплаты подписки', values)
      : discount.payments === 1
        ? t('Друг получит скидку {percent}% на первую оплату подписки', values)
        : discount.payments < 5
          ? t('Друг получит скидку {percent}% на первые {count} оплаты подписки', values)
          : t('Друг получит скидку {percent}% на первые {count} оплат подписки', values);
  const term = discount.days !== null ? t('{days} с регистрации', { days: days(discount.days) }) : discount.until;
  return `${term ? `${main}, ${term}` : main}.`;
}

export function invitationText(offer: Invitation): string {
  const main =
    offer.left === null
      ? t('Скидка {percent}% на все оплаты подписки', { percent: offer.percent })
      : t('Скидка {percent}% ещё на {payments} подписки', { percent: offer.percent, payments: count(offer.left, 'оплату', 'оплаты', 'оплат') });
  return `${offer.until ? `${main}, ${offer.until}` : main}. ${t('Уже учтена в ценах.')}`;
}

export function friendGets(referral: { friend?: FriendBonus | null; friend_discount?: FriendDiscount | null }): string | null {
  const parts = [referral.friend_discount ? friendDiscountText(referral.friend_discount) : null, referral.friend ? friendBonusText(referral.friend) : null].filter(Boolean);
  return parts.length ? parts.join(' ') : null;
}

export function welcomeText(bonus: WelcomeBonus): string {
  if (bonus.kind === 'days') {
    return t('Вас пригласил друг. После первой покупки подписки добавим к ней {days}.', { days: days(bonus.days) });
  }
  return bonus.payments === 1
    ? t('Вас пригласил друг. С первой оплаты добавим {percent}% на баланс.', { percent: bonus.percent })
    : t('Вас пригласил друг. С каждой из первых {count} оплат добавим {percent}% на баланс.', { percent: bonus.percent, count: bonus.payments });
}

export function welcomeLeft(bonus: WelcomeBonus): string | null {
  return bonus.kind === 'percent' && bonus.left < bonus.payments ? t('Осталось с бонусом: {count}', { count: count(bonus.left, 'оплата', 'оплаты', 'оплат') }) : null;
}
