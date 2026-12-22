import { t } from '../lib/i18n';
import { welcomeLeft, welcomeText, type WelcomeBonus } from '../lib/referral';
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
