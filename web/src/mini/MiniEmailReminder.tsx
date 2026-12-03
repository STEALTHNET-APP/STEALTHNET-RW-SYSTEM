import { useState } from 'react';
import { Link } from 'react-router';
import { bonusText, hideLabel, hideReminder, reminderText } from '../cabinet/emailBonus';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { useMini } from './MiniApp';

export function MiniEmailReminder() {
  const { me, reload, demo } = useMini();
  const [hidden, setHidden] = useState(false);
  const reminder = me.email_reminder;
  if (!reminder || hidden) {
    return null;
  }
  const hide = () => {
    setHidden(true);
    if (demo) {
      return;
    }
    void hideReminder()
      .catch(() => undefined)
      .then(() => reload());
  };
  return (
    <section className="mn-card mn-pad mn-remind" aria-label={t('Почта')}>
      <div className="mn-remind-head">
        <strong className="mn-remind-title">{t('Привяжите почту')}</strong>
        <button type="button" className="mn-x press" aria-label={hideLabel()} onClick={hide}>
          <Icon name="close" size={18} />
        </button>
      </div>
      <p className="mn-ink2">{reminderText()}</p>
      {reminder.bonus ? <p className="mn-remind-bonus">{bonusText(reminder.bonus)}</p> : null}
      <Link to="/app/profile/email" className="mn-main sm mn-btn-link press">
        {t('Привязать почту')}
      </Link>
    </section>
  );
}
