import { Fragment, useCallback, useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { dateTime } from '../../lib/format';
import { personName } from '../home/model';
import { useSession } from '../session';
import { Who, type LimitsData } from './Limits';
import { failText, type Page } from './model';
import { Segs } from './LimitRule';
import { QuotaForm } from './QuotaRule';
import { PACE_HINT, PACES, QUOTAS, quotaActions, quotaInput, quotaState, quotaUsage, sourceText, type Quota, type QuotaEvent, type QuotaInput, type QuotaOptions } from './quotaModel';

const PAGE = 30;

export function useQuotas(off: boolean) {
  const [rules, setRules] = useState<Quota[] | null>(null);
  const [current, setCurrent] = useState<QuotaEvent[]>([]);
  const [history, setHistory] = useState<QuotaEvent[] | null>(null);
  const [next, setNext] = useState<number | null>(null);
  const [options, setOptions] = useState<QuotaOptions | null>(null);
  const [optionsError, setOptionsError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const [r, c] = await Promise.all([api<Quota[]>(QUOTAS), api<Page<QuotaEvent>>(`${QUOTAS}/events?state=current&limit=100`)]);
      setRules(r);
      setCurrent(c.items);
      setHistory(null);
      setNext(null);
      setError(null);
    } catch (err) {
      setRules((x) => x ?? []);
      setError(failText(err, 'Квоты на серверы не загрузились'));
    }
  }, []);

  useEffect(() => {
    if (!off) {
      void load();
    }
  }, [load, off]);

  const loadOptions = useCallback(async () => {
    try {
      setOptions(await api<QuotaOptions>(`${QUOTAS}/options`));
      setOptionsError(null);
    } catch (err) {
      setOptionsError(failText(err, 'Список нод не загрузился'));
    }
  }, []);

  const openHistory = async () => {
    try {
      const page = await api<Page<QuotaEvent>>(`${QUOTAS}/events?state=history&limit=${PAGE}${next === null ? '' : `&after=${next}`}`);
      setHistory((list) => (next === null ? page.items : [...(list ?? []), ...page.items]));
      setNext(page.next);
    } catch (err) {
      setError(failText(err, 'История не загрузилась'));
    }
  };

  const save = async (id: number | null, input: QuotaInput) => {
    await api<Quota>(id === null ? QUOTAS : `${QUOTAS}/${id}`, { method: id === null ? 'POST' : 'PUT', body: input });
    await load();
  };

  const remove = async (id: number) => {
    await api(`${QUOTAS}/${id}`, { method: 'DELETE' });
    await load();
  };

  const lift = async (id: number) => {
    await api(`${QUOTAS}/events/${id}/lift`, { method: 'POST', body: {} });
    await load();
  };

  const pace = async (minutes: string) => {
    await api('/api/admin/modules/limits/config', { method: 'PUT', body: { config: { quota_minutes: minutes }, clear: [] } });
    await loadOptions();
  };

  return { pace, rules, current, history, next, options, optionsError, error, loadOptions, openHistory, save, remove, lift };
}

export type QuotasData = ReturnType<typeof useQuotas>;

const EMPTY = 'Квот нет. Например: 50 ГБ в месяц на игровые серверы, дальше их сквад снимается, а остальные серверы работают.';
const NOT_COUNTED = 'В Remnawave выключен учёт трафика клиентов по нодам, поэтому квоты не сработают. Уберите DISABLE_USER_USAGE_RECORDS из настроек Remnawave.';
const REMOVE = 'Снятые сквады вернутся клиентам в течение двух минут, история сохранится.';

type Editing = { rule: Quota | null } | null;

export function Quotas({ data, phone }: { data: LimitsData; phone?: boolean }) {
  const { can } = useSession();
  const quotas = useQuotas(data.off);
  const [editing, setEditing] = useState<Editing>(null);
  const [asking, setAsking] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const editable = can('modules');
  const writable = can('clients_write');
  const { loadSquads } = data;
  const { loadOptions } = quotas;
  const rules = quotas.rules ?? [];
  const squads = data.squads ?? [];
  const nodes = quotas.options?.nodes ?? [];
  const some = rules.length > 0;

  useEffect(() => {
    if (some || editing) {
      void loadSquads();
      void loadOptions();
    }
  }, [some, editing, loadSquads, loadOptions]);

  if (data.off) {
    return null;
  }

  const run = async (work: () => Promise<void>, text: string) => {
    setBusy(true);
    setFailed(null);
    setNote(null);
    try {
      await work();
      setAsking(null);
      setNote(text);
    } catch (err) {
      setFailed(failText(err, 'Не получилось'));
    } finally {
      setBusy(false);
    }
  };

  const ask = (title: string, text: string, label: string, work: () => Promise<void>, done: string) =>
    phone ? (
      <div className="np-ask">
        <p>
          <strong>{title}</strong> {text}
        </p>
        <div className="np-ask-btns">
          <button type="button" className="np-ok press" disabled={busy} onClick={() => void run(work, done)}>
            {label}
          </button>
          <button type="button" className="np-cancel press" disabled={busy} onClick={() => setAsking(null)}>
            Отменить
          </button>
        </div>
      </div>
    ) : (
      <div role="row" className="pr-ask-row">
        <div role="cell" className="pr-ask">
          <span>
            <b>{title}</b> {text}
          </span>
          <span className="pr-ask-btns">
            <button type="button" className="b34 on-surface hov" disabled={busy} onClick={() => void run(work, done)}>
              {label}
            </button>
            <button type="button" className="b34 on-surface hov" disabled={busy} onClick={() => setAsking(null)}>
              Отменить
            </button>
          </span>
        </div>
      </div>
    );

  const askRemove = (r: Quota) => ask('Удалить квоту?', REMOVE, 'Удалить', () => quotas.remove(r.id), 'Квота удалена');
  const askLift = (e: QuotaEvent) => ask('Вернуть сквад сейчас?', 'До конца периода эта квота для клиента действовать не будет.', 'Вернуть', () => quotas.lift(e.id), 'Сквад возвращён');
  const toggle = (r: Quota) => void run(() => quotas.save(r.id, { ...quotaInput(r), enabled: !r.enabled }), r.enabled ? 'Квота выключена, снятые сквады вернутся в течение двух минут' : 'Квота включена, трафик считается с этого момента');

  const form = editing ? (
    <QuotaForm
      key={editing.rule?.id ?? 'new'}
      rule={editing.rule}
      data={data}
      quotas={quotas}
      phone={phone}
      onDone={(text) => {
        setEditing(null);
        setNote(text);
      }}
    />
  ) : null;

  const notes = (
    <>
      {note ? (
        <p className={phone ? 'hp-quiet' : 'pr-note'} role="status">
          {note}
        </p>
      ) : null}
      {(failed ?? quotas.error) ? (
        <p className={phone ? 'hp-quiet err' : 'err pr-pad'} role="alert">
          {failed ?? quotas.error}
        </p>
      ) : null}
      {some && quotas.options?.counting === false ? (
        <p className={phone ? 'hp-quiet err' : 'err pr-pad'} role="alert">
          {NOT_COUNTED}
        </p>
      ) : null}
    </>
  );

  const paces =
    some && quotas.options ? (
      <div className={phone ? 'hp-card pt-form' : 'pf-field pr-pad'}>
        <span className="pf-label">Проверять расход раз в</span>
        <Segs
          label="Как часто проверять расход"
          options={PACES}
          value={String(quotas.options.minutes)}
          onChange={(minutes) => void run(() => quotas.pace(minutes), 'Частота проверки сохранена')}
          disabled={busy || !editable}
        />
        <span className="cap">{PACE_HINT}</span>
      </div>
    ) : null;

  const about = (r: Quota) => `${r.description} · ${sourceText(r, nodes, squads)}`;

  if (phone) {
    const item = (e: QuotaEvent, actions: boolean) => {
      const state = quotaState(e);
      const key = `lift${e.id}`;
      return (
        <li key={e.id} className="pt-pitem">
          <Link to={`/admin/clients/${e.client_id}`} className="pt-plink">
            <span className="hp-title">{personName(e.client, e.client_id)}</span>
            <span className="hp-note">
              {e.title}: {quotaUsage(e)}
            </span>
            <span className={`hp-note pr-state ${state.tone}`}>{state.text}</span>
            {state.sub ? <span className="hp-note muted">{state.sub}</span> : null}
          </Link>
          {actions && state.active && writable ? (
            asking === key ? (
              askLift(e)
            ) : (
              <button type="button" className="hp-pill pt-pbtn" onClick={() => setAsking(key)}>
                <span>Вернуть сквад</span>
              </button>
            )
          ) : null}
        </li>
      );
    };
    return (
      <section className="hp-group" aria-labelledby="qt-p-h">
        <h2 id="qt-p-h" className="hp-h2">
          Квоты на серверы
        </h2>
        {form}
        {notes}
        {quotas.rules !== null && !some ? <p className="hp-quiet hp-card">{EMPTY}</p> : null}
        {some ? (
          <ul className="hp-card hp-list np-ul" aria-label="Квоты на серверы">
            {rules.map((r) => (
              <li key={r.id} className={r.enabled ? 'pt-pitem' : 'pt-pitem pr-dim'}>
                <span className="pt-plink">
                  <span className="hp-title">{r.title}</span>
                  <span className="hp-note">{about(r)}</span>
                  <span className="hp-note muted">{quotaActions(r, squads)}</span>
                  {r.enabled && r.problem ? <span className="hp-note err">{r.problem}</span> : null}
                  {r.enabled ? null : <span className="hp-note muted">Выключена</span>}
                </span>
                {!editable ? null : asking === `del${r.id}` ? (
                  askRemove(r)
                ) : (
                  <span className="pt-pbtns">
                    <button type="button" className="hp-pill" onClick={() => setEditing({ rule: r })} disabled={editing !== null}>
                      <span>Изменить</span>
                    </button>
                    <button type="button" className="hp-pill" onClick={() => toggle(r)} disabled={busy}>
                      <span>{r.enabled ? 'Выключить' : 'Включить'}</span>
                    </button>
                    <button type="button" className="hp-pill" onClick={() => setAsking(`del${r.id}`)} disabled={busy}>
                      <span>Удалить</span>
                    </button>
                  </span>
                )}
              </li>
            ))}
          </ul>
        ) : null}
        {editable && !editing ? (
          <button type="button" className="pr-padd press" onClick={() => setEditing({ rule: null })}>
            Новая квота
          </button>
        ) : null}
        {paces}
        {quotas.current.length ? (
          <ul className="hp-card hp-list np-ul" aria-label="Квота израсходована сейчас">
            {quotas.current.map((e) => item(e, true))}
          </ul>
        ) : null}
        {quotas.history?.length ? (
          <ul className="hp-card hp-list np-ul" aria-label="История квот">
            {quotas.history.map((e) => item(e, false))}
          </ul>
        ) : null}
        {quotas.history?.length === 0 ? <p className="hp-quiet hp-card">Завершённых случаев ещё не было</p> : null}
        {some && (quotas.history === null || quotas.next !== null) ? (
          <button type="button" className="pr-padd press" onClick={() => void quotas.openHistory()}>
            {quotas.history === null ? 'История квот' : 'Показать ещё'}
          </button>
        ) : null}
      </section>
    );
  }

  const row = (e: QuotaEvent, actions: boolean) => {
    const state = quotaState(e);
    const key = `lift${e.id}`;
    return (
      <Fragment key={e.id}>
        <div role="row" className="pt-row pt-erow">
          <span role="cell" className="pr-cell">
            <Who id={e.client_id} person={e.client} />
          </span>
          <span role="cell" className="pr-cell">
            <span className="pt-strong">{quotaUsage(e)}</span>
            <span className="pr-sub">{[e.title, e.tariff].filter(Boolean).join(' · ')}</span>
          </span>
          <span role="cell" className="pr-cell">
            <span className={`pr-state ${state.tone}`}>{state.text}</span>
            {state.sub ? <span className="pr-sub">{state.sub}</span> : null}
          </span>
          <span role="cell" className="pr-cell">
            {dateTime(e.exceeded_at)}
          </span>
          <span role="cell" className="pr-cell pr-act">
            {actions && state.active && writable ? (
              <button type="button" className="b34 hov" aria-expanded={asking === key} onClick={() => setAsking(asking === key ? null : key)}>
                Вернуть сквад
              </button>
            ) : null}
          </span>
        </div>
        {asking === key ? askLift(e) : null}
      </Fragment>
    );
  };

  const table = (label: string, list: QuotaEvent[], actions: boolean) => (
    <div role="table" aria-label={label}>
      <div role="row" className="pt-row pt-erow pr-th">
        <span role="columnheader">{label}</span>
        <span role="columnheader">Сколько скачал</span>
        <span role="columnheader">Что сделано</span>
        <span role="columnheader">Когда</span>
        <span role="columnheader">
          <span className="sr-only">Действия</span>
        </span>
      </div>
      {list.map((e) => row(e, actions))}
    </div>
  );

  return (
    <>
      {form}
      <section className="card pr-list" aria-labelledby="qt-h">
        <div className="pr-top">
          <h2 id="qt-h" className="section-title">
            Квоты на серверы
          </h2>
          {editable ? (
            <button type="button" className="b34 hov" onClick={() => setEditing({ rule: null })} disabled={editing !== null}>
              Новая квота
            </button>
          ) : null}
        </div>
        {notes}
        {quotas.rules !== null && !some ? <p className="muted pr-pad">{EMPTY}</p> : null}
        {some ? (
          <div role="table" aria-label="Квоты на серверы">
            <div role="row" className="pt-row pt-rrow pr-th">
              <span role="columnheader">Серверы и квота</span>
              <span role="columnheader">Что делаем</span>
              <span role="columnheader">Состояние</span>
              <span role="columnheader">
                <span className="sr-only">Действия</span>
              </span>
            </div>
            {rules.map((r) => (
              <Fragment key={r.id}>
                <div role="row" className={r.enabled ? 'pt-row pt-rrow' : 'pt-row pt-rrow pr-dim'}>
                  <span role="cell" className="pr-cell">
                    <span className="pt-strong">{r.title}</span>
                    <span className="pr-sub">{about(r)}</span>
                    {r.note ? <span className="pr-sub">{r.note}</span> : null}
                  </span>
                  <span role="cell" className="pr-cell">
                    {quotaActions(r, squads)}
                  </span>
                  <span role="cell" className="pr-cell">
                    <span className={`pr-state ${r.enabled ? 'ink' : 'muted'}`}>{r.enabled ? 'Работает' : 'Выключена'}</span>
                    {r.enabled && r.problem ? <span className="pr-sub err">{r.problem}</span> : null}
                  </span>
                  <span role="cell" className="pr-cell pr-act pt-acts">
                    {editable ? (
                      <>
                        <button type="button" className="b34 hov" onClick={() => setEditing({ rule: r })} disabled={editing !== null}>
                          Изменить
                        </button>
                        <button type="button" className="b34 hov" onClick={() => toggle(r)} disabled={busy}>
                          {r.enabled ? 'Выключить' : 'Включить'}
                        </button>
                        <button type="button" className="b34 hov" aria-expanded={asking === `del${r.id}`} onClick={() => setAsking(asking === `del${r.id}` ? null : `del${r.id}`)}>
                          Удалить
                        </button>
                      </>
                    ) : null}
                  </span>
                </div>
                {asking === `del${r.id}` ? askRemove(r) : null}
              </Fragment>
            ))}
          </div>
        ) : null}
        {paces}
        {quotas.current.length ? table('Израсходовали сейчас', quotas.current, true) : null}
        {quotas.history?.length ? table('Раньше', quotas.history, false) : null}
        {quotas.history?.length === 0 ? <p className="muted pr-pad">Завершённых случаев ещё не было</p> : null}
        {some && (quotas.history === null || quotas.next !== null) ? (
          <div className="pr-pad">
            <button type="button" className="b40 hov" onClick={() => void quotas.openHistory()}>
              {quotas.history === null ? 'История квот' : 'Показать ещё'}
            </button>
          </div>
        ) : null}
      </section>
    </>
  );
}
