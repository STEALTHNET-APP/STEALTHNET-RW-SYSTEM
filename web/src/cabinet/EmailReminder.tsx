import { useState } from 'react';
import { Link } from 'react-router';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { Card, useCabinet } from './CabinetApp';
import { bonusText, hideLabel, hideReminder, reminderText } from './emailBonus';

export function EmailReminderBlock() {
  const { me, reload } = useCabinet();
  const [hidden, setHidden] = useState(false);
  const reminder = me.email_reminder;
  if (!reminder || hidden) {
    return null;
  }
  const hide = () => {
    setHidden(true);
    void hideReminder()
      .catch(() => undefined)
      .then(() => reload());
  };
  return (
    <Card className="cb-remind" label={t('Почта')}>
      <div className="cb-row">
        <h2 className="cb-h2">{t('Привяжите почту')}</h2>
        <button type="button" className="cb-x hov" aria-label={hideLabel()} title={hideLabel()} onClick={hide}>
          <Icon name="close" size={18} />
        </button>
      </div>
      <p className="cb-ink2">{reminderText()}</p>
      {reminder.bonus ? <p className="cb-remind-bonus">{bonusText(reminder.bonus)}</p> : null}
      <Link to="/cabinet/security#email" className="cb-main">
        {t('Привязать почту')}
      </Link>
    </Card>
  );
}
