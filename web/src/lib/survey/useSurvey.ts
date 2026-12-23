import { useCallback, useEffect, useRef, useState } from 'react';
import { useLocation, useNavigate } from 'react-router';
import { useHighlightsOpen } from '../../highlights/openState';
import { api, ApiError } from '../api';
import { t } from '../i18n';
import { NOTHING, SURVEY, SURVEY_EVENT, surveyFits, surveyFrom, type SurveyAnswer, type SurveyCard, type SurveyView } from './model';

const AGAIN = 60_000;

export type SurveyDesk = {
  card: SurveyCard | null;
  words: string | null;
  busy: boolean;
  error: string | null;
  answer: (answer: SurveyAnswer) => void;
  skip: () => void;
  later: () => void;
  never: () => void;
  close: () => void;
};

export function useSurvey(on: boolean, covered = false): SurveyDesk | null {
  const { pathname, search } = useLocation();
  const navigate = useNavigate();
  const [card, setCard] = useState<SurveyCard | null>(null);
  const [words, setWords] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const free = !useHighlightsOpen();
  const asked = useRef(0);
  const open = useRef(false);
  const seen = useRef(new Set<number>());
  const linked = surveyFrom(search);
  open.current = card !== null || words !== null;

  const look = useCallback(async (survey: number | null) => {
    if (survey === null && open.current) {
      return;
    }
    asked.current = Date.now();
    try {
      const view = await api<SurveyView>(survey === null ? SURVEY : `${SURVEY}?survey=${survey}`);
      if (survey === null && open.current) {
        return;
      }
      setCard(view.card);
      setError(null);
      setWords(view.card ? null : (view.thanks ?? (survey === null ? null : view.already ? t('Ответы на этот опрос уже записаны.') : t('Опрос закончился.'))));
    } catch {
      return;
    }
  }, []);

  useEffect(() => {
    if (!on || linked === null) {
      return;
    }
    const rest = new URLSearchParams(search);
    rest.delete('survey');
    const left = rest.toString();
    navigate(left ? `${pathname}?${left}` : pathname, { replace: true });
    void look(linked);
  }, [on, linked, search, pathname, navigate, look]);

  useEffect(() => {
    if (!on) {
      return;
    }
    if (surveyFrom(window.location.search) === null) {
      void look(null);
    }
    const now = () => void look(null);
    const back = () => {
      if (document.visibilityState === 'visible' && Date.now() - asked.current > AGAIN) {
        void look(null);
      }
    };
    window.addEventListener(SURVEY_EVENT, now);
    document.addEventListener('visibilitychange', back);
    return () => {
      window.removeEventListener(SURVEY_EVENT, now);
      document.removeEventListener('visibilitychange', back);
    };
  }, [on, look]);

  const shown = on && !covered && free && surveyFits(pathname) && (card !== null || words !== null);
  const invite = card?.invite ?? null;

  useEffect(() => {
    if (!shown || invite === null || seen.current.has(invite)) {
      return;
    }
    seen.current.add(invite);
    api(`${SURVEY}/shown`, { method: 'POST', body: { invite } }).catch(() => undefined);
  }, [shown, invite]);

  const send = async (path: string, body: object) => {
    setBusy(true);
    setError(null);
    try {
      const view = await api<SurveyView>(`${SURVEY}/${path}`, { method: 'POST', body });
      setCard(view.card);
      setWords(view.card ? null : view.thanks);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : t('Сервер не ответил'));
    } finally {
      setBusy(false);
    }
  };

  if (!shown) {
    return null;
  }
  const say = (answer: SurveyAnswer, skip: boolean) =>
    card ? void send('answer', { invite: card.invite, question: card.question, options: answer.options, words: answer.words.trim() || null, skip }) : undefined;
  return {
    card,
    words,
    busy,
    error,
    answer: (answer) => say(answer, false),
    skip: () => say(NOTHING, true),
    later: () => (card ? void send('later', { invite: card.invite }) : undefined),
    never: () => void send('never', {}),
    close: () => {
      setCard(null);
      setWords(null);
    },
  };
}
