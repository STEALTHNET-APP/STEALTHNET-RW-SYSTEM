import { useCallback, useEffect, useState } from 'react';
import { Link, useLocation, useNavigate } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { PhoneHeader } from '../phone';
import { useSession } from '../session';
import { Switch } from '../ui';
import { Answers } from './Answers';
import { BASE, ROOT, WHY, type State } from './model';
import { Question } from './Question';
import type { Listing } from './survey';

const TITLE = 'Почему уходят';
const QUESTION = `${WHY}/question`;

type Props = { list: Listing; onList: (list: Listing) => void };

export function Leaving({ list, onList }: Props) {
  const { can } = useSession();
  const phone = usePhone();
  const navigate = useNavigate();
  const { pathname } = useLocation();
  const [state, setState] = useState<State | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const question = pathname.startsWith(QUESTION);
  const on = list.why.enabled;

  const load = useCallback(async () => {
    try {
      setState(await api<State>(`${BASE}/state`));
      setError(null);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Раздел не загрузился');
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const toggle = async () => {
    setBusy(true);
    setError(null);
    try {
      onList(await api<Listing>(`${BASE}/switch`, { method: 'PUT', body: { enabled: !on } }));
      await load();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Вопрос не переключился');
    } finally {
      setBusy(false);
    }
  };

  const back = (
    <Link to={ROOT} className="lv-back">
      <Icon name="chevron-left" size={18} />
      Опросы
    </Link>
  );

  const tabs = (
    <nav className="bt-tabs" aria-label={TITLE}>
      <Link to={WHY} className="hov" aria-current={question ? undefined : 'page'}>
        Ответы
      </Link>
      <Link to={QUESTION} className="hov" aria-current={question ? 'page' : undefined}>
        Вопрос клиенту
      </Link>
    </nav>
  );

  const power = (
    <span className="lv-power">
      <span>{on ? 'Бот спрашивает' : 'Бот не спрашивает'}</span>
      <Switch on={on} onToggle={() => void toggle()} label="Бот спрашивает клиентов" disabled={busy || !can('broadcast')} />
    </span>
  );

  const body = state ? (
    <>
      {tabs}
      {on && !state.broadcasts ? (
        <p className="lv-note warn" role="status">
          Вопрос уходит через «Рассылки», а этот модуль выключен: пока он выключен, клиенты вопрос не получат.{' '}
          {can('modules') ? <Link to="/admin/modules/broadcast">Включить «Рассылки»</Link> : null}
        </p>
      ) : null}
      {question ? <Question state={state} on={on} onState={setState} /> : <Answers state={state} onSetup={() => navigate(QUESTION)} />}
    </>
  ) : error ? null : (
    <p className="muted">Загружаем…</p>
  );

  const failure = error ? (
    <p className="err" role="alert">
      {error}
    </p>
  ) : null;

  if (phone) {
    return (
      <div className="hp lv">
        <PhoneHeader title={TITLE} />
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
        <h1 className="page-title tight">{TITLE}</h1>
        {power}
      </div>
      {failure}
      {body}
    </div>
  );
}
