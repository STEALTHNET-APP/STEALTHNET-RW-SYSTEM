import { useCallback, useEffect, useState } from 'react';
import { Link, Navigate, useLocation, useNavigate } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { count, plural } from '../../lib/format';
import { usePhone } from '../../lib/media';
import { PhoneHeader } from '../phone';
import { useSession } from '../session';
import { Switch } from '../ui';
import { Leaving } from './Leaving';
import { ROOT, WHY } from './model';
import { SurveyPage } from './SurveyPage';
import { blankDraft, draftOf, resultText, SURVEYS, whenText, type Listing, type Survey } from './survey';
import '../form.css';
import '../home/phone.css';
import '../analytics/analytics.css';
import '../pages/bot.css';
import './leaving.css';
import './surveys.css';

const TITLE = 'Опросы';

function said(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function Surveys() {
  const { can } = useSession();
  const phone = usePhone();
  const { pathname, search } = useLocation();
  const [list, setList] = useState<Listing | null>(null);
  const [off, setOff] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const allowed = can('clients_read');
  const rest = pathname.slice(ROOT.length).replace(/^\/+|\/+$/g, '');

  const load = useCallback(async () => {
    try {
      setList(await api<Listing>(SURVEYS));
      setOff(false);
      setError(null);
    } catch (err) {
      const disabled = err instanceof ApiError && err.code === 'module.disabled';
      setOff(disabled);
      setError(disabled ? null : said(err, 'Раздел не загрузился'));
    }
  }, []);

  useEffect(() => {
    if (allowed && rest === '') {
      void load();
    }
  }, [allowed, load, rest]);

  useEffect(() => {
    if (allowed && rest !== '' && !list && !off && !error) {
      void load();
    }
  }, [allowed, load, rest, list, off, error]);

  if (rest === 'question') {
    return <Navigate to={`${WHY}/question`} replace />;
  }
  if (rest === '' && new URLSearchParams(search).has('answer')) {
    return <Navigate to={`${WHY}${search}`} replace />;
  }

  const plain = (body: React.ReactNode, right: React.ReactNode = null) =>
    phone ? (
      <div className="hp lv">
        <PhoneHeader title={TITLE} />
        {body}
        {right}
      </div>
    ) : (
      <div className="lv">
        <div className="lv-head">
          <h1 className="page-title tight">{TITLE}</h1>
          {right}
        </div>
        {body}
      </div>
    );

  if (!allowed) {
    return plain(<p className="muted">Раздел доступен администраторам с правом «Клиенты».</p>);
  }
  if (off) {
    return plain(<Off onDone={load} />);
  }
  if (!list) {
    return plain(
      error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : (
        <p className="muted">Загружаем…</p>
      ),
    );
  }
  if (rest === 'why' || rest.startsWith('why/')) {
    return <Leaving list={list} onList={setList} />;
  }
  const found = /^(\d+)(\/questions)?$/.exec(rest);
  if (found) {
    return <SurveyPage key={found[1]} id={Number(found[1])} questions={Boolean(found[2])} list={list} />;
  }
  if (rest !== '') {
    return <Navigate to={ROOT} replace />;
  }
  return <List list={list} onList={setList} phone={phone} />;
}

function Off({ onDone }: { onDone: () => Promise<void> }) {
  const { can, reload } = useSession();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const start = async () => {
    setBusy(true);
    setError(null);
    try {
      await api('/api/admin/modules/leaving', { method: 'PATCH', body: { enabled: true } });
      await Promise.all([reload(), onDone()]);
    } catch (err) {
      setError(said(err, 'Модуль не включился'));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="sec lv-empty">
      <p>Модуль выключен, клиентов никто не спрашивает. Собранные ответы сохранились.{can('modules') ? ' После включения каждый опрос запускается отдельно.' : ' Включить его можно с правом «Модули».'}</p>
      {can('modules') ? (
        <button type="button" className="btn-main btn" onClick={() => void start()} disabled={busy}>
          {busy ? 'Включаем…' : 'Включить модуль'}
        </button>
      ) : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
    </section>
  );
}

type ListProps = { list: Listing; onList: (list: Listing) => void; phone: boolean };

function List({ list, onList, phone }: ListProps) {
  const { can } = useSession();
  const navigate = useNavigate();
  const editable = can('broadcast');
  const [picking, setPicking] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const act = async (key: string, run: () => Promise<void>, fallback: string) => {
    setBusy(key);
    setError(null);
    try {
      await run();
    } catch (err) {
      setError(said(err, fallback));
    } finally {
      setBusy(null);
    }
  };

  const toggle = (survey: Survey) =>
    act(
      `s${survey.id}`,
      async () => {
        const saved = await api<Survey>(`${SURVEYS}/${survey.id}/enabled`, { method: 'PUT', body: { enabled: !survey.enabled } });
        onList({ ...list, surveys: list.surveys.map((one) => (one.id === saved.id ? saved : one)) });
      },
      'Опрос не переключился',
    );

  const create = (key: string) =>
    act(
      'new',
      async () => {
        const template = list.templates.find((one) => one.key === key);
        const made = await api<Survey>(SURVEYS, { method: 'POST', body: template ? draftOf(template) : blankDraft() });
        navigate(`${ROOT}/${made.id}/questions`);
      },
      'Опрос не создался',
    );

  const add = editable ? (
    <button type="button" className="btn-main btn" aria-expanded={picking} onClick={() => setPicking(!picking)}>
      Новый опрос
    </button>
  ) : null;

  const body = (
    <>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {picking ? (
        <section className="sec svl-new" aria-label="С чего начать">
          <p>С чего начать</p>
          <div className="svl-new-btns">
            {list.templates.map((template) => (
              <button key={template.key} type="button" className="b40" onClick={() => void create(template.key)} disabled={busy !== null}>
                {template.title}
              </button>
            ))}
            <button type="button" className="b40" onClick={() => void create('')} disabled={busy !== null}>
              С чистого листа
            </button>
          </div>
          <span className="cap">Опрос появится выключенным: вопросы можно поправить до запуска.</span>
        </section>
      ) : null}
      {list.broadcasts ? null : (
        <p className="lv-note warn" role="status">
          В бот опросы уходят через «Рассылки», а этот модуль выключен. Пока он выключен, опросы видны только в кабинете и мини-приложении, а «Почему уходят» не приходит.{' '}
          {can('modules') ? <Link to="/admin/modules/broadcast">Включить «Рассылки»</Link> : null}
        </p>
      )}
      <section className="sec svl" aria-label={TITLE}>
        <Row
          to={WHY}
          title="Почему уходят"
          when={`Через ${count(list.why.days, 'день', 'дня', 'дней')} после окончания подписки, если её не продлили`}
          result={list.why.asked > 0 ? `Ответили ${list.why.answered} из ${list.why.asked}` : 'Ответов пока нет'}
          on={list.why.enabled}
          disabled={!editable || busy !== null}
          onToggle={() => void act('why', async () => onList(await api<Listing>('/api/admin/m/leaving/switch', { method: 'PUT', body: { enabled: !list.why.enabled } })), 'Опрос не переключился')}
        />
        {list.surveys.map((survey) => (
          <Row
            key={survey.id}
            to={survey.received > 0 ? `${ROOT}/${survey.id}` : `${ROOT}/${survey.id}/questions`}
            title={survey.title}
            when={whenText(survey)}
            result={resultText(survey.received, survey.answered, survey.enabled)}
            on={survey.enabled}
            disabled={!editable || busy !== null}
            onToggle={() => void toggle(survey)}
          />
        ))}
      </section>
      <Pause list={list} onList={onList} editable={editable} />
    </>
  );

  return phone ? (
    <div className="hp lv">
      <PhoneHeader title={TITLE} />
      {add}
      {body}
    </div>
  ) : (
    <div className="lv">
      <div className="lv-head">
        <h1 className="page-title tight">{TITLE}</h1>
        {add}
      </div>
      {body}
    </div>
  );
}

type RowProps = { to: string; title: string; when: string; result: string; on: boolean; disabled: boolean; onToggle: () => void };

function Row({ to, title, when, result, on, disabled, onToggle }: RowProps) {
  return (
    <div className="svl-row">
      <Link to={to} className="svl-link">
        <b>{title}</b>
        <span className="muted">{when}</span>
        <span className="num">{result}</span>
      </Link>
      <Switch on={on} onToggle={onToggle} label={`Опрос «${title}»`} disabled={disabled} />
    </div>
  );
}

function Pause({ list, onList, editable }: { list: Listing; onList: (list: Listing) => void; editable: boolean }) {
  const [days, setDays] = useState(String(list.pause_days));
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<{ text: string; bad: boolean } | null>(null);
  const value = /^\d{1,3}$/.test(days) ? Number(days) : Number.NaN;

  const save = async () => {
    if (!(value >= 0 && value <= list.limits.pause)) {
      setNote({ text: `Число дней от 0 до ${list.limits.pause}`, bad: true });
      return;
    }
    setBusy(true);
    try {
      onList(await api<Listing>(`${SURVEYS}/pause`, { method: 'PUT', body: { days: value } }));
      setNote({ text: 'Сохранено', bad: false });
    } catch (err) {
      setNote({ text: said(err, 'Не сохранилось'), bad: true });
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="sec">
      <div className="row svl-pause">
        <label className="rl" htmlFor="svl-pause">
          Не чаще одного опроса
        </label>
        <div className="rc">
          <div className="svl-days">
            <span>раз в</span>
            <input
              id="svl-pause"
              className="fld"
              inputMode="numeric"
              value={days}
              disabled={!editable || busy}
              onChange={(e) => {
                setDays(e.target.value);
                setNote(null);
              }}
            />
            <span>{plural(value || 0, 'день', 'дня', 'дней')} на клиента, сколько бы опросов ни было включено</span>
            {editable && value !== list.pause_days ? (
              <button type="button" className="b40" onClick={() => void save()} disabled={busy}>
                {busy ? 'Сохраняем…' : 'Сохранить'}
              </button>
            ) : null}
          </div>
          {note ? (
            <span className={note.bad ? 'err' : 'cap'} role="status">
              {note.text}
            </span>
          ) : null}
          <span className="cap">«Почему уходят» приходит по своему сроку. Если 0, ограничения нет.</span>
        </div>
      </div>
    </section>
  );
}
