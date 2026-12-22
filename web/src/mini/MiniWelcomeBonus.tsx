import { t } from '../lib/i18n';
import { welcomeLeft, welcomeText, type WelcomeBonus } from '../lib/referral';

export function MiniWelcomeBonus({ bonus }: { bonus: WelcomeBonus | null | undefined }) {
  if (!bonus) {
    return null;
  }
  const left = welcomeLeft(bonus);
  return (
    <section className="mn-card mn-pad mn-remind" aria-label={t('Бонус за приглашение')}>
      <strong className="mn-remind-title">{t('Бонус за приглашение')}</strong>
      <p className="mn-ink2">{welcomeText(bonus)}</p>
      {left ? <p className="mn-remind-bonus">{left}</p> : null}
    </section>
  );
}
