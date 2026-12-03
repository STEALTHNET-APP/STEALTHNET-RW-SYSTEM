import { api } from '../lib/api';
import { moneyExact, type Money } from '../lib/format';
import { t } from '../lib/i18n';

export function reminderText(): string {
  return t('С почтой можно войти в кабинет, даже если Telegram недоступен, и получать письма о подписке.');
}

export function bonusText(bonus: Money): string {
  return t('За привязку начислим {amount} на баланс.', { amount: moneyExact(bonus) });
}

export function bonusDoneText(bonus: Money): string {
  return t('На баланс начислено {amount}.', { amount: moneyExact(bonus) });
}

export function bonusMissedText(): string {
  return t('За этот адрес бонус уже получали, поэтому второй раз он не начисляется.');
}

export function hideLabel(): string {
  return t('Скрыть на 30 дней');
}

export async function hideReminder(): Promise<void> {
  await api('/api/client/security/email/reminder', { method: 'DELETE' });
}
