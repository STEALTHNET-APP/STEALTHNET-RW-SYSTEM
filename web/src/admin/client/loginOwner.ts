export type LoginKind = 'telegram' | 'email' | 'google' | 'apple' | 'yandex' | 'clerk';

type Money = { minor: number; currency: string };

export type OwnerSubscription = {
  id: number;
  tariff_name: string | null;
  kind: string;
  status: 'active' | 'expiring' | 'trial' | 'limited' | 'expired' | 'blocked' | 'no_subscription';
  expire_at: string | null;
};

export type LoginOwner = {
  client_id: number;
  name: string | null;
  telegram_id: string | null;
  telegram_username: string | null;
  email: string | null;
  created_at: string;
  blocked: boolean;
  subscriptions: OwnerSubscription[];
  balance?: Money;
  paid_total?: Money;
  payments_count?: number;
  other_logins: LoginKind[];
  closes: boolean;
};

const NBSP = ' ';
const MONTHS = ['января', 'февраля', 'марта', 'апреля', 'мая', 'июня', 'июля', 'августа', 'сентября', 'октября', 'ноября', 'декабря'];

const NAMES: Record<LoginKind, string> = { telegram: 'Telegram', email: 'почта', google: 'Google', apple: 'Apple', yandex: 'Яндекс', clerk: 'Clerk' };
const VIA: Record<LoginKind, string> = { telegram: 'через Telegram', email: 'по почте', google: 'через Google', apple: 'через Apple', yandex: 'через Яндекс', clerk: 'через Clerk' };

export const TELEGRAM_ID = /^\d{1,16}$/;

export function telegramReady(raw: string): boolean {
  const value = raw.trim();
  return TELEGRAM_ID.test(value) && Number(value) > 0 && Number(value) < 2 ** 52;
}

function day(iso: string, now: Date): string {
  const date = new Date(iso);
  const base = `${date.getDate()}${NBSP}${MONTHS[date.getMonth()] ?? ''}`;
  return date.getFullYear() === now.getFullYear() ? base : `${base}${NBSP}${date.getFullYear()}`;
}

export function ownerTitle(owner: LoginOwner): string {
  return owner.name?.trim() || owner.email?.split('@')[0]?.trim() || `Клиент №${owner.client_id}`;
}

export function ownerLine(owner: LoginOwner, now = new Date()): string {
  return [owner.telegram_username ? `@${owner.telegram_username}` : null, `№${owner.client_id}`, `с ${day(owner.created_at, now)}`, owner.blocked ? 'заблокирован' : null]
    .filter(Boolean)
    .join(' · ');
}

export function subscriptionLines(owner: LoginOwner, now = new Date()): string[] {
  return owner.subscriptions.map((s) => {
    const name = s.tariff_name?.trim() || 'Подписка';
    const until = s.expire_at ? day(s.expire_at, now) : '';
    switch (s.status) {
      case 'trial':
        return until ? `пробный период до ${until}` : 'пробный период';
      case 'expired':
        return until ? `${name}, истекла ${until}` : `${name}, истекла`;
      case 'limited':
        return `${name}, трафик исчерпан`;
      case 'blocked':
        return `${name}, отключена`;
      default:
        return until ? `${name} до ${until}` : name;
    }
  });
}

export function otherLogins(owner: LoginOwner): string {
  return owner.other_logins.map((kind) => NAMES[kind]).join(', ');
}

function either(parts: string[]): string {
  if (parts.length < 2) {
    return parts.join('');
  }
  return `${parts.slice(0, -1).join(', ')} или ${parts[parts.length - 1]}`;
}

export function leftBehind(owner: LoginOwner, kind: 'telegram' | 'email'): { text: string; warn: boolean } {
  const who = `№${owner.client_id}`;
  if (owner.closes) {
    return { text: `Кроме ${kind === 'telegram' ? 'этого Telegram' : 'этой почты'} у аккаунта ${who} ничего нет: после переноса он закроется.`, warn: false };
  }
  if (owner.other_logins.length === 0) {
    return { text: `В аккаунт ${who} войти будет нельзя: других способов входа у него нет. Подписки, баланс и оплаты останутся в нём.`, warn: true };
  }
  return {
    text: `Аккаунт ${who} останется со своими подписками, балансом и оплатами, входить в него можно будет ${either(owner.other_logins.map((k) => VIA[k]))}.`,
    warn: false,
  };
}

export function arrival(kind: 'telegram' | 'email', target: string): string {
  return kind === 'telegram'
    ? `Бот и мини-приложение под этим Telegram откроют аккаунт «${target}». Входы в оба аккаунта закроются, обоим придут уведомления.`
    : `Входить по этой почте на сайт клиент будет в аккаунт «${target}». Пароль для сайта переедет вместе с почтой, если своего пароля здесь нет. Входы в кабинет у обоих закроются, обоим придут уведомления.`;
}

export function ownerOf(details: Record<string, unknown>): LoginOwner | null {
  const owner = details.owner;
  if (!owner || typeof owner !== 'object') {
    return null;
  }
  const value = owner as Partial<LoginOwner>;
  return typeof value.client_id === 'number' && Array.isArray(value.subscriptions) && Array.isArray(value.other_logins) ? (owner as LoginOwner) : null;
}
