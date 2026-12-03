import { api } from '../../lib/api';
import { money, type Money } from '../../lib/format';
import type { Currency } from '../../lib/types';
import { fromRaw, toRaw } from '../tariffs/model';

export const BONUS_LIMIT_MINOR = 100_000;

export type EmailReminderView = {
  enabled: boolean;
  bonus: Money | null;
  currency: Currency;
  mail: boolean;
};

export type ReminderForm = { on: boolean; bonus: string };

export function reminderForm(view: EmailReminderView): ReminderForm {
  const bonus = view.bonus && view.bonus.currency === view.currency ? toRaw(view.bonus.minor, view.currency) : '';
  return { on: view.enabled, bonus };
}

export function bonusMinor(form: ReminderForm, currency: Currency): number | null | 'bad' {
  const minor = fromRaw(form.bonus, currency);
  if (minor === 'bad' || (minor !== null && minor > BONUS_LIMIT_MINOR)) {
    return 'bad';
  }
  return minor === 0 ? null : minor;
}

export function reminderChanged(view: EmailReminderView, form: ReminderForm): boolean {
  return JSON.stringify(reminderForm(view)) !== JSON.stringify(form);
}

export function bonusLimitText(currency: Currency): string {
  return money({ minor: BONUS_LIMIT_MINOR, currency });
}

export function unitOf(currency: Currency): string {
  return currency === 'RUB' ? '₽' : '$';
}

export async function loadReminder(): Promise<EmailReminderView> {
  return api<EmailReminderView>('/api/admin/settings/email_reminder');
}

export async function saveReminder(form: ReminderForm, currency: Currency): Promise<EmailReminderView> {
  const minor = bonusMinor(form, currency);
  return api<EmailReminderView>('/api/admin/settings/email_reminder', {
    method: 'PUT',
    body: { enabled: form.on, bonus_minor: minor === 'bad' ? null : minor },
  });
}
