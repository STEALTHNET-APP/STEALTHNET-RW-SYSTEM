import { Fragment, useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { Switch } from '../ui';
import { HOURS, hour, PERIODS, periodDates, periodName, recipients, recipientsText, sameSchedule, scheduleOf, type Overview, type Period, type Preview, type Report, type Schedule } from './model';

const BASE = '/api/admin/alert-channels/reports';
const RETRY_MS = 10_000;

type Example = { period: Period; preview: Preview | null };

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function Sample({ report }: { report: Report }) {
  return (
    <div className="ac-rep-msg">
      <p>
        📊 <b>{report.title}</b>
        <br />
        <span className="muted">{report.note}</span>
      </p>
      {report.sections.map((section) => (
        <p key={section.title}>
          <b>{section.title}</b>
          {section.lines.map((line) => (
            <Fragment key={line.label}>
              <br />
              {line.label}: {line.value}
              {line.change ? ` (${line.change})` : ''}
            </Fragment>
          ))}
        </p>
      ))}
      <p>
        <Link to={report.path}>Открыть «Бизнес-аналитику»</Link>
      </p>
    </div>
  );
}

function ExampleRow({ period }: { period: Period }) {
  const [example, setExample] = useState<Example | null>(null);

  useEffect(() => {
    let stale = false;
    let timer = 0;
    const show = (preview: Preview | null) => {
      if (stale) {
        return;
      }
      setExample({ period, preview });
      if (preview?.state === 'preparing') {
        timer = window.setTimeout(load, RETRY_MS);
      }
    };
    const load = () => {
      api<Preview>(`${BASE}/preview`)
        .then(show)
        .catch(() => show(null));
    };
    load();
    return () => {
      stale = true;
      window.clearTimeout(timer);
    };
  }, [period]);

  if (example && example.period === period && (!example.preview || example.preview.state === 'off')) {
    return null;
  }
  const shown = example?.preview ?? null;
  return (
    <div className="row">
      <span className="rc ac-rep">
        <span className="wh-label">Так выглядит отчёт {periodName(shown?.report?.period ?? period)}</span>
        {shown?.report ? (
          <Sample report={shown.report} />
        ) : (
          <div className="ac-rep-msg ac-rep-wait muted" role="status">
            {shown ? '«Бизнес-аналитика» считает данные в первый раз. Пример появится здесь через пару минут.' : 'Собираем пример…'}
          </div>
        )}
      </span>
    </div>
  );
}

export function Reports({ data, reload }: { data: Overview; reload: () => Promise<void> }) {
  const saved = data.reports;
  const [draft, setDraft] = useState<Schedule>(() => scheduleOf(saved));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [sent, setSent] = useState<Period | null>(null);
  const changed = !sameSchedule(draft, saved);
  const list = recipients(data);

  const act = async (action: () => Promise<void>, fallback: string) => {
    setBusy(true);
    setError(null);
    setSent(null);
    try {
      await action();
    } catch (err) {
      setError(failText(err, fallback));
    } finally {
      setBusy(false);
    }
  };

  const save = () =>
    act(async () => {
      await api(BASE, { method: 'PUT', body: draft });
      await reload();
    }, 'Расписание не сохранилось');

  const send = () =>
    act(async () => {
      const done = await api<{ period: Period }>(`${BASE}/send`, { method: 'POST' });
      setSent(done.period);
    }, 'Отчёт не отправился');

  return (
    <section className="sec" aria-labelledby="ac-rep-h">
      <div className="sec-head">
        <h2 id="ac-rep-h" className="section-title">
          Отчёты по расписанию
        </h2>
        <span className="muted">
          Сводка цифр из «Бизнес-аналитики» и их изменение к прошлому периоду. {recipientsText(list)}
        </span>
      </div>
      <div className="row">
        <span className="rc ac-rep">
          {saved.analytics ? null : (
            <span className="warn-line">
              Отчёты не придут: выключен модуль <Link to="/admin/modules/analytics">«Бизнес-аналитика»</Link>, из него берутся цифры.
            </span>
          )}
          {PERIODS.map(([period, title, about]) => (
            <span key={period} className="ac-rep-line">
              <Switch on={draft[period]} onToggle={() => setDraft({ ...draft, [period]: !draft[period] })} label={`Отчёт ${title.toLowerCase()}`} disabled={busy} />
              <span className="wh-label">{title}</span>
              <span className="muted">{about}</span>
            </span>
          ))}
          <span className="ac-rep-line">
            <span className="wh-label">Присылать в</span>
            <select className="field ac-hour" value={draft.hour} onChange={(e) => setDraft({ ...draft, hour: Number(e.target.value) })} aria-label="Время отправки отчётов" disabled={busy}>
              {HOURS.map((h) => (
                <option key={h} value={h}>
                  {hour(h)}
                </option>
              ))}
            </select>
            <span className="muted">по часам панели, UTC{data.utc_offset}</span>
          </span>
          {error ? (
            <p className="err" role="alert">
              {error}
            </p>
          ) : null}
          <span className="wh-foot">
            <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy || !changed}>
              Сохранить
            </button>
            <button type="button" className="b34" onClick={() => void send()} disabled={busy || !saved.analytics || list.length === 0}>
              Прислать сейчас
            </button>
            <span className="cap" role="status">
              {sent ? `Отчёт ${periodDates(sent)} уйдёт в течение минуты.` : `Отчёт ${periodDates(saved.shown)} уйдёт всем, у кого отмечен вид «Отчёты по расписанию».`}
            </span>
          </span>
        </span>
      </div>
      {saved.analytics ? <ExampleRow period={saved.shown} /> : null}
    </section>
  );
}
