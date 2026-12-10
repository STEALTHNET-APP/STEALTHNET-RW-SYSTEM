import { useCallback, useEffect, useState } from 'react';
import { Link, useSearchParams } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { count, dateTime, groupDigits } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { useSession } from '../session';
import { BASE, PERIODS, percent, sliceRows, totalOf, writeLink, type AnswerCount, type People, type Person, type Report, type State } from './model';

type View = 'people' | 'tariffs' | 'months';

const VIEWS: Array<{ key: View; title: string }> = [
  { key: 'people', title: 'Люди' },
  { key: 'tariffs', title: 'По тарифам' },
  { key: 'months', title: 'По месяцам' },
];

type Props = { state: State; onSetup: () => void };

export function Answers({ state, onSetup }: Props) {
  const phone = usePhone();
  const [params, setParams] = useSearchParams();
  const [report, setReport] = useState<Report | null>(null);
  const [error, setError] = useState<string | null>(null);
  const days = PERIODS.some((p) => p.key === params.get('days')) ? (params.get('days') as string) : '90';
  const wanted = params.get('answer');

  const change = (key: string, value: string | null, replace = false) => {
    const next = new URLSearchParams(params);
    if (value === null) {
      next.delete(key);
    } else {
      next.set(key, value);
    }
    setParams(next, { replace });
  };

  useEffect(() => {
    let alive = true;
    api<Report>(`${BASE}/report${days ? `?days=${days}` : ''}`)
      .then((found) => {
        if (alive) {
          setReport(found);
          setError(null);
        }
      })
      .catch((err) => {
        if (alive) {
          setError(err instanceof ApiError ? err.message : 'Ответы не загрузились');
        }
      });
    return () => {
      alive = false;
    };
  }, [days]);

  if (error) {
    return (
      <p className="err" role="alert">
        {error}
      </p>
    );
  }
  if (!report) {
    return <p className="muted">Загружаем ответы…</p>;
  }

  const first = report.answers.find((a) => a.count > 0)?.key ?? null;
  const picked = report.answers.find((a) => a.key === wanted) ?? (phone ? null : (report.answers.find((a) => a.key === first) ?? null));
  const silent = report.asked - report.answered;

  const top = (
    <div className="lv-top">
      <p>
        {report.asked > 0 ? (
          <>
            Спросили <b className="num">{count(report.asked, 'человека', 'человек', 'человек')}</b>, ответили <b className="num">{groupDigits(report.answered)}</b>
          </>
        ) : (
          <span className="muted">За это время бот ещё никого не спрашивал</span>
        )}
      </p>
      <label className="anp-chip">
        <span className="sr-only">Период</span>
        <select value={days} onChange={(e) => change('days', e.target.value, true)}>
          {PERIODS.map((p) => (
            <option key={p.key} value={p.key}>
              {p.title}
            </option>
          ))}
        </select>
        <Icon name="chevron-down" size={16} stroke={2.2} />
      </label>
    </div>
  );

  if (phone && picked) {
    return (
      <>
        <button type="button" className="lv-back" onClick={() => change('answer', null)}>
          <Icon name="chevron-left" size={18} />
          Все причины
        </button>
        <Reason key={`${picked.key}:${days}`} answer={picked} report={report} days={days} state={state} phone />
      </>
    );
  }

  if (report.answered === 0) {
    return (
      <>
        {top}
        <section className={phone ? 'hp-card lv-empty' : 'card lv-empty'}>
          <p>
            {report.asked > 0
              ? 'Пока никто не ответил. Ответы появятся здесь, как только клиент нажмёт кнопку под вопросом.'
              : `Бот спросит клиента ${daysAfter(state.form.days)} после окончания платной подписки, если он её не продлит.`}
          </p>
          <button type="button" className="b40" onClick={onSetup}>
            Посмотреть вопрос
          </button>
        </section>
      </>
    );
  }

  const reasons = (
    <div className="lv-reasons" role="list" aria-label="Причины">
      {report.answers.map((a) => (
        <button
          key={a.key}
          type="button"
          role="listitem"
          className="lv-reason"
          aria-current={!phone && picked?.key === a.key ? 'true' : undefined}
          onClick={() => change('answer', a.key, !phone)}
        >
          <span className="lv-reason-name">{a.title}</span>
          <span className="lv-reason-n num">{groupDigits(a.count)}</span>
          <span className="lv-reason-s num">{percent(a.count, report.answered)} %</span>
          <span className="lv-bar" aria-hidden="true">
            <i style={{ width: `${percent(a.count, report.answered)}%` }} />
          </span>
        </button>
      ))}
      {silent > 0 ? <p className="lv-silent">{`Не ответили ${count(silent, 'человек', 'человека', 'человек')}`}</p> : null}
    </div>
  );

  if (phone) {
    return (
      <>
        {top}
        <div className="hp-card">{reasons}</div>
      </>
    );
  }
  return (
    <>
      {top}
      <section className="card lv-split">
        {reasons}
        {picked ? <Reason key={`${picked.key}:${days}`} answer={picked} report={report} days={days} state={state} /> : null}
      </section>
    </>
  );
}

function daysAfter(days: number): string {
  return `через ${count(days, 'день', 'дня', 'дней')}`;
}

type ReasonProps = { answer: AnswerCount; report: Report; days: string; state: State; phone?: boolean };

function Reason({ answer, report, days, state, phone = false }: ReasonProps) {
  const { can } = useSession();
  const [view, setView] = useState<View>('people');
  const tools = can('broadcast') && state.broadcasts && answer.count > 0;
  return (
    <div className={phone ? 'lv-reason-page' : 'lv-right'}>
      <div className="lv-rhead">
        <div>
          <h2>{answer.title}</h2>
          <p className="muted">
            {count(answer.count, 'человек', 'человека', 'человек')}, {percent(answer.count, report.answered)} % ответов
          </p>
        </div>
        {tools ? (
          <Link to={writeLink(answer.key, answer.title)} className="btn btn-main lv-write">
            Написать этим людям
          </Link>
        ) : null}
      </div>
      <div className="segs lv-views" role="group" aria-label="Что показать">
        {VIEWS.map((v) => (
          <button key={v.key} type="button" aria-pressed={view === v.key} onClick={() => setView(v.key)}>
            {v.title}
          </button>
        ))}
      </div>
      {view === 'people' ? (
        <PeopleList answer={answer.key} days={days} phone={phone} />
      ) : (
        <Slices rows={sliceRows(view === 'tariffs' ? report.tariffs : report.months, answer.key)} head={view === 'tariffs' ? 'Тариф' : 'Месяц'} />
      )}
    </div>
  );
}

function Slices({ rows, head }: { rows: Array<{ label: string; hits: number; answered: number }>; head: string }) {
  const total = totalOf(rows);
  const line = (row: { label: string; hits: number; answered: number }, sum = false) => (
    <tr key={row.label} className={sum ? 'lv-total' : undefined}>
      <td>{row.label}</td>
      <td className="num">{groupDigits(row.hits)}</td>
      <td className="num">{groupDigits(row.answered)}</td>
      <td className="num">{percent(row.hits, row.answered)} %</td>
    </tr>
  );
  return (
    <table className="lv-table">
      <thead>
        <tr>
          <th>{head}</th>
          <th>Так ответили</th>
          <th>Всего ответов</th>
          <th>Доля</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((row) => line(row))}
        {rows.length > 1 ? line({ label: 'Итого', ...total }, true) : null}
      </tbody>
    </table>
  );
}

function PeopleList({ answer, days, phone }: { answer: string; days: string; phone: boolean }) {
  const [items, setItems] = useState<Person[] | null>(null);
  const [page, setPage] = useState(0);
  const [more, setMore] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(
    async (wanted: number) => {
      setBusy(true);
      try {
        const query = new URLSearchParams({ answer, page: String(wanted) });
        if (days) {
          query.set('days', days);
        }
        const found = await api<People>(`${BASE}/people?${query.toString()}`);
        setItems((cur) => (wanted === 0 ? found.items : [...(cur ?? []), ...found.items]));
        setPage(wanted);
        setMore(found.more);
        setError(null);
      } catch (err) {
        setError(err instanceof ApiError ? err.message : 'Список не загрузился');
      } finally {
        setBusy(false);
      }
    },
    [answer, days],
  );

  useEffect(() => {
    void load(0);
  }, [load]);

  if (error && !items) {
    return (
      <p className="err" role="alert">
        {error}
      </p>
    );
  }
  if (!items) {
    return <p className="muted">Загружаем…</p>;
  }
  if (items.length === 0) {
    return <p className="muted">За это время так никто не ответил</p>;
  }
  return (
    <>
      <div className={phone ? 'hp-card lv-people' : 'lv-people'}>
        {items.map((person) => (
          <Link key={`${person.client_id}:${person.at}`} to={`/admin/clients/${person.client_id}`} className="lv-person">
            <span className="lv-person-who">
              <b>{person.name}</b>
              <span>{person.tariff ?? 'Без тарифа'}</span>
            </span>
            <span className="lv-person-at">{dateTime(person.at)}</span>
            <span className={person.words ? 'lv-person-words' : 'lv-person-words none'}>{person.words ?? 'без пояснения'}</span>
          </Link>
        ))}
      </div>
      {error ? <p className="err">{error}</p> : null}
      {more ? (
        <button type="button" className="b40 lv-more" onClick={() => void load(page + 1)} disabled={busy}>
          {busy ? 'Загружаем…' : 'Показать ещё'}
        </button>
      ) : null}
    </>
  );
}
