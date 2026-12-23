import { useCallback, useEffect, useState } from 'react';
import { Link, useNavigate } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { PhoneHeader } from '../phone';
import { useSession } from '../session';
import { Switch } from '../ui';
import { Editor } from './Editor';
import { ROOT } from './model';
import { SurveyResults } from './SurveyResults';
import { SURVEYS, type Listing, type Survey } from './survey';

type Props = { id: number; questions: boolean; list: Listing };

export function SurveyPage({ id, questions, list }: Props) {
  const { can } = useSession();
  const phone = usePhone();
  const navigate = useNavigate();
  const editable = can('broadcast');
  const [survey, setSurvey] = useState<Survey | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [asking, setAsking] = useState(false);

  const load = useCallback(async () => {
    try {
      setSurvey(await api<Survey>(`${SURVEYS}/${id}`));
      setError(null);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Опрос не загрузился');
    }
  }, [id]);

  useEffect(() => {
    void load();
  }, [load]);

  const act = async (run: () => Promise<void>, fallback: string) => {
    setBusy(true);
    setError(null);
    try {
      await run();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : fallback);
    } finally {
      setBusy(false);
    }
  };

  const toggle = () =>
    act(async () => {
      setSurvey(await api<Survey>(`${SURVEYS}/${id}/enabled`, { method: 'PUT', body: { enabled: !survey?.enabled } }));
    }, 'Опрос не переключился');
  const copy = () =>
    act(async () => {
      const made = await api<Survey>(`${SURVEYS}/${id}/copy`, { method: 'POST' });
      navigate(`${ROOT}/${made.id}/questions`);
    }, 'Копия не создалась');
  const remove = () =>
    act(async () => {
      await api(`${SURVEYS}/${id}`, { method: 'DELETE' });
      navigate(ROOT);
    }, 'Опрос не удалился');

  const back = (
    <Link to={ROOT} className="lv-back">
      <Icon name="chevron-left" size={18} />
      Опросы
    </Link>
  );
  const power = survey ? (
    <span className="lv-power">
      <span>{survey.enabled ? 'Включён' : 'Выключен'}</span>
      <Switch on={survey.enabled} onToggle={() => void toggle()} label={`Опрос «${survey.title}»`} disabled={!editable || busy} />
    </span>
  ) : null;
  const failure = error ? (
    <p className="err" role="alert">
      {error}
    </p>
  ) : null;

  const body = survey ? (
    <>
      <nav className="bt-tabs" aria-label={survey.title}>
        <Link to={`${ROOT}/${id}`} className="hov" aria-current={questions ? undefined : 'page'}>
          Итоги
        </Link>
        <Link to={`${ROOT}/${id}/questions`} className="hov" aria-current={questions ? 'page' : undefined}>
          Вопросы
        </Link>
      </nav>
      {questions ? <Editor survey={survey} list={list} editable={editable} onSaved={setSurvey} /> : <SurveyResults survey={survey} broadcasts={list.broadcasts} />}
      {questions && editable ? (
        asking ? (
          <div className="svl-end" role="group" aria-label="Подтверждение удаления">
            <p>Удалить опрос вместе со всеми ответами? Вернуть их не получится.</p>
            <button type="button" className="btn-bad" onClick={() => void remove()} disabled={busy}>
              Удалить
            </button>
            <button type="button" className="b40" onClick={() => setAsking(false)} disabled={busy}>
              Оставить
            </button>
          </div>
        ) : (
          <div className="svl-end">
            <button type="button" className="b40" onClick={() => void copy()} disabled={busy}>
              Сделать копию
            </button>
            <button type="button" className="svl-drop" onClick={() => setAsking(true)} disabled={busy}>
              Удалить опрос
            </button>
          </div>
        )
      ) : null}
    </>
  ) : error ? null : (
    <p className="muted">Загружаем…</p>
  );

  if (phone) {
    return (
      <div className="hp lv">
        <PhoneHeader title={survey?.title ?? 'Опрос'} />
        {back}
        {power}
        {failure}
        {body}
      </div>
    );
  }
  return (
    <div className="lv">
      {back}
      <div className="lv-head">
        <h1 className="page-title tight">{survey?.title ?? 'Опрос'}</h1>
        {power}
      </div>
      {failure}
      {body}
    </div>
  );
}
