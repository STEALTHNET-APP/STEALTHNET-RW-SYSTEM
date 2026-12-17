import { msg, t } from '../lib/i18n';
import type { Currency } from '../lib/types';
import type { PayoutOption, Withdrawal, WithdrawalStatus } from './model';

export const WITHDRAWAL_STATUS: Record<WithdrawalStatus, { text: string; tone: string }> = {
  holding: { text: msg('На рассмотрении'), tone: 'muted' },
  pending: { text: msg('На рассмотрении'), tone: 'muted' },
  paid: { text: msg('Выплачено'), tone: 'ok' },
  rejected: { text: msg('Отклонено'), tone: 'bad' },
  canceled: { text: msg('Отменено'), tone: 'muted' },
};

export function payoutDetails(details: string): string {
  const text = details.trim();
  return text.length > 24 && !/\s/.test(text) ? `${text.slice(0, 6)}…${text.slice(-4)}` : text;
}

export function payoutLabel(w: Withdrawal): string {
  return w.method_title?.trim() || w.method;
}

export type PayoutForm = { bank: string; recipient: string; details: string };

export const EMPTY_PAYOUT: PayoutForm = { bank: '', recipient: '', details: '' };

export function payoutProblem(method: PayoutOption, amount: string, form: PayoutForm): string | null {
  if (!amount.trim() || !form.details.trim()) {
    return t('Укажите сумму и реквизиты');
  }
  if (method.recipient && !form.bank.trim()) {
    return t('Укажите название банка');
  }
  if (method.recipient && !form.recipient.trim()) {
    return t('Укажите имя получателя');
  }
  return null;
}

export function payoutFields(method: PayoutOption, form: PayoutForm): Record<string, string> {
  const fields = { method: method.id, details: form.details.trim() };
  return method.recipient ? { ...fields, bank: form.bank.trim(), recipient: form.recipient.trim() } : fields;
}

export function payoutTarget(w: Withdrawal): string {
  return w.recipient ? `•• ${w.details.slice(-4)}` : payoutDetails(w.details);
}

export function payoutTo(w: Withdrawal): string | null {
  return w.recipient ? [w.bank, w.recipient].filter(Boolean).join(', ') : null;
}

export function firstPayout(methods: PayoutOption[], currency: Currency): string {
  const usual = currency === 'RUB' ? 'sbp' : 'usdt_trc20';
  return (methods.find((m) => m.id === usual) ?? methods[0])?.id ?? '';
}
