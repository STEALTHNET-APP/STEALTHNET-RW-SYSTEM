import { useCallback, useEffect, useState } from 'react';
import { Link, useLocation, useNavigate } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { usePhone } from '../../lib/media';
import { PhoneHeader } from '../phone';
import { useSession } from '../session';
import { Switch } from '../ui';
import { Answers } from './Answers';
import { BASE, ROOT, type State } from './model';
import { Question } from './Question';
import '../form.css';
import '../home/phone.css';
import '../analytics/analytics.css';
import '../pages/bot.css';
import './leaving.css';

const TITLE = 'Почему уходят';
const QUESTION = `${ROOT}/question`;

export function Leaving() {
  const { can, reload } = useSession();
  const phone = usePhone();
  const navigate = useNavigate();
  const { pathname } = useLocation();
  const [state, setState] = useState<State | null>(null);
  const [off, setOff] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const question = pathname.startsWith(QUESTION);
  const allowed = can('clients_read');

  const load = useCallback(async () => {
    try {
      setState(await api<State>(`${BASE}/state`));
      setOff(false);
      setError(null);
    } catch (err) {
      const disabled = err instanceof ApiError && err.code === 'module.disabled';
      setOff(disabled);
      setError(disabled ? null : err instanceof ApiError ? err.message : 'Раздел не загрузился');
    }
  }, []);

  useEffect(() => {
    if (allowed) {
      void load();
    }
  }, [allowed, load]);

  const toggle = async () => {
    setBusy(true);
    setError(null);
    try {
      await api('/api/admin/modules/leaving', { method: 'PATCH', body: { enabled: off } });
      await Promise.all([reload(), load()]);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Модуль не переключился');
    } finally {
      setBusy(false);
    }
  };

  const tabs = (
    <nav className="bt-tabs" aria-label={TITLE}>
      <Link to={ROOT} className="hov" aria-current={question ? undefined : 'page'}>
        Ответы
      </Link>
      <Link to={QUESTION} className="hov" aria-current={question ? 'page' : undefined}>
        Вопрос клиенту
      </Link>
    </nav>
  );

  const power =
    can('modules') && (state || off) ? (
      <span className="lv-power">
        <span>{off ? 'Бот не спрашивает' : 'Бот спрашивает'}</span>
        <Switch on={!off} onToggle={() => void toggle()} label="Бот спрашивает клиентов" disabled={busy} />
      </span>
    ) : null;

  let body;
  if (!allowed) {
    body = <p className="muted">Раздел доступен администраторам с правом «Клиенты».</p>;
  } else if (off) {
    body = (
      <p className="lv-note">
        Модуль выключен: бот никому не задаёт вопрос. Ответы, которые уже собраны, сохранились.
        {can('modules') ? null : ' Включить его можно с правом «Модули».'}
      </p>
    );
  } else if (!state) {
    body = error ? null : <p className="muted">Загружаем…</p>;
  } else {
    body = (
      <>
        {tabs}
        {state.broadcasts ? null : (
          <p className="lv-note warn" role="status">
            Вопрос уходит через «Рассылки», а этот модуль выключен: пока он выключен, клиенты вопрос не получат.{' '}
            {can('modules') ? <Link to="/admin/modules/broadcast">Включить «Рассылки»</Link> : null}
          </p>
        )}
        {question ? (
          <Question state={state} onState={setState} />
        ) : (
          <Answers state={state} onSetup={() => navigate(QUESTION)} />
        )}
      </>
    );
  }

  const failure = error ? (
    <p className="err" role="alert">
      {error}
    </p>
  ) : null;

  if (phone) {
    return (
      <div className="hp lv">
        <PhoneHeader title={TITLE} />
        {power}
        {failure}
        {body}
      </div>
    );
  }
  return (
    <div className="lv">
      <div className="lv-head">
        <h1 className="page-title tight">{TITLE}</h1>
        {power}
      </div>
      {failure}
      {body}
    </div>
  );
}
