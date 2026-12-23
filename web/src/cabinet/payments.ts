import { bonusOf, bonusReached } from '../lib/bonus';
import { count, dateTime, money, moneyExact, periodLabel, timeHM, type Money } from '../lib/format';
import { t } from '../lib/i18n';
import { planWithTerm } from '../lib/planTerm';
import type { PayState } from '../lib/payWatch';
import type { Currency } from '../lib/types';
import { stars } from './model';

export type Amount = { minor: number; currency: Currency | 'XTR' };

export type PaymentStatus = 'pending' | 'paid' | 'failed' | 'canceled' | 'refunded' | 'partially_refunded';

export type Purchase = {
  kind: 'new' | 'renewal' | 'change' | 'top_up' | 'trial' | 'module' | 'admin_grant' | 'module_grant';
  tariff: string | null;
  days: number | null;
  months: number | null;
  label: string | null;
  extra_devices: number;
};

export type ClientPayment = {
  id: string;
  status: PaymentStatus;
  amount: Amount;
  refunded: Amount | null;
  bonus?: Amount;
  method: string;
  autorenew: boolean;
  repeat: 'balance' | 'review' | null;
  purchase: Purchase | null;
  created_at: string;
  paid_at: string | null;
  expires_at: string | null;
  pay_url: string | null;
};

export type BonusKind = 'email_bonus' | 'channel_bonus' | 'telegram_bonus' | 'referral_welcome' | 'referral_welcome_reversal';

export type ClientBonus = { kind: BonusKind; amount: Amount; created_at: string };

export type PaymentsPage = { items: ClientPayment[]; next: string | null; bonuses?: ClientBonus[] };

export type TopUpMethod = { provider: string; method: string | null; title: string; hint: string; amounts?: Money[]; bonus?: { percent: number; min?: Money; max?: Money }; needs_email?: boolean; receipt_optional?: boolean; needs_phone?: boolean };

export type TopUpOptions = {
  currency: Currency;
  balance: Money;
  min: Money;
  max: Money;
  presets: Money[];
  methods: TopUpMethod[];
};

export type PaymentProgress = { payment_id: string; status: PaymentStatus; order_status: string; subscription_id: number | null; pay_url: string | null };

export type Tone = 'ink2' | 'warn' | 'muted' | 'bad';

export const PAGE = 20;

export function amountText(amount: Amount, format = money): string {
  if (amount.currency === 'XTR') {
    return stars(amount.minor);
  }
  return format({ minor: amount.minor, currency: amount.currency });
}

export function purchaseText(payment: ClientPayment): string {
  const p = payment.purchase;
  if (!p) {
    return t('Оплата');
  }
  const span = periodLabel(p.days) ?? '';
  const tariff = p.tariff ?? t('Подписка');
  switch (p.kind) {
    case 'top_up':
      return t('Пополнение баланса');
    case 'change':
      return span ? t('Переход на «{tariff}» · {span}', { tariff, span }) : t('Переход на «{tariff}»', { tariff });
    case 'trial':
      return t('Пробный период');
    case 'module':
      return p.label ?? t('Дополнительная услуга');
    default:
      return planWithTerm(tariff, span || null, p.days);
  }
}

export function expired(payment: ClientPayment, now = Date.now()): boolean {
  return payment.status === 'pending' && !!payment.expires_at && new Date(payment.expires_at).getTime() <= now;
}

export function paymentState(payment: ClientPayment, now = Date.now()): { text: string; tone: Tone } {
  switch (payment.status) {
    case 'paid':
      return { text: t('Оплачено'), tone: 'ink2' };
    case 'pending':
      return expired(payment, now) ? { text: t('Отменено'), tone: 'muted' } : { text: t('Ждёт оплаты'), tone: 'warn' };
    case 'refunded':
    case 'partially_refunded':
      return { text: t('Возврат'), tone: 'ink2' };
    case 'failed':
      return { text: t('Не прошла'), tone: 'muted' };
    default:
      return { text: t('Отменено'), tone: 'muted' };
  }
}

export function paymentNote(payment: ClientPayment, format = money): string {
  const parts = [payment.autorenew ? t('{method}, автопродление', { method: payment.method }) : payment.method];
  if (payment.status === 'refunded') {
    parts.push(t('деньги вернули'));
  } else if (payment.refunded) {
    parts.push(t('вернули {refunded} из {amount}', { refunded: amountText(payment.refunded, format), amount: amountText(payment.amount, format) }));
  } else if (expired(payment)) {
    parts.push(t('время оплаты вышло'));
  }
  if (payment.bonus && payment.bonus.currency !== 'XTR') {
    parts.push(t('бонус за пополнение {bonus}', { bonus: moneyExact({ minor: payment.bonus.minor, currency: payment.bonus.currency }) }));
  }
  if (payment.repeat === 'balance') {
    parts.push(t('повторная оплата, деньги на балансе'));
  } else if (payment.repeat === 'review') {
    parts.push(t('повторная оплата, проверяем'));
  }
  return parts.join(' · ');
}

export function paymentWhen(payment: ClientPayment): string {
  return dateTime(payment.paid_at ?? payment.created_at);
}

export function bonusTitle(kind: BonusKind): string {
  switch (kind) {
    case 'email_bonus':
      return t('Бонус за привязку почты');
    case 'channel_bonus':
      return t('Бонус за подписку на канал');
    case 'telegram_bonus':
      return t('Бонус за привязку Telegram');
    case 'referral_welcome':
      return t('Бонус за приглашение');
    case 'referral_welcome_reversal':
      return t('Бонус за приглашение снят');
  }
}

export function bonusAmount(bonus: ClientBonus, format = money): string {
  const { minor, currency } = bonus.amount;
  return minor < 0 ? `−${amountText({ minor: -minor, currency }, format)}` : `+${amountText(bonus.amount, format)}`;
}

export function bonusState(bonus: ClientBonus): string {
  return bonus.amount.minor < 0 ? t('Возврат') : t('Начислено');
}

export function bonusPlace(bonus: ClientBonus): string {
  return bonus.amount.minor < 0 ? t('с баланса') : t('на баланс');
}

export function bonusWhen(bonus: ClientBonus): string {
  return dateTime(bonus.created_at);
}

export function bonusKey(bonus: ClientBonus): string {
  return `${bonus.kind}:${bonus.created_at}`;
}

export function payUntil(payment: ClientPayment): string {
  return payment.expires_at ? t('Оплатить до {time}', { time: timeHM(payment.expires_at) }) : t('Оплатить');
}

export function absoluteUrl(url: string): string {
  try {
    return new URL(url, window.location.origin).toString();
  } catch {
    return url;
  }
}

export function paymentsCount(n: number): string {
  return count(n, 'оплата', 'оплаты', 'оплат');
}

export function limitsText(options: TopUpOptions, format = money): string {
  return t('от\u00a0{min} до\u00a0{max}', { min: format(options.min), max: format(options.max) });
}

export function parseAmount(raw: string, currency: Currency): number | null {
  const cleaned = raw
    .replace(/[\s $₽]/g, '')
    .replace(',', '.')
    .trim();
  if (!cleaned) {
    return null;
  }
  const pattern = currency === 'RUB' ? /^\d{1,9}$/ : /^\d{1,7}(\.\d{1,2})?$/;
  if (!pattern.test(cleaned)) {
    return null;
  }
  const [whole = '0', frac = ''] = cleaned.split('.');
  return Number(whole) * 100 + Number(frac.padEnd(2, '0'));
}

export function wireAmount(minor: number, currency: Currency): string {
  return currency === 'RUB' ? String(Math.round(minor / 100)) : (minor / 100).toFixed(2);
}

export function topUpBonus(minor: number, method: TopUpMethod | null): number {
  return bonusOf(minor, method?.bonus);
}

export function bonusMark(method: TopUpMethod, minor: number | null, format = money): string | null {
  const bonus = method.bonus;
  if (!bonus) {
    return null;
  }
  if (bonus.min && (minor === null || !bonusReached(minor, bonus))) {
    return t('+{percent}% от\u00a0{min}', { percent: bonus.percent, min: format(bonus.min) });
  }
  return `+${bonus.percent}%`;
}

export function bonusText(minor: number, currency: Currency, method: TopUpMethod | null, format = money): string | null {
  if (method?.bonus?.min && !bonusReached(minor, method.bonus)) {
    return t('Бонус от {min}', { min: format(method.bonus.min) });
  }
  const bonus = topUpBonus(minor, method);
  if (bonus <= 0) {
    return null;
  }
  return t('На баланс придёт {total}: {amount} и бонус {bonus}', {
    total: moneyExact({ minor: minor + bonus, currency }),
    amount: format({ minor, currency }),
    bonus: moneyExact({ minor: bonus, currency }),
  });
}

export function waitTitle(state: PayState): string {
  switch (state) {
    case 'paid':
    case 'ready':
      return t('Оплата прошла');
    case 'late':
    case 'review':
      return t('Оплата принята');
    case 'failed':
      return t('Оплата не прошла');
    case 'waiting':
      return t('Ждём оплату');
  }
}

export function finished(progress: PaymentProgress): boolean {
  return ['fulfilled', 'review', 'canceled', 'refunded'].includes(progress.order_status);
}
