import { api } from '../../lib/api';
import type { Money } from '../../lib/format';
import type { Currency } from '../../lib/types';
import { fromRaw, toRaw } from '../tariffs/model';
import { BONUS_LIMIT_MINOR } from './emailReminder';

export type TelegramBonusView = { bonus: Money | null; currency: Currency };

function savedMinor(view: TelegramBonusView): number | null {
  return view.bonus && view.bonus.currency === view.currency && view.bonus.minor > 0 ? view.bonus.minor : null;
}

export function telegramBonusRaw(view: TelegramBonusView): string {
  const minor = savedMinor(view);
  return minor === null ? '' : toRaw(minor, view.currency);
}

export function telegramBonusMinor(raw: string, currency: Currency): number | null | 'bad' {
  const minor = fromRaw(raw, currency);
  if (minor === 'bad' || (minor !== null && minor > BONUS_LIMIT_MINOR)) {
    return 'bad';
  }
  return minor === 0 ? null : minor;
}

export function telegramBonusChanged(view: TelegramBonusView, raw: string): boolean {
  const next = telegramBonusMinor(raw, view.currency);
  return next !== 'bad' && next !== savedMinor(view);
}

export async function loadTelegramBonus(): Promise<TelegramBonusView> {
  return api<TelegramBonusView>('/api/admin/settings/telegram_bonus');
}

export async function saveTelegramBonus(minor: number | null): Promise<TelegramBonusView> {
  return api<TelegramBonusView>('/api/admin/settings/telegram_bonus', { method: 'PUT', body: { bonus_minor: minor } });
}
