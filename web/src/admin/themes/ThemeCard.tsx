import { useEffect, useRef, useState, type ReactNode } from 'react';
import { api, ApiError, uploadWithProgress } from '../../lib/api';
import { count, dateLong } from '../../lib/format';
import { usePhone } from '../../lib/media';
import type { Theme } from '../../lib/theme';
import { ThemeSegs } from '../miniapp/Preview';
import { archivePath, rejectionOf, zipProblem, type Rejection, type Scope, type ThemesView } from './model';
import { hasOwnCss, Screens, useSources } from './Screens';
import './themes.css';

const API = '/api/admin/settings/theme';
const SAMPLE = `${API}/sample`;
const PRESENT = `${API}/present`;

function quoted(name: string): string {
  return `«${name}»`;
}

function standing(view: ThemesView): string {
  const { current } = view;
  if (!current) {
    return 'Стоит стандартная тема';
  }
  const place = current.scope === 'all' ? 'на всех экранах' : 'только в мини-приложении';
  return `Стоит ${place} с\u00a0${dateLong(current.since)}`;
}

function Rejected({ rejection }: { rejection: Rejection }) {
  const more = rejection.total - rejection.problems.length;
  return (
    <div className="th-err" role="alert">
      <strong>
        {rejection.archive} не загружен: {rejection.total === 1 ? 'исправьте одно место' : `исправьте ${count(rejection.total, 'место', 'места', 'мест')}`}
      </strong>
      <ul>
        {rejection.problems.map((problem, index) => (
          <li key={index}>
            {problem.file ? <code>{problem.file}</code> : null}
            {problem.file && problem.place ? ', ' : null}
            {problem.place?.startsWith('строка') ? problem.place : problem.place ? <code>{problem.place}</code> : null}
            {problem.file || problem.place ? ': ' : null}
            {problem.text}
          </li>
        ))}
      </ul>
      {more > 0 ? <span className="muted">И ещё {count(more, 'место', 'места', 'мест')}</span> : null}
    </div>
  );
}

export function ThemeCard({ clientTheme }: { clientTheme: Theme | null }) {
  const phone = usePhone();
  const [view, setView] = useState<ThemesView | null>(null);
  const [fresh, setFresh] = useState(true);
  const [theme, setTheme] = useState<Theme>(clientTheme ?? 'light');
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [rejection, setRejection] = useState<Rejection | null>(null);
  const [note, setNote] = useState('');
  const input = useRef<HTMLInputElement>(null);
  const sources = useSources(!!view && (!!view.draft || !!view.current));

  useEffect(() => {
    api<ThemesView>(API)
      .then(setView)
      .catch((err: unknown) => setError(err instanceof ApiError ? err.message : 'Тема сервиса не загрузилась'));
  }, []);

  useEffect(() => {
    if (clientTheme) {
      setTheme(clientTheme);
    }
  }, [clientTheme]);

  const run = async (job: () => Promise<ThemesView>, done: string, failed: string) => {
    setBusy(true);
    setError(null);
    setRejection(null);
    setNote('');
    try {
      setView(await job());
      setFresh(true);
      setNote(done);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : failed);
    } finally {
      setBusy(false);
    }
  };

  const send = async (file: File) => {
    const problem = zipProblem(file, view?.limits.archive_bytes ?? Infinity);
    setError(problem);
    setRejection(null);
    setNote('');
    if (problem) {
      return;
    }
    setBusy(true);
    setProgress(0);
    try {
      const path = `${API}/archive?name=${encodeURIComponent(file.name)}`;
      setView(await uploadWithProgress<ThemesView>(path, file, (p) => setProgress(Math.floor((p.loaded / Math.max(1, p.total)) * 100))));
      setFresh(true);
    } catch (err) {
      const found = err instanceof ApiError ? rejectionOf(err.details, file.name) : null;
      setRejection(found);
      setError(found ? null : err instanceof ApiError ? err.message : 'Архив не загрузился');
    } finally {
      setBusy(false);
      setProgress(null);
    }
  };

  const post = (action: string, body: unknown) => () => api<ThemesView>(`${API}/${action}`, { method: 'POST', body });
  const draft = view?.draft ?? null;
  const current = view?.current ?? null;
  const previous = view?.previous ?? null;

  const apply = (id: string, scope: Scope) =>
    void run(post('apply', { id, scope }), scope === 'all' ? 'Тема применена ко всему сервису' : 'Тема применена к мини-приложению', 'Тема не применилась');

  const pick = (
    <button type="button" className={view && !current ? 'btn-main' : 'btn-line hov'} onClick={() => input.current?.click()} disabled={busy || !view}>
      {progress === null ? 'Загрузить ZIP' : progress < 100 ? `Загружаем… ${progress}\u00a0%` : 'Проверяем…'}
    </button>
  );
  const restore = previous ? (
    <button type="button" className="btn-line hov" disabled={busy} onClick={() => void run(post('restore', { id: previous.id }), `Вернулась тема ${quoted(previous.name)}`, 'Прежняя тема не вернулась')}>
      Вернуть тему {quoted(previous.name)}
    </button>
  ) : null;

  let title = 'Тема сервиса';
  let sub = view ? 'Стоит стандартная. Своя тема сразу меняет цвета, шрифт, логотип, стили и картинки на всех экранах' : 'Загружаем…';
  let foot: ReactNode = (
    <div className="th-foot">
      {pick}
      {restore}
      <span className="th-grow" />
      {view && !view.current ? (
        <a className="th-quiet" href={PRESENT} download="theme.zip">
          Скачать нынешнее
        </a>
      ) : null}
      <a className="th-quiet" href={SAMPLE} download="theme-sample.zip">
        Скачать образец
      </a>
    </div>
  );
  let bar: ReactNode = null;
  if (draft) {
    title = `Новая тема ${quoted(draft.name)}`;
    sub = current ? `Клиенты пока видят тему ${quoted(current.name)}` : 'Клиенты пока видят стандартную тему';
    const main = (
      <button type="button" className="btn-main" disabled={busy} onClick={() => apply(draft.id, 'all')}>
        {phone ? 'Применить' : 'Применить ко всему сервису'}
      </button>
    );
    const drop = (
      <button
        type="button"
        className="btn-line hov"
        disabled={busy}
        onClick={() => void run(() => api<ThemesView>(`${API}/draft?id=${encodeURIComponent(draft.id)}`, { method: 'DELETE' }), 'Новая тема не применена', 'Не получилось убрать тему')}
      >
        Не применять
      </button>
    );
    const mini = (
      <button type="button" className="th-quiet" disabled={busy} onClick={() => apply(draft.id, 'mini')}>
        Только к мини-приложению
      </button>
    );
    foot = phone ? (
      <div className="th-foot">{mini}</div>
    ) : (
      <div className="th-foot">
        {main}
        {drop}
        <span className="th-grow" />
        {mini}
      </div>
    );
    bar = phone ? (
      <div className="th-bar">
        {drop}
        {main}
      </div>
    ) : null;
  } else if (view && current) {
    const other: Scope = current.scope === 'all' ? 'mini' : 'all';
    title = `Тема ${quoted(current.name)}`;
    sub = standing(view);
    foot = (
      <div className="th-foot">
        {pick}
        {restore}
        <span className="th-grow" />
        <button
          type="button"
          className="th-quiet"
          disabled={busy}
          onClick={() => void run(post('scope', { id: current.id, scope: other }), other === 'all' ? 'Тема стоит на всём сервисе' : 'Тема осталась только в мини-приложении', 'Не получилось изменить')}
        >
          {other === 'all' ? 'На весь сервис' : 'Только в мини-приложении'}
        </button>
        <a className="th-quiet" href={archivePath(current.id)} download={`${current.name}.zip`}>
          Скачать ZIP
        </a>
        <button type="button" className="th-quiet" disabled={busy} onClick={() => void run(() => api<ThemesView>(API, { method: 'DELETE' }), 'Вернулась стандартная тема', 'Стандартная тема не вернулась')}>
          Стандартная тема
        </button>
      </div>
    );
  }

  return (
    <>
      <section aria-labelledby="th-h" className="card th" aria-busy={busy}>
        <div className="th-top">
          <div className="head-stack">
            <h2 id="th-h" className="section-title">
              {title}
            </h2>
            <span className="muted">{sub}</span>
          </div>
          {draft || current ? (
            <div className="th-tools">
              {draft ? (
                <div role="group" aria-label="Какую тему показать" className="segs">
                  <button type="button" aria-pressed={fresh} onClick={() => setFresh(true)}>
                    Новая
                  </button>
                  <button type="button" aria-pressed={!fresh} onClick={() => setFresh(false)}>
                    Сейчас
                  </button>
                </div>
              ) : null}
              <ThemeSegs theme={theme} onTheme={setTheme} />
            </div>
          ) : null}
        </div>
        {view && sources && (draft || current) ? <Screens view={view} fresh={fresh} theme={theme} phone={phone} sources={sources} /> : null}
        {draft && sources && hasOwnCss(sources) ? <p className="muted">Ваш CSS останется и ляжет поверх темы</p> : null}
        {(draft ?? current)?.styled ? <p className="muted">На оплате стили темы не действуют: там только её цвета, скругления и логотип</p> : null}
        {foot}
        {rejection ? <Rejected rejection={rejection} /> : null}
        {error ? (
          <p role="alert" className="bad">
            {error}
          </p>
        ) : null}
        <span role="status" className="th-note">
          {note}
        </span>
        <input
          ref={input}
          type="file"
          accept=".zip,application/zip,application/x-zip-compressed"
          hidden
          onChange={(e) => {
            const file = e.target.files?.[0];
            e.target.value = '';
            if (file) {
              void send(file);
            }
          }}
        />
      </section>
      {bar}
    </>
  );
}
