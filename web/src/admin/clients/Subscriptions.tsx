import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent as ReactMouseEvent } from 'react';
import { Link, useNavigate, useSearchParams } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { dateNumeric, days, daysLeft, groupDigits, timeHM, traffic, trafficPair } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { Avatar } from '../Avatar';
import { useSession } from '../session';
import { SubscriptionDeleteDialog } from './SubscriptionDeleteDialog';
import { SubscriptionFilters } from './SubscriptionFilters';
import {
  FILTER_KEYS,
  KIND_WORD,
  STATE_CHIPS,
  STATE_WORD,
  appended,
  clientPath,
  conditionsText,
  endedAgo,
  filledPercent,
  filtered,
  handleOf,
  headerSort,
  listPath,
  patched,
  renewWord,
  reportHead,
  reportReasons,
  sortOf,
  stillPicked,
  type SubOutcome,
  type SubPage,
  type SubRow,
  type TariffName,
} from './subscriptionList';
import { devicesOf, displayName } from './types';
import '../client/client.css';
import './clients.css';
import './subscriptions.css';

const PAGE = 50;

type Report = { text: string; lines: { names: string; why: string }[] };

function nameOf(row: SubRow): string {
  return displayName({
    name: row.client.name,
    telegram_id: row.client.telegram_id,
    email: row.client.email,
    subscription: row.remna_username ? { remna: { username: row.remna_username } } : null,
    client: { id: row.client.id },
  });
}

function termView(row: SubRow): { main: string; sub: string } {
  const left = daysLeft(row.expire_at);
  if (left === null) {
    return { main: '—', sub: '' };
  }
  if (left <= 0) {
    return { main: endedAgo(row.expire_at ?? ''), sub: dateNumeric(row.expire_at) };
  }
  const today = new Date(row.expire_at ?? '').toDateString() === new Date().toDateString();
  return today ? { main: 'Сегодня', sub: `до ${timeHM(row.expire_at)}` } : { main: days(left), sub: `до ${dateNumeric(row.expire_at)}` };
}

function trafficView(row: SubRow): { text: string; percent: number | null } {
  if (row.traffic_used_bytes === null && row.traffic_limit_bytes === null) {
    return { text: '—', percent: null };
  }
  const percent = filledPercent(row.traffic_used_bytes, row.traffic_limit_bytes);
  if (percent === null) {
    return { text: `${traffic(row.traffic_used_bytes)} без лимита`, percent };
  }
  return { text: trafficPair(row.traffic_used_bytes ?? 0, row.traffic_limit_bytes ?? 0), percent };
}

function viewOf(row: SubRow) {
  const [word, color] = STATE_WORD[row.status];
  return {
    name: nameOf(row),
    handle: handleOf(row),
    tariff: row.tariff_name ?? 'Без тарифа',
    kind: KIND_WORD[row.kind],
    word,
    color,
    term: termView(row),
    traffic: trafficView(row),
    devices: row.hwid_limit === null ? '—' : devicesOf(row.devices_count ?? 0, row.hwid_limit),
    renew: renewWord(row),
    path: clientPath(row),
  };
}

type View = ReturnType<typeof viewOf>;

function useTopOffset(): number {
  const [top, setTop] = useState(0);
  useEffect(() => {
    const bar = document.querySelector<HTMLElement>('.topbar');
    if (!bar) {
      return;
    }
    const watch = new ResizeObserver(() => setTop(bar.offsetHeight));
    watch.observe(bar);
    return () => watch.disconnect();
  }, []);
  return top;
}

export function Subscriptions() {
  const navigate = useNavigate();
  const { can } = useSession();
  const phone = usePhone();
  const top = useTopOffset();
  const [params, setParams] = useSearchParams();
  const query = params.get('q') ?? '';
  const sort = sortOf(params);
  const state = params.get('status') ?? 'all';
  const path = useMemo(() => listPath(params, null, PAGE), [params]);
  const [input, setInput] = useState(query);
  const [tariffs, setTariffs] = useState<TariffName[]>([]);
  const [page, setPage] = useState<SubPage | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [picked, setPicked] = useState<Set<number>>(new Set());
  const [deleting, setDeleting] = useState(false);
  const [report, setReport] = useState<Report | null>(null);
  const request = useRef(0);
  const reportBox = useRef<HTMLDivElement>(null);
  const removable = can('clients_write') && can('clients_delete');

  useEffect(() => {
    let alive = true;
    api<{ tariffs: TariffName[] }>('/api/admin/clients/filter-options')
      .then((value) => {
        if (alive) {
          setTariffs(value.tariffs);
        }
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);

  const load = useCallback(async () => {
    const id = ++request.current;
    setLoading(true);
    setError(null);
    try {
      const fresh = await api<SubPage>(path);
      if (id === request.current) {
        setPage(fresh);
      }
    } catch (err) {
      if (id === request.current) {
        setPage(null);
        setError(err instanceof ApiError ? err.message : 'Список не загрузился');
      }
    } finally {
      if (id === request.current) {
        setLoading(false);
      }
    }
  }, [path]);

  useEffect(() => {
    setPicked(new Set());
    void load();
  }, [load]);

  useEffect(() => {
    setInput(query);
  }, [query]);

  useEffect(() => {
    if (input.trim() === query.trim()) {
      return;
    }
    const timer = window.setTimeout(() => setParams(patched(params, { q: input.trim() || null }), { replace: true }), 350);
    return () => window.clearTimeout(timer);
  }, [input, query, params, setParams]);

  useEffect(() => {
    if (report) {
      reportBox.current?.scrollIntoView({ block: 'nearest' });
    }
  }, [report]);

  const patch = (values: Record<string, string | null>) => setParams(patched(params, values), { replace: true });

  const reset = () => {
    setInput('');
    patch(Object.fromEntries(FILTER_KEYS.map((key) => [key, null])));
  };

  const more = async () => {
    if (!page?.next || loading) {
      return;
    }
    const id = ++request.current;
    setLoading(true);
    setError(null);
    try {
      const fresh = await api<SubPage>(listPath(params, page.next, PAGE));
      if (id === request.current) {
        setPage({ items: appended(page.items, fresh.items), next: fresh.next });
      }
    } catch (err) {
      if (id === request.current) {
        setError(err instanceof ApiError ? err.message : 'Не удалось догрузить');
      }
    } finally {
      if (id === request.current) {
        setLoading(false);
      }
    }
  };

  const rows = page?.items ?? [];
  const allOn = rows.length > 0 && rows.every((row) => picked.has(row.id));
  const toggleAll = () => setPicked(allOn ? new Set() : new Set(rows.map((row) => row.id)));
  const toggle = (id: number) => {
    const next = new Set(picked);
    if (!next.delete(id)) {
      next.add(id);
    }
    setPicked(next);
  };

  const finish = (outcome: SubOutcome) => {
    const gone = new Set([...outcome.deleted, ...outcome.already]);
    const names = new Map(rows.map((row) => [row.id, nameOf(row)]));
    const left = rows.filter((row) => !gone.has(row.id));
    setDeleting(false);
    setReport({ text: reportHead(outcome), lines: reportReasons(outcome, (id) => names.get(id) ?? `№${id}`) });
    setPicked(new Set(stillPicked([...picked], outcome)));
    if (left.length === 0 && page?.next) {
      void load();
    } else if (page) {
      setPage({ items: left, next: page.next });
    }
  };

  const open = (event: ReactMouseEvent<HTMLElement>, to: string) => {
    const target = event.target as HTMLElement;
    const middle = event.button === 1;
    if (event.defaultPrevented || (event.button !== 0 && !middle) || target.closest('a, button, input, label')) {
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

  const check = (row: SubRow, view: View) =>
    removable ? <input type="checkbox" aria-label={`Выбрать: ${view.name}, ${view.tariff}`} checked={picked.has(row.id)} onChange={() => toggle(row.id)} /> : null;

  const bar = (view: View) =>
    view.traffic.percent === null ? null : (
      <span className={view.traffic.percent >= 90 ? 'sl-bar warn' : 'sl-bar'} aria-hidden="true">
        <span style={{ width: `${view.traffic.percent}%` }} />
      </span>
    );

  const header = (column: 'created' | 'expire', label: string) => {
    const on = sort === column || sort === `-${column}`;
    const down = sort === `-${column}`;
    return (
      <span role="columnheader" aria-sort={on ? (down ? 'descending' : 'ascending') : undefined}>
        <button
          type="button"
          className={on ? 'cl-sort on' : 'cl-sort'}
          title={column === 'created' ? 'По дате создания подписки' : undefined}
          onClick={() => patch({ sort: headerSort(sort, column) })}
        >
          {label}
          <Icon name={on && !down ? 'arrow-up' : 'arrow-down'} size={14} stroke={2.4} />
        </button>
      </span>
    );
  };

  const conditions = conditionsText(params, tariffs);
  const hasFilter = filtered(params);

  return (
    <>
      <header className="cl-head">
        <div className="cl-head-title">
          <Link to="/admin/clients" className="cc-back">
            <Icon name="chevron-left" size={16} stroke={2} />
            Клиенты
          </Link>
          <h1 className="page-title">Подписки</h1>
        </div>
        <label className="cl-search">
          <Icon name="search" size={18} stroke={1.9} />
          <span className="sr-only">Поиск по клиенту или ссылке</span>
          <input type="search" placeholder="Имя, @username, ID, email или ссылка" value={input} onChange={(event) => setInput(event.target.value)} maxLength={200} />
        </label>
      </header>

      <div role="group" aria-label="Статус" className="chips flt-scroll">
        {STATE_CHIPS.map(([key, label]) => (
          <button key={key} type="button" className="chip" aria-pressed={state === key} onClick={() => patch({ status: key === 'all' ? null : key })}>
            {label}
          </button>
        ))}
      </div>

      <SubscriptionFilters
        params={params}
        tariffs={tariffs}
        phone={phone}
        onPatch={patch}
        tail={
          hasFilter ? (
            <button type="button" className="flt-reset hov" onClick={reset}>
              Сбросить
            </button>
          ) : null
        }
      />

      <section aria-label="Список подписок" className={phone ? 'sl-sec phone' : 'sl-sec'} aria-busy={loading}>
        {picked.size > 0 ? (
          <div role="group" aria-label="Действия с выбранными" className="cl-bulk sl-bulk" style={phone ? undefined : { top }}>
            <b>Выбрано: {groupDigits(picked.size)}</b>
            <button type="button" className="b3 hov sl-del" onClick={() => setDeleting(true)}>
              Удалить
            </button>
            <button type="button" className="quiet hov" onClick={() => setPicked(new Set())}>
              Снять выбор
            </button>
          </div>
        ) : null}
        {report ? (
          <div ref={reportBox} className="cl-bulk sl-report" role="status" style={{ scrollMarginTop: top + 76 }}>
            <span className="sl-report-text">{report.text}</span>
            <button type="button" className="quiet hov" onClick={() => setReport(null)}>
              Скрыть
            </button>
            {report.lines.length ? (
              <ul className="cl-del-why">
                {report.lines.map((line) => (
                  <li key={line.why}>
                    <b>{line.names}</b>: {line.why}
                  </li>
                ))}
              </ul>
            ) : null}
          </div>
        ) : null}

        {phone ? (
          <>
            {removable && rows.length > 0 ? (
              <label className="sl-all">
                <input type="checkbox" checked={allOn} onChange={toggleAll} />
                Выбрать показанные
              </label>
            ) : null}
            {rows.map((row) => {
              const view = viewOf(row);
              return (
                <article key={row.id} className={picked.has(row.id) ? 'sl-card sel' : 'sl-card'} onClick={(event) => open(event, view.path)}>
                  <div className="sl-card-head">
                    {removable ? <label className="sl-tick">{check(row, view)}</label> : null}
                    <span className="two">
                      <Link to={view.path} className="main" title={view.name}>
                        {view.name}
                      </Link>
                      <span className="sub" title={view.handle}>
                        {view.handle}
                      </span>
                    </span>
                    <span className="sl-state" style={{ color: view.color }}>
                      {view.word}
                    </span>
                  </div>
                  <dl>
                    <div>
                      <dt>Тариф</dt>
                      <dd>
                        {view.tariff}, {view.kind.toLowerCase()}
                      </dd>
                    </div>
                    <div>
                      <dt>Срок</dt>
                      <dd>{view.term.sub ? `${view.term.main}, ${view.term.sub}` : view.term.main}</dd>
                    </div>
                    <div>
                      <dt>Трафик</dt>
                      <dd>{view.traffic.text}</dd>
                    </div>
                    <div>
                      <dt>Устройства</dt>
                      <dd>{view.devices}</dd>
                    </div>
                    <div>
                      <dt>Автопродление</dt>
                      <dd>{view.renew}</dd>
                    </div>
                  </dl>
                </article>
              );
            })}
          </>
        ) : (
          <div className="cl-scroll">
            <div role="table" aria-label="Подписки" className="sl-table">
              <div role="row" className="cl-row sl-row head">
                <span role="columnheader">{removable ? <input type="checkbox" aria-label="Выбрать все показанные" checked={allOn} onChange={toggleAll} /> : null}</span>
                {header('created', 'Клиент')}
                <span role="columnheader">Тариф и вид</span>
                <span role="columnheader">Статус</span>
                {header('expire', 'Срок')}
                <span role="columnheader">Трафик</span>
                <span role="columnheader">Устройства</span>
                <span role="columnheader">Автопродление</span>
              </div>
              {rows.map((row) => {
                const view = viewOf(row);
                return (
                  <div
                    role="row"
                    key={row.id}
                    className={picked.has(row.id) ? 'cl-row sl-row hov opens sel' : 'cl-row sl-row hov opens'}
                    onClick={(event) => open(event, view.path)}
                    onAuxClick={(event) => open(event, view.path)}
                  >
                    <span role="cell" className="sl-check">
                      {check(row, view)}
                    </span>
                    <div role="cell" className="cl-who">
                      <Avatar id={row.client.id} name={view.name} className="av" />
                      <span className="two">
                        <Link to={view.path} className="main" title={view.name}>
                          {view.name}
                        </Link>
                        <span className="sub" title={view.handle}>
                          {view.handle}
                        </span>
                      </span>
                    </div>
                    <div role="cell" className="two">
                      <span className="sl-cut sl-strong" title={view.tariff}>
                        {view.tariff}
                      </span>
                      <span className="sub">{view.kind}</span>
                    </div>
                    <span role="cell" className="sl-strong" style={{ color: view.color }}>
                      {view.word}
                    </span>
                    <div role="cell" className="two num">
                      <span className="sl-cut sl-strong" title={view.term.main}>
                        {view.term.main}
                      </span>
                      <span className="sub">{view.term.sub}</span>
                    </div>
                    <div role="cell" className="num sl-traffic">
                      <span className="sl-cut" title={view.traffic.text}>
                        {view.traffic.text}
                      </span>
                      {bar(view)}
                    </div>
                    <span role="cell" className="num">
                      {view.devices}
                    </span>
                    <span role="cell" className={view.renew === 'Нет' ? 'sl-cut muted' : 'sl-cut'} title={view.renew}>
                      {view.renew}
                    </span>
                  </div>
                );
              })}
            </div>
          </div>
        )}

        {page && !loading && rows.length === 0 ? (
          <div className="sl-empty">
            <b>{hasFilter ? 'Ничего не нашлось' : 'Подписок пока нет'}</b>
            {conditions.length ? (
              <>
                <span>Включён отбор:</span>
                <ul>
                  {conditions.map((text) => (
                    <li key={text}>{text}</li>
                  ))}
                </ul>
              </>
            ) : null}
            {hasFilter ? (
              <button type="button" className="cl-more hov" onClick={reset}>
                Сбросить
              </button>
            ) : null}
          </div>
        ) : null}
        {!page && loading ? <div className="cl-empty">Загружаем подписки…</div> : null}
        {error ? (
          <div className="cl-empty sl-error" role="alert">
            {error}
            {page ? null : (
              <button type="button" className="cl-more hov" onClick={() => void load()}>
                Повторить
              </button>
            )}
          </div>
        ) : null}
        {rows.length > 0 ? (
          <div className="cl-foot">
            <span>Показано {groupDigits(rows.length)}</span>
            {page?.next ? (
              <button type="button" className="cl-more hov" onClick={() => void more()} disabled={loading}>
                {loading ? 'Загружаем…' : `Показать ещё ${PAGE}`}
              </button>
            ) : null}
          </div>
        ) : null}
      </section>

      {deleting ? <SubscriptionDeleteDialog ids={[...picked]} onClose={() => setDeleting(false)} onDone={finish} /> : null}
    </>
  );
}
