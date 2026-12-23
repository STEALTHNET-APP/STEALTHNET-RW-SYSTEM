import { t } from '../lib/i18n';
import { SurveySteps, SurveyWords } from '../lib/survey/SurveySteps';
import type { SurveyDesk } from '../lib/survey/useSurvey';

export function SurveyCorner({ desk }: { desk: SurveyDesk }) {
  const { card, words } = desk;
  return (
    <aside className="cb-surveycard" data-part="survey" aria-label={t('Опрос')}>
      {card ? (
        <SurveySteps
          key={`${card.invite}:${card.question}`}
          card={card}
          busy={desk.busy}
          error={desk.error}
          main="cb-main sm"
          onAnswer={desk.answer}
          onSkip={desk.skip}
          onClose={desk.later}
          onNever={desk.never}
        />
      ) : words ? (
        <SurveyWords text={words} main="cb-second sm" onClose={desk.close} />
      ) : null}
    </aside>
  );
}
