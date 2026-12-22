import { useCallback, useEffect, useRef, useState, type MouseEvent as ReactMouseEvent } from 'react';
import { Link, useNavigate, useSearchParams } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { groupDigits, traffic } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { Avatar } from '../Avatar';
import { ClientsTabs } from '../protect/ClientsTabs';
import {
  PERIODS,
  PERIOD_WORD,
  appended,
  barWidth,
  limitText,
  listPath,
  nextSort,
  notes,
  periodOf,
  readAgo,
  sortOf,
  stale,
  summary,
  tariffText,
  totalText,
  type TrafficPage,
  type TrafficRow,
  type TrafficSort,
} from './trafficList';
import { displayName } from './types';
import './clients.css';
import './traffic.css';

const PAGE = 50;

function nameOf(row: TrafficRow): string {
  return displayName({ ...row.client, subscription: null, client: { id: row.client.id } });
}

function handleOf(row: TrafficRow): string {
  const { telegram_username: username, email, id } = row.client;
  return username ? `@${username}` : (email ?? `№${id}`);
}

export function Traffic() {
  const navigate = useNavigate();
  const phone = usePhone();
  const [params, setParams] = useSearchParams();
  const query = params.get('q') ?? '';
  const order = sortOf(params);
  const path = listPath(params, null, PAGE);
  const [input, setInput] = useState(query);
  const [page, setPage] = useState<TrafficPage | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const request = useRef(0);

  const load = useCallback(async (from: string, into: TrafficPage | null) => {
    const id = ++request.current;
    setLoading(true);
    setError(null);
    try {
      const fresh = await api<TrafficPage>(from);
      if (id === request.current) {
        setPage(into ? { ...fresh, items: appended(into.items, fresh.items) } : fresh);
      }
    } catch (err) {
      if (id === request.current) {
        setError(err instanceof ApiError ? err.message : 'Список не загрузился');
      }
    } finally {
      if (id === request.current) {
        setLoading(false);
      }
    }
  }, []);

  useEffect(() => void load(path, null), [load, path]);

  useEffect(() => setInput(query), [query]);

  const patch = useCallback(
    (values: Record<string, string | null>) => {
      const next = new URLSearchParams(params);
      for (const [key, value] of Object.entries(values)) {
        if (value) {
          next.set(key, value);
        } else {
          next.delete(key);
        }
      }
      setParams(next, { replace: true });
    },
    [params, setParams],
  );

  useEffect(() => {
    if (input.trim() === query.trim()) {
      return;
    }
    const timer = window.setTimeout(() => patch({ q: input.trim() || null }), 350);
    return () => window.clearTimeout(timer);
  }, [input, query, patch]);

  const period = periodOf(params) ?? page?.period ?? null;
  const rows = page?.items ?? [];
  const word = PERIOD_WORD[page?.period ?? '30'];
  const pathOf = (row: TrafficRow) => `/admin/clients/${row.client.id}`;

  const open = (event: ReactMouseEvent<HTMLElement>, to: string) => {
    const middle = event.button === 1;
    if (event.defaultPrevented || (event.button !== 0 && !middle) || (event.target as HTMLElement).closest('a, button')) {
      return;
    }
    if (!middle && window.getSelection()?.toString()) {
      return;
    }
    if (middle || event.metaKey || event.ctrlKey || event.shiftKey) {
      window.open(to, '_blank', 'noopener');
    } else {
      navigate(to);
    }
  };

  const bar = (row: TrafficRow) => (
    <span className="tr-line" aria-hidden="true">
      <span style={{ width: `${barWidth(row, page?.top_bytes ?? 0)}%` }} />
    </span>
  );

  const old = (row: TrafficRow) => (page?.period === 'today' && stale(row.read_at) ? <span className="sub">сверено {readAgo(row.read_at)}</span> : null);

  const header = (column: TrafficSort, label: string, right = false) => {
    const on = order.sort === column;
    return (
      <span role="columnheader" className={right ? 'right' : undefined} aria-sort={on ? (order.up ? 'ascending' : 'descending') : undefined}>
        <button type="button" className={on ? 'cl-sort on' : 'cl-sort'} onClick={() => patch({ sort: nextSort(order, column) })}>
          {label}
          <Icon name={on && order.up ? 'arrow-up' : 'arrow-down'} size={14} stroke={2.4} />
        </button>
      </span>
    );
  };

  const sorts: Array<[TrafficSort, string]> = [
    ['period', 'По расходу'],
    ['limit', 'По лимиту'],
    ['total', 'Всего'],
  ];

  const list = phone ? (
    <div className="tr-list">
      {rows.map((row) => (
        <article key={row.client.id} className="tr-card" onClick={(event) => open(event, pathOf(row))}>
          <div>
            <Link to={pathOf(row)} className="tr-name">
              {nameOf(row)}
            </Link>
            <b className="num">{traffic(row.period_bytes)}</b>
          </div>
          {bar(row)}
          <div className="muted">
            <span>
              {tariffText(row)}, {limitText(row)}
            </span>
            {page?.period === 'all' ? null : <span className="num tr-total">всего {totalText(row)}</span>}
          </div>
          {old(row)}
        </article>
      ))}
    </div>
  ) : (
    <div className="cl-scroll">
      <div role="table" aria-label="Трафик клиентов" className={page?.period === 'all' ? 'cl-table tr-table all' : 'cl-table tr-table'}>
        <div role="row" className="cl-row head">
          <span role="columnheader">
            <span className="sr-only">Место</span>
          </span>
          <span role="columnheader">Клиент</span>
          <span role="columnheader">Тариф</span>
          {header('period', word)}
          {header('limit', 'От лимита')}
          {page?.period === 'all' ? null : header('total', 'За всё время', true)}
        </div>
        {rows.map((row, i) => (
          <div
            role="row"
            key={row.client.id}
            className="cl-row hov opens"
            onClick={(event) => open(event, pathOf(row))}
            onAuxClick={(event) => open(event, pathOf(row))}
          >
            <span role="cell" className="num muted">
              {i + 1}
            </span>
            <div role="cell" className="cl-who">
              <Avatar id={row.client.id} name={nameOf(row)} className="av" />
              <span className="two">
                <Link to={pathOf(row)} className="main" title={nameOf(row)}>
                  {nameOf(row)}
                </Link>
                <span className="sub">{handleOf(row)}</span>
              </span>
            </div>
            <span role="cell" className="tr-cut" title={tariffText(row)}>
              {tariffText(row)}
            </span>
            <div role="cell" className="tr-bar">
              <b className="num">{page?.period === 'all' ? totalText(row) : traffic(row.period_bytes)}</b>
              <span className="tr-fill">
                {bar(row)}
                {old(row)}
              </span>
            </div>
            <span role="cell" className="num">
              {limitText(row)}
            </span>
            {page?.period === 'all' ? null : (
              <span role="cell" className="num right">
                {totalText(row)}
              </span>
            )}
          </div>
        ))}
      </div>
    </div>
  );

  return (
    <>
      <header className="cl-head">
        <div className="cl-head-title">
          <h1 className="page-title">Трафик клиентов</h1>
          {page && page.clients > 0 ? <span className="muted">{summary(page)}</span> : null}
        </div>
        <label className="cl-search">
          <Icon name="search" size={18} stroke={1.9} />
          <span className="sr-only">Поиск клиента</span>
          <input type="search" placeholder="Имя, @username, ID, email или ссылка" value={input} onChange={(event) => setInput(event.target.value)} maxLength={200} />
        </label>
      </header>

      <ClientsTabs />

      <div role="group" aria-label="Период" className="chips flt-scroll">
        {PERIODS.map(([key, label]) => (
          <button key={key} type="button" className="chip" aria-pressed={period === key} onClick={() => patch({ period: key })}>
            {label}
          </button>
        ))}
      </div>

      {page ? <p className="muted tr-note">{notes(page).join(' ')}</p> : null}

      {phone && rows.length > 0 ? (
        <div role="group" aria-label="Порядок" className="chips flt-scroll">
          {sorts
            .filter(([key]) => key !== 'total' || page?.period !== 'all')
            .map(([key, label]) => (
              <button key={key} type="button" className="chip" aria-pressed={order.sort === key} onClick={() => patch({ sort: nextSort(order, key) })}>
                {label}
                {order.sort === key ? <Icon name={order.up ? 'arrow-up' : 'arrow-down'} size={14} stroke={2.4} /> : null}
              </button>
            ))}
        </div>
      ) : null}

      <section aria-label="Список клиентов по трафику" className={phone ? undefined : 'cl-sec'} aria-busy={loading}>
        {rows.length > 0 ? list : null}
        {page && !loading && !error && rows.length === 0 ? (
          <div className="cl-empty">
            {query ? 'Никого не нашлось.' : page.period === 'all' ? 'Клиенты ещё не расходовали трафик.' : 'За этот период расхода нет. Посмотрите «За всё время».'}
          </div>
        ) : null}
        {!page && loading ? <div className="cl-empty">Считаем трафик…</div> : null}
        {error ? (
          <div className="cl-empty" role="alert">
            {error}{' '}
            <button type="button" className="cl-more hov" onClick={() => void load(path, null)}>
              Повторить
            </button>
          </div>
        ) : null}
        {page && rows.length > 0 ? (
          <div className="cl-foot">
            <span>
              Показано {groupDigits(rows.length)} из {groupDigits(page.clients)}
            </span>
            {page.next !== null ? (
              <button type="button" className="cl-more hov" disabled={loading} onClick={() => void load(listPath(params, page.next, PAGE), page)}>
                {loading ? 'Загружаем…' : `Показать ещё ${PAGE}`}
              </button>
            ) : null}
          </div>
        ) : null}
      </section>
    </>
  );
}
