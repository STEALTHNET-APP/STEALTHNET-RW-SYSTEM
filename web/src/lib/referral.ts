import { days } from './format';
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

export type LevelRow = { label: string; percent: number };

export function levelRows(levels: readonly number[]): LevelRow[] {
  const [first = 0, second = 0, third = 0] = levels;
  return [
    { label: t('С оплат друзей'), percent: first },
    { label: t('С оплат их друзей'), percent: second },
    { label: t('С оплат друзей их друзей'), percent: third },
  ].filter((row) => row.percent > 0);
}
