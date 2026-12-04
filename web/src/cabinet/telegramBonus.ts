import { api } from '../lib/api';
import { moneyExact, type Money } from '../lib/format';
import { t } from '../lib/i18n';

export function telegramBonusText(bonus: Money): string {
  return t('За привязку Telegram начислим {amount} на баланс.', { amount: moneyExact(bonus) });
}

export function telegramLinkedText(account: string, bonus: Money | null | undefined): string {
  const linked = t('Telegram привязан: {account}. Теперь им можно входить в кабинет.', { account });
  return bonus ? `${linked} ${t('На баланс начислено {amount}.', { amount: moneyExact(bonus) })}` : linked;
}

export async function hideTelegramReminder(): Promise<void> {
  await api('/api/client/security/logins/telegram/reminder', { method: 'DELETE' });
}
