import { t } from '../lib/i18n';
import { invitationText, welcomeLeft, welcomeText, type Invitation, type WelcomeBonus } from '../lib/referral';
import { Card } from './CabinetApp';

export function WelcomeBonusBlock({ bonus }: { bonus: WelcomeBonus | null | undefined }) {
  if (!bonus) {
    return null;
  }
  const left = welcomeLeft(bonus);
  return (
    <Card className="cb-remind" label={t('Бонус за приглашение')}>
      <h2 className="cb-h2">{t('Бонус за приглашение')}</h2>
      <p className="cb-ink2">{welcomeText(bonus)}</p>
      {left ? <p className="cb-remind-bonus">{left}</p> : null}
    </Card>
  );
}

export function InvitationBlock({ offer }: { offer: Invitation | null | undefined }) {
  return offer ? (
    <Card className="cb-remind" label={t('Скидка по приглашению')}>
      <h2 className="cb-h2">{t('Скидка по приглашению')}</h2>
      <p className="cb-ink2">{invitationText(offer)}</p>
    </Card>
  ) : null;
}
