import { t } from '../lib/i18n';
import { invitationText, welcomeLeft, welcomeText, type Invitation, type WelcomeBonus } from '../lib/referral';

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

export function MiniInvitation({ offer }: { offer: Invitation | null | undefined }) {
  return offer ? (
    <section className="mn-card mn-pad mn-remind" aria-label={t('Скидка по приглашению')}>
      <strong className="mn-remind-title">{t('Скидка по приглашению')}</strong>
      <p className="mn-ink2">{invitationText(offer)}</p>
    </section>
  ) : null;
}
