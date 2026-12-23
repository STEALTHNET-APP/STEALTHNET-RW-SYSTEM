import { useId, useState } from 'react';
import { t } from '../i18n';
import { Icon } from '../icons';
import { answered, NOTHING, picked, type SurveyAnswer, type SurveyCard } from './model';
import './survey.css';

type Props = {
  card: SurveyCard;
  busy?: boolean;
  error?: string | null;
  main: string;
  onAnswer: (answer: SurveyAnswer) => void;
  onSkip: () => void;
  onClose: () => void;
  onNever?: () => void;
};

export function SurveySteps({ card, busy = false, error = null, main, onAnswer, onSkip, onClose, onNever }: Props) {
  const id = useId();
  const [answer, setAnswer] = useState<SurveyAnswer>(NOTHING);
  const [tried, setTried] = useState(false);
  const ready = answered(card, answer);
  const hint = card.note || (card.kind === 'multi' ? t('Можно выбрать несколько.') : '');
  const many = card.kind === 'multi';

  const next = () => {
    if (ready) {
      onAnswer(answer);
    } else {
      setTried(true);
    }
  };

  return (
    <div className="svq">
      <div className="svq-top">
        <span>{card.total > 1 ? t('Вопрос {n} из {total}', { n: card.number, total: card.total }) : t('Опрос')}</span>
        <button type="button" className="svq-x" aria-label={t('Не сейчас')} title={t('Не сейчас')} onClick={onClose} disabled={busy}>
          <Icon name="close" size={20} />
        </button>
      </div>
      <div className="svq-ask">
        <p id={id} className="svq-h">
          {card.text}
        </p>
        {hint ? <p className="svq-note">{hint}</p> : null}
      </div>
      {card.kind === 'text' ? (
        <textarea
          className="svq-area"
          rows={3}
          aria-labelledby={id}
          maxLength={card.words_max}
          value={answer.words}
          onChange={(e) => setAnswer({ options: [], words: e.target.value })}
        />
      ) : (
        <div className={card.row ? 'svq-row' : 'svq-list'} role={many ? 'group' : 'radiogroup'} aria-labelledby={id}>
          {card.options.map((option) => {
            const on = answer.options.includes(option.key);
            return (
              <label key={option.key} className={on ? 'svq-pick on' : 'svq-pick'}>
                <input
                  type={many ? 'checkbox' : 'radio'}
                  name={id}
                  checked={on}
                  onChange={() => setAnswer({ options: picked(card.kind, answer.options, option.key), words: '' })}
                />
                <span>{option.title}</span>
              </label>
            );
          })}
        </div>
      )}
      {error ? (
        <p className="svq-err" role="alert">
          {error}
        </p>
      ) : tried && !ready ? (
        <p className="svq-err" role="alert">
          {card.kind === 'text' ? t('Напишите ответ') : t('Выберите ответ')}
        </p>
      ) : null}
      <div className="svq-btns">
        <button type="button" className={main} onClick={next} disabled={busy}>
          {card.number < card.total ? t('Дальше') : t('Готово')}
        </button>
        {card.required ? null : (
          <button type="button" className="svq-link" onClick={onSkip} disabled={busy}>
            {t('Пропустить')}
          </button>
        )}
      </div>
      {onNever && card.number === 1 ? (
        <button type="button" className="svq-link quiet" onClick={onNever} disabled={busy}>
          {t('Больше не присылать опросы')}
        </button>
      ) : null}
    </div>
  );
}

export function SurveyWords({ text, main, onClose }: { text: string; main: string; onClose: () => void }) {
  return (
    <div className="svq" role="status">
      <p className="svq-h">{text}</p>
      <div className="svq-btns">
        <button type="button" className={main} onClick={onClose}>
          {t('Закрыть')}
        </button>
      </div>
    </div>
  );
}
