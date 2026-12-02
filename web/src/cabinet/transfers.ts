import { msg } from '../lib/i18n';
import type { Money } from '../lib/format';
import type { Referral, ReferralTransfer, Withdrawal } from './model';

export const TRANSFER_NOTE = msg('С основного баланса можно оплатить подписку. Вывести переведённые деньги будет нельзя.');

export type RefHistoryItem = { kind: 'transfer'; at: string; transfer: ReferralTransfer } | { kind: 'withdrawal'; at: string; withdrawal: Withdrawal };

export function refHistory(data: Referral): RefHistoryItem[] {
  const items: RefHistoryItem[] = [
    ...(data.transfers ?? []).map((transfer) => ({ kind: 'transfer' as const, at: transfer.created_at, transfer })),
    ...(data.withdrawals ?? []).map((withdrawal) => ({ kind: 'withdrawal' as const, at: withdrawal.created_at, withdrawal })),
  ];
  return items.sort((a, b) => Date.parse(b.at) - Date.parse(a.at));
}

export function wholeAmount(balance: Money): string {
  return String(balance.minor / 100);
}

export function amountBody(raw: string): string {
  return raw.trim().replace(/\s/g, '').replace(',', '.');
}

export function requestId(): string {
  if (typeof crypto !== 'undefined' && 'randomUUID' in crypto) {
    return crypto.randomUUID();
  }
  const hex = Array.from({ length: 32 }, () => Math.floor(Math.random() * 16).toString(16)).join('');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-4${hex.slice(13, 16)}-a${hex.slice(17, 20)}-${hex.slice(20, 32)}`;
}
