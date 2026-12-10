import { useCallback, useEffect, useState } from 'react';
import { Link, useSearchParams } from 'react-router';
import { api } from '../../lib/api';
import { usePhone } from '../../lib/media';
import { useShortList } from '../../lib/useShortList';
import { useSession } from '../session';
import {
  BASE,
  JOURNAL_ROOT,
  SOURCE_TEXT,
  STATE_TEXT,
  actionText,
  canCancel,
  liftText,
  measureText,
  personLabel,
  type JournalItem,
  type LiftOutcome,
  type Measure,
  type Page,
  type Rule,
} from './rules';
import { FailureCard, Screen, at, failText, failure, type Failure } from './shared';

type Measures = { items: Measure[]; total: number };

function query(rule: string | null, client: string | null, waiting: boolean, after?: number): string {
  const params = new URLSearchParams();
  if (rule) {
    params.set('rule', rule);
  }
  if (client) {
    params.set('client', client);
  }
  if (waiting) {
    params.set('waiting', 'true');
  }
  if (after !== undefined) {
    params.set('after', String(after));
  }
  const text = params.toString();
  return text ? `?${text}` : '';
}

export function Journal() {
  const { can } = useSession();
  const [params, setParams] = useSearchParams();
  const rule = params.get('rule');
  const client = params.get('client');
  const waiting = params.get('waiting') === '1';
  const [items, setItems] = useState<JournalItem[] | null>(null);
  const [next, setNext] = useState<number | null>(null);
  const [measures, setMeasures] = useState<Measures | null>(null);
  const [ruleName, setRuleName] = useState<string | null>(null);
  const [error, setError] = useState<Failure | null>(null);
  const [note, setNote] = useState<{ text: string; bad: boolean } | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [asking, setAsking] = useState<number | null>(null);
  const write = can('clients_write');

  const phone = usePhone();
  const shown = useShortList(measures?.items ?? [], phone, undefined, 3);

  const load = useCallback(async () => {
    try {
      const [page, list] = await Promise.all([
        api<Page<JournalItem>>(`${BASE}/journal${query(rule, client, waiting)}`),
        api<Measures>(`${BASE}/measures`),
      ]);
      setItems(page.items);
      setNext(page.next);
      setMeasures(list);
      setError(null);
    } catch (err) {
      setItems((current) => current ?? []);
      setError(failure(err, 'Журнал не загрузился'));
    }
  }, [rule, client, waiting]);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    if (!rule) {
      setRuleName(null);
      return;
    }
    api<Rule[]>(`${BASE}/rules`)
      .then((rules) => setRuleName(rules.find((r) => String(r.id) === rule)?.name ?? `№${rule}`))
      .catch(() => setRuleName(`№${rule}`));
  }, [rule]);

  const more = async () => {
    if (next === null) {
      return;
    }
    setBusy('more');
    try {
      const page = await api<Page<JournalItem>>(`${BASE}/journal${query(rule, client, waiting, next)}`);
      setItems((current) => [...(current ?? []), ...page.items]);
      setNext(page.next);
    } catch (err) {
      setNote({ text: failText(err, 'Не загрузилось'), bad: true });
    } finally {
      setBusy(null);
    }
  };

  const lift = async (measure: Measure) => {
    setBusy(`lift:${measure.id}`);
    setNote(null);
    try {
      const outcome = await api<LiftOutcome>(`${BASE}/measures/${measure.id}/lift`, { method: 'POST' });
      setNote({ text: `${personLabel(measure.client, measure.client_id)}: ${liftText(outcome)}`, bad: outcome.outcome === 'changed' });
      await load();
    } catch (err) {
      setNote({ text: failText(err, 'Меру снять не получилось'), bad: true });
    } finally {
      setBusy(null);
    }
  };

  const cancel = async (item: JournalItem) => {
    setBusy(`cancel:${item.id}`);
    setNote(null);
    try {
      const result = await api<{ canceled: number }>(`${BASE}/chains/${item.id}/cancel`, { method: 'POST' });
      setNote({ text: result.canceled > 0 ? `Отменено шагов: ${result.canceled}` : 'Ждущих шагов уже нет', bad: false });
      await load();
    } catch (err) {
      setNote({ text: failText(err, 'Отменить шаги не получилось'), bad: true });
    } finally {
      setBusy(null);
      setAsking(null);
    }
  };

  const filter = (patch: Record<string, string | null>) => {
    const nextParams = new URLSearchParams(params);
    for (const [key, value] of Object.entries(patch)) {
      if (value === null) {
        nextParams.delete(key);
      } else {
        nextParams.set(key, value);
      }
    }
    setParams(nextParams);
  };

  return (
    <Screen>
      {error ? <FailureCard error={error} /> : null}
      {note ? (
        <p role="status" className={note.bad ? 'err' : 'au-ok'}>
          {note.text}
        </p>
      ) : null}
      {measures && measures.total > 0 ? (
        <section className="card au-measures" aria-labelledby="au-m-h">
          <div className="au-measures-head">
            <h2 id="au-m-h" className="section-title">
              Действующие меры
            </h2>
            <span className="muted">
              {measures.total > measures.items.length ? `Показаны ${measures.items.length} из ${measures.total}. ` : ''}
              {write ? '«Снять» включает подписку или возвращает прежние сквады' : ''}
            </span>
          </div>
          <ul className="au-mlist">
            {shown.rows.map((measure) => (
              <li key={measure.id} className="au-mrow">
                <span className="au-mmain">
                  <Link to={`/admin/clients/${measure.client_id}`}>{personLabel(measure.client, measure.client_id)}</Link>
                  <span className="cap">
                    {measureText(measure)} · правило «{measure.rule_name}» · {at(measure.applied_at)}
                  </span>
                </span>
                {write ? (
                  <button type="button" className="btn-line hov" onClick={() => void lift(measure)} disabled={busy !== null}>
                    {busy === `lift:${measure.id}` ? 'Снимаем…' : 'Снять'}
                  </button>
                ) : null}
              </li>
            ))}
          </ul>
          {shown.rest ? (
            <button type="button" className="btn-line hov" onClick={shown.showAll}>
              Показать ещё {shown.rest}
            </button>
          ) : null}
        </section>
      ) : null}
      <div className="au-filters">
        <span className="segs" role="group" aria-label="Какие срабатывания показать">
          <button type="button" aria-pressed={!waiting} onClick={() => filter({ waiting: null })}>
            Все
          </button>
          <button type="button" aria-pressed={waiting} onClick={() => filter({ waiting: '1' })}>
            Ждут шагов
          </button>
        </span>
        {rule ? (
          <span className="au-chip">
            Правило «{ruleName ?? '…'}»
            <Link to={`${JOURNAL_ROOT}${waiting ? '?waiting=1' : ''}`} className="pr-inline-link">
              Все правила
            </Link>
          </span>
        ) : null}
        {client ? (
          <span className="au-chip">
            Клиент №{client}
            <button type="button" className="pr-inline-link au-link-btn" onClick={() => filter({ client: null })}>
              Все клиенты
            </button>
          </span>
        ) : null}
      </div>
      <section className="card bc-list au-journal" aria-label="Срабатывания">
        {items === null ? <p className="muted bc-pad">Загружаем журнал…</p> : null}
        {items !== null && items.length === 0 && !error ? (
          <p className="muted bc-pad">{waiting ? 'Ждущих шагов нет.' : 'Правила ещё не срабатывали.'}</p>
        ) : null}
        {items?.map((item) => (
          <article key={item.id} className="au-fire">
            <div className="au-fire-head">
              <span className="bc-main">
                <span className="bc-line">
                  <Link to={`/admin/clients/${item.client_id}`}>{personLabel(item.client, item.client_id)}</Link>
                </span>
                <span className="bc-meta">
                  {item.rule_id ? <Link to={`${JOURNAL_ROOT}?rule=${item.rule_id}`}>{item.rule_name}</Link> : `${item.rule_name} (удалено)`} · {SOURCE_TEXT[item.source]} ·{' '}
                  {at(item.fired_at)}
                  {item.subscription_id ? ` · подписка №${item.subscription_id}` : ''}
                </span>
              </span>
              {write && canCancel(item) ? (
                asking === item.id ? (
                  <span className="bc-ask-btns">
                    <button type="button" className="btn-bad" onClick={() => void cancel(item)} disabled={busy !== null}>
                      {busy === `cancel:${item.id}` ? 'Отменяем…' : 'Отменить шаги'}
                    </button>
                    <button type="button" className="btn-line hov" onClick={() => setAsking(null)} disabled={busy !== null}>
                      Оставить
                    </button>
                  </span>
                ) : (
                  <button type="button" className="bc-link bad" onClick={() => setAsking(item.id)} disabled={busy !== null}>
                    Отменить ждущие шаги
                  </button>
                )
              ) : null}
            </div>
            <ol className="au-fsteps">
              {item.steps.map((step) => (
                <li key={step.position} className={`au-fs ${step.state}`}>
                  <span className="au-fs-what">{actionText(step.action)}</span>
                  <span className="au-fs-state">
                    {STATE_TEXT[step.state]}
                    {step.state === 'waiting' ? `, ${at(step.due_at)}` : step.done_at ? `, ${at(step.done_at)}` : ''}
                  </span>
                  {step.note ? <span className="cap au-fs-note">{step.note}</span> : null}
                </li>
              ))}
            </ol>
          </article>
        ))}
        {next !== null ? (
          <div className="bc-pad">
            <button type="button" className="btn-line hov" onClick={() => void more()} disabled={busy !== null}>
              {busy === 'more' ? 'Загружаем…' : 'Показать ещё'}
            </button>
          </div>
        ) : null}
      </section>
    </Screen>
  );
}
