import { t } from '../lib/i18n';
import { SurveySteps, SurveyWords } from '../lib/survey/SurveySteps';
import { useSurvey } from '../lib/survey/useSurvey';

export function MiniSurvey({ on }: { on: boolean }) {
  const desk = useSurvey(on);
  if (!desk) {
    return null;
  }
  const { card, words } = desk;
  return (
    <div className="mn-survey">
      <div className="mn-survey-sheet" role="dialog" aria-modal="true" aria-label={t('Опрос')}>
        {card ? (
          <SurveySteps
            key={`${card.invite}:${card.question}`}
            card={card}
            busy={desk.busy}
            error={desk.error}
            main="mn-main sm"
            onAnswer={desk.answer}
            onSkip={desk.skip}
            onClose={desk.later}
            onNever={desk.never}
          />
        ) : words ? (
          <SurveyWords text={words} main="mn-main sm" onClose={desk.close} />
        ) : null}
      </div>
    </div>
  );
}
