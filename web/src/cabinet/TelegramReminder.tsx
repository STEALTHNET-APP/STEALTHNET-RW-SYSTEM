import { useState } from 'react';
import { Link } from 'react-router';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { Card, useCabinet } from './CabinetApp';
import { hideLabel } from './emailBonus';
import { hideTelegramReminder, telegramBonusText } from './telegramBonus';

export function TelegramReminderBlock() {
  const { me, reload } = useCabinet();
  const [hidden, setHidden] = useState(false);
  const reminder = me.telegram_reminder;
  if (!reminder || hidden) {
    return null;
  }
  const hide = () => {
    setHidden(true);
    void hideTelegramReminder()
      .catch(() => undefined)
      .then(() => reload());
  };
  return (
    <Card className="cb-remind" label="Telegram">
      <div className="cb-row">
        <h2 className="cb-h2">{t('Привяжите Telegram')}</h2>
        <button type="button" className="cb-x hov" aria-label={hideLabel()} title={hideLabel()} onClick={hide}>
          <Icon name="close" size={18} />
        </button>
      </div>
      <p className="cb-ink2">{t('С Telegram можно входить без почты и пароля, а подписка откроется и в боте.')}</p>
      <p className="cb-remind-bonus">{telegramBonusText(reminder.bonus)}</p>
      <Link to="/cabinet/security#logins" className="cb-main">
        {t('Привязать {provider}', { provider: 'Telegram' })}
      </Link>
    </Card>
  );
}
