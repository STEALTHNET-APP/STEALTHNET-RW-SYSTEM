import { Fragment, useCallback, useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { dateTime } from '../../lib/format';
import { usePhone } from '../../lib/media';
import { Avatar } from '../Avatar';
import { personName } from '../home/model';
import { PhoneHeader } from '../phone';
import { NoAccess } from '../promo/Promo';
import { contactLine } from '../referral/model';
import { useSession } from '../session';
import { ClientsTabs } from './ClientsTabs';
import { RuleForm } from './LimitRule';
import { Skips, useSkips } from './LimitSkips';
import { clientNames } from './limitClients';
import { Quotas } from './Quotas';
import {
  actionsText,
  exceedState,
  failText,
  isOff,
  LIMITS,
  limitsLead,
  ruleInput,
  usageText,
  windowNote,
  type Exceed,
  type LimitsOptions,
  type LimitsSummary,
  type Page,
  type Rule,
  type RuleInput,
  type Squad,
} from './model';
import { PROTECT_CLOSED, seesProtect } from './sections';
import '../form.css';
import '../promo/promo.css';
import '../referral/referral.css';
import '../home/phone.css';
import './protect.css';

const PAGE = 30;

type ExceedPage = Page<Exceed> & { offset_minutes: number };

function useLimits() {
  const [summary, setSummary] = useState<LimitsSummary | null>(null);
  const [off, setOff] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [rules, setRules] = useState<Rule[] | null>(null);
  const [current, setCurrent] = useState<Exceed[] | null>(null);
  const [history, setHistory] = useState<Exceed[] | null>(null);
  const [historyNext, setHistoryNext] = useState<number | null>(null);
  const [more, setMore] = useState(false);
  const [squads, setSquads] = useState<Squad[] | null>(null);
  const [options, setOptions] = useState<LimitsOptions | null>(null);
  const [optionsError, setOptionsError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const [s, r, c, h] = await Promise.all([
        api<LimitsSummary>(`${LIMITS}/summary`),
        api<Rule[]>(`${LIMITS}/rules`),
        api<ExceedPage>(`${LIMITS}/exceeds?state=current&limit=100`),
        api<ExceedPage>(`${LIMITS}/exceeds?state=history&limit=${PAGE}`),
      ]);
      setSummary(s);
      setRules(r);
      setCurrent(c.items);
      setHistory(h.items);
      setHistoryNext(h.next);
      setOff(false);
      setError(null);
    } catch (err) {
      setOff(isOff(err));
      setError(failText(err, 'Лимиты трафика не загрузились'));
      setRules((x) => x ?? []);
      setCurrent((x) => x ?? []);
      setHistory((x) => x ?? []);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const loadSquads = useCallback(async () => {
    if (squads !== null) {
      return;
    }
    try {
      setSquads(await api<Squad[]>('/api/admin/tariffs/squads'));
    } catch {
      setSquads([]);
    }
  }, [squads]);

  const loadOptions = useCallback(async () => {
    try {
      setOptions(await api<LimitsOptions>(`${LIMITS}/options`));
      setOptionsError(null);
    } catch (err) {
      setOptionsError(failText(err, 'Список тарифов и общий текст не загрузились'));
    }
  }, []);

  const moreHistory = async () => {
    if (historyNext === null) {
      return;
    }
    setMore(true);
    try {
      const page = await api<ExceedPage>(`${LIMITS}/exceeds?state=history&limit=${PAGE}&after=${historyNext}`);
      setHistory((list) => [...(list ?? []), ...page.items]);
      setHistoryNext(page.next);
    } catch (err) {
      setError(failText(err, 'История не загрузилась'));
    } finally {
      setMore(false);
    }
  };

  const save = async (id: number | null, input: RuleInput) => {
    await api<Rule>(id === null ? `${LIMITS}/rules` : `${LIMITS}/rules/${id}`, { method: id === null ? 'POST' : 'PUT', body: input });
    await load();
  };

  const remove = async (id: number) => {
    await api(`${LIMITS}/rules/${id}`, { method: 'DELETE' });
    await load();
  };

  const lift = async (id: number) => {
    await api(`${LIMITS}/exceeds/${id}/lift`, { method: 'POST', body: {} });
    await load();
  };

  return { summary, off, error, rules, current, history, historyNext, more, moreHistory, reload: load, save, remove, lift, squads, loadSquads, options, optionsError, loadOptions };
}

export type LimitsData = ReturnType<typeof useLimits>;

export function Limits() {
  const { can } = useSession();
  return seesProtect(can) ? <LimitsPage /> : <NoAccess title="Лимиты трафика" text={PROTECT_CLOSED} />;
}

function LimitsPage() {
  const phone = usePhone();
  const data = useLimits();
  return phone ? <LimitsPhone data={data} /> : <LimitsDesk data={data} />;
}

export function Who({ id, person }: { id: number; person: Exceed['client'] }) {
  const name = personName(person, id);
  const line = contactLine(person);
  const contact = line === name ? null : line;
  return (
    <Link to={`/admin/clients/${id}`} className="rf-who">
      <Avatar id={id} name={name} className="rf-ava" />
      <span className="pr-cell">
        <span className="rf-name">{name}</span>
        {contact ? <span className="pr-sub">{contact}</span> : null}
      </span>
    </Link>
  );
}

function Off({ phone }: { phone?: boolean }) {
  const text = (
    <>
      <span className="muted">Модуль «Лимиты трафика» выключен. </span>
      <Link to="/admin/modules/limits" className="pr-inline-link">
        Включить модуль
      </Link>
    </>
  );
  return phone ? (
    <p className="hp-quiet hp-card">{text}</p>
  ) : (
    <section className="card card-pad">
      <p>{text}</p>
    </section>
  );
}

type Editing = { rule: Rule | null } | null;

function LimitsDesk({ data }: { data: LimitsData }) {
  const { can } = useSession();
  const [editing, setEditing] = useState<Editing>(null);
  const [note, setNote] = useState<string | null>(null);
  const [liftNote, setLiftNote] = useState<string | null>(null);
  const [asking, setAsking] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [askError, setAskError] = useState<string | null>(null);
  const editable = can('modules');
  const writable = can('clients_write');
  const squads = data.squads ?? [];
  const { loadSquads } = data;
  const skips = useSkips(data.off);

  useEffect(() => {
    if ((data.rules ?? []).some((r) => r.restriction === 'squad')) {
      void loadSquads();
    }
  }, [data.rules, loadSquads]);

  const run = async (work: () => Promise<void>, done: () => void) => {
    setBusy(true);
    setAskError(null);
    try {
      await work();
      setAsking(null);
      done();
    } catch (err) {
      setAskError(failText(err, 'Не получилось'));
    } finally {
      setBusy(false);
    }
  };

  const rules = data.rules ?? [];
  const current = data.current ?? [];
  const history = data.history ?? [];

  const exceedRow = (e: Exceed, actions: boolean) => {
    const state = exceedState(e);
    const key = `lift${e.id}`;
    return (
      <Fragment key={e.id}>
        <div role="row" className="pt-row pt-erow">
          <span role="cell" className="pr-cell">
            <Who id={e.client_id} person={e.client} />
          </span>
          <span role="cell" className="pr-cell">
            <span className="pt-strong">{usageText(e)}</span>
            <span className="pr-sub">{[e.tariff, e.rule].filter(Boolean).join(' · ')}</span>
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
                Снять ограничение
              </button>
            ) : null}
          </span>
        </div>
        {asking === key ? (
          <div role="row" className="pr-ask-row">
            <div role="cell" className="pr-ask">
              <span>
                <b>Снять ограничение сейчас?</b> Подписка клиента {personName(e.client, e.client_id)} снова заработает, не дожидаясь срока.
              </span>
              <span className="pr-ask-btns">
                <button type="button" className="b34 on-surface hov" disabled={busy} onClick={() => void run(() => data.lift(e.id), () => setLiftNote('Ограничение снято, клиент получит сообщение'))}>
                  {busy ? 'Снимаем…' : 'Снять'}
                </button>
                <button type="button" className="b34 on-surface hov" disabled={busy} onClick={() => setAsking(null)}>
                  Отменить
                </button>
              </span>
              {askError ? (
                <span className="err rf-ask-err" role="alert">
                  {askError}
                </span>
              ) : null}
            </div>
          </div>
        ) : null}
      </Fragment>
    );
  };

  return (
    <div className="pr-page">
      <div className="pr-head">
        <h1 className="page-title tight">Лимиты трафика</h1>
        {editable && !data.off ? (
          <span className="pr-head-acts">
            <button type="button" className="btn-main btn" onClick={() => setEditing({ rule: null })} disabled={editing !== null}>
              Новое правило
            </button>
          </span>
        ) : null}
      </div>
      <ClientsTabs />
      {data.off ? <Off /> : null}
      {data.summary ? <p className="rf-lead">{limitsLead(data.summary)}</p> : null}
      {data.error && !data.off ? (
        <p className="rf-lead" role="alert">
          <span className="err rf-err">{data.error}</span>
        </p>
      ) : null}
      {editing ? (
        <RuleForm
          rule={editing.rule}
          data={data}
          skipped={skips.list ?? []}
          onDone={(text) => {
            setEditing(null);
            setNote(text);
          }}
        />
      ) : null}

      {data.off ? null : (
        <section className="card pr-list" aria-labelledby="lm-r-h">
          <div className="pr-top">
            <h2 id="lm-r-h" className="section-title">
              Правила
            </h2>
          </div>
          {note ? (
            <p className="pr-note" role="status">
              {note}
            </p>
          ) : null}
          {data.rules === null ? <p className="muted pr-pad">Загружаем правила…</p> : null}
          {data.rules !== null && rules.length === 0 ? <p className="muted pr-pad">Правил нет. Например: подписки без лимита трафика, 100 ГБ за сутки — предупредить клиента и сообщить админам.</p> : null}
          {rules.length ? (
            <div role="table" aria-label="Правила">
              <div role="row" className="pt-row pt-rrow pr-th">
                <span role="columnheader">Порог</span>
                <span role="columnheader">Что делаем</span>
                <span role="columnheader">Состояние</span>
                <span role="columnheader">
                  <span className="sr-only">Действия</span>
                </span>
              </div>
              {rules.map((r) => {
                const key = `del${r.id}`;
                return (
                  <Fragment key={r.id}>
                    <div role="row" className={r.enabled ? 'pt-row pt-rrow' : 'pt-row pt-rrow pr-dim'}>
                      <span role="cell" className="pr-cell">
                        <span className="pt-strong">{r.description}</span>
                        {r.clients.length ? <span className="pr-sub">{clientNames(r.clients)}</span> : null}
                        {r.note ? <span className="pr-sub">{r.note}</span> : null}
                      </span>
                      <span role="cell" className="pr-cell">
                        {actionsText(r, squads)}
                      </span>
                      <span role="cell" className="pr-cell">
                        <span className={`pr-state ${r.enabled ? 'ink' : 'muted'}`}>{r.enabled ? 'Работает' : 'Выключено'}</span>
                      </span>
                      <span role="cell" className="pr-cell pr-act pt-acts">
                        {editable ? (
                          <>
                            <button type="button" className="b34 hov" onClick={() => setEditing({ rule: r })} disabled={editing !== null}>
                              Изменить
                            </button>
                            <button
                              type="button"
                              className="b34 hov"
                              disabled={busy}
                              onClick={() => void run(() => data.save(r.id, { ...ruleInput(r), enabled: !r.enabled }), () => setNote(r.enabled ? 'Правило выключено' : 'Правило включено'))}
                            >
                              {r.enabled ? 'Выключить' : 'Включить'}
                            </button>
                            <button type="button" className="b34 hov" aria-expanded={asking === key} onClick={() => setAsking(asking === key ? null : key)}>
                              Удалить
                            </button>
                          </>
                        ) : null}
                      </span>
                    </div>
                    {asking === key ? (
                      <div role="row" className="pr-ask-row">
                        <div role="cell" className="pr-ask">
                          <span>
                            <b>Удалить правило?</b> Новые превышения по нему не появятся. Уже наложенные ограничения снимутся в свой срок, история сохранится.
                          </span>
                          <span className="pr-ask-btns">
                            <button type="button" className="b34 on-surface hov rf-bad" disabled={busy} onClick={() => void run(() => data.remove(r.id), () => setNote('Правило удалено'))}>
                              {busy ? 'Удаляем…' : 'Удалить'}
                            </button>
                            <button type="button" className="b34 on-surface hov" disabled={busy} onClick={() => setAsking(null)}>
                              Отменить
                            </button>
                          </span>
                          {askError ? (
                            <span className="err rf-ask-err" role="alert">
                              {askError}
                            </span>
                          ) : null}
                        </div>
                      </div>
                    ) : null}
                  </Fragment>
                );
              })}
            </div>
          ) : null}
        </section>
      )}

      <Skips data={data} skips={skips} />

      {data.off ? null : (
        <section className="card pr-list" aria-labelledby="lm-c-h">
          <div className="pr-top">
            <h2 id="lm-c-h" className="section-title">
              Превысили сейчас
            </h2>
            <span className="muted">{windowNote(data.summary)}</span>
          </div>
          {liftNote ? (
            <p className="pr-note" role="status">
              {liftNote}
            </p>
          ) : null}
          {data.current === null ? <p className="muted pr-pad">Загружаем…</p> : null}
          {data.current !== null && current.length === 0 ? <p className="muted pr-pad">Сейчас никто не превысил порог</p> : null}
          {current.length ? (
            <div role="table" aria-label="Превысили сейчас">
              <div role="row" className="pt-row pt-erow pr-th">
                <span role="columnheader">Клиент</span>
                <span role="columnheader">Сколько скачал</span>
                <span role="columnheader">Что сделано</span>
                <span role="columnheader">Превысил</span>
                <span role="columnheader">
                  <span className="sr-only">Действия</span>
                </span>
              </div>
              {current.map((e) => exceedRow(e, true))}
            </div>
          ) : null}
        </section>
      )}

      {data.off ? null : (
        <section className="card pr-list" aria-labelledby="lm-h-h">
          <div className="pr-top">
            <h2 id="lm-h-h" className="section-title">
              История
            </h2>
          </div>
          {data.history !== null && history.length === 0 ? <p className="muted pr-pad">Превышений ещё не было</p> : null}
          {history.length ? (
            <div role="table" aria-label="История превышений">
              <div role="row" className="pt-row pt-erow pr-th">
                <span role="columnheader">Клиент</span>
                <span role="columnheader">Сколько скачал</span>
                <span role="columnheader">Что сделано</span>
                <span role="columnheader">Превысил</span>
                <span role="columnheader">
                  <span className="sr-only">Действия</span>
                </span>
              </div>
              {history.map((e) => exceedRow(e, false))}
            </div>
          ) : null}
          {data.historyNext !== null ? (
            <div className="pr-pad">
              <button type="button" className="b40 hov" onClick={() => void data.moreHistory()} disabled={data.more}>
                {data.more ? 'Загружаем…' : 'Показать ещё'}
              </button>
            </div>
          ) : null}
        </section>
      )}
      <Quotas data={data} />
    </div>
  );
}

function LimitsPhone({ data }: { data: LimitsData }) {
  const { can } = useSession();
  const [editing, setEditing] = useState<Editing>(null);
  const [asking, setAsking] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  const editable = can('modules');
  const writable = can('clients_write');
  const squads = data.squads ?? [];
  const skips = useSkips(data.off);

  const run = async (work: () => Promise<void>, text: string) => {
    setBusy(true);
    try {
      await work();
      setAsking(null);
      setToast(text);
    } catch (err) {
      setToast(failText(err, 'Не получилось'));
    } finally {
      setBusy(false);
    }
  };

  const remove = (rule: Rule) =>
    run(async () => {
      await data.remove(rule.id);
      setEditing((open) => (open?.rule?.id === rule.id ? null : open));
    }, 'Правило удалено');

  const exceedItem = (e: Exceed, actions: boolean) => {
    const state = exceedState(e);
    const key = `lift${e.id}`;
    return (
      <li key={e.id} className="pt-pitem">
        <Link to={`/admin/clients/${e.client_id}`} className="pt-plink">
          <span className="hp-title">{personName(e.client, e.client_id)}</span>
          <span className="hp-note">{usageText(e)}</span>
          <span className={`hp-note pr-state ${state.tone}`}>{state.text}</span>
          <span className="hp-note muted">{dateTime(e.exceeded_at)}</span>
        </Link>
        {actions && state.active && writable ? (
          asking === key ? (
            <div className="np-ask">
              <p>
                <strong>Снять ограничение сейчас?</strong> Подписка снова заработает.
              </p>
              <div className="np-ask-btns">
                <button type="button" className="np-ok press" disabled={busy} onClick={() => void run(() => data.lift(e.id), 'Ограничение снято')}>
                  {busy ? 'Снимаем…' : 'Снять'}
                </button>
                <button type="button" className="np-cancel press" onClick={() => setAsking(null)}>
                  Отменить
                </button>
              </div>
            </div>
          ) : (
            <button type="button" className="hp-pill pt-pbtn" onClick={() => setAsking(key)}>
              <span>Снять ограничение</span>
            </button>
          )
        ) : null}
      </li>
    );
  };

  const rules = data.rules ?? [];
  const current = data.current ?? [];
  const history = data.history ?? [];

  return (
    <div className="hp pt-phone">
      <PhoneHeader title="Лимиты трафика" back={{ to: '/admin/clients', label: 'Все клиенты' }} />
      <ClientsTabs />
      {data.off ? <Off phone /> : null}
      {data.summary ? <p className="pt-lead">{limitsLead(data.summary)}</p> : null}
      {data.error && !data.off ? (
        <p className="hp-quiet hp-card" role="alert">
          <span className="err">{data.error}</span>
        </p>
      ) : null}
      {editing ? (
        <RuleForm
          phone
          rule={editing.rule}
          data={data}
          skipped={skips.list ?? []}
          onDone={(text) => {
            setEditing(null);
            if (text) {
              setToast(text);
            }
          }}
        />
      ) : editable && !data.off ? (
        <button type="button" className="pr-padd press" onClick={() => setEditing({ rule: null })}>
          Новое правило
        </button>
      ) : null}

      {data.off ? null : (
        <section className="hp-group" aria-labelledby="lm-pr-h">
          <h2 id="lm-pr-h" className="hp-h2">
            Правила
          </h2>
          {data.rules !== null && rules.length === 0 ? <p className="hp-quiet hp-card">Правил пока нет</p> : null}
          {rules.length ? (
            <ul className="hp-card hp-list np-ul" aria-label="Правила">
              {rules.map((r) => (
                <li key={r.id} className={r.enabled ? 'pt-pitem' : 'pt-pitem pr-dim'}>
                  <span className="pt-plink">
                    <span className="hp-title">{r.description}</span>
                    {r.clients.length ? <span className="hp-note">{clientNames(r.clients)}</span> : null}
                    <span className="hp-note muted">{actionsText(r, squads)}</span>
                    {!r.enabled ? <span className="hp-note muted">Выключено</span> : null}
                  </span>
                  {!editable ? null : asking === `del${r.id}` ? (
                    <div className="np-ask">
                      <p>
                        <strong>Удалить правило?</strong> Новые превышения по нему не появятся. Уже наложенные ограничения снимутся в свой срок, история сохранится.
                      </p>
                      <div className="np-ask-btns">
                        <button type="button" className="np-ok press" disabled={busy} onClick={() => void remove(r)}>
                          {busy ? 'Удаляем…' : 'Удалить'}
                        </button>
                        <button type="button" className="np-cancel press" disabled={busy} onClick={() => setAsking(null)}>
                          Отменить
                        </button>
                      </div>
                    </div>
                  ) : (
                    <span className="pt-pbtns">
                      <button type="button" className="hp-pill" onClick={() => setEditing({ rule: r })}>
                        <span>Изменить</span>
                      </button>
                      <button type="button" className="hp-pill" disabled={busy} onClick={() => void run(() => data.save(r.id, { ...ruleInput(r), enabled: !r.enabled }), r.enabled ? 'Правило выключено' : 'Правило включено')}>
                        <span>{r.enabled ? 'Выключить' : 'Включить'}</span>
                      </button>
                      <button type="button" className="hp-pill" disabled={busy} onClick={() => setAsking(`del${r.id}`)}>
                        <span>Удалить</span>
                      </button>
                    </span>
                  )}
                </li>
              ))}
            </ul>
          ) : null}
        </section>
      )}

      <Skips data={data} skips={skips} phone />

      {data.off ? null : (
        <section className="hp-group" aria-labelledby="lm-pc-h">
          <h2 id="lm-pc-h" className="hp-h2">
            Превысили сейчас
          </h2>
          {data.current !== null && current.length === 0 ? <p className="hp-quiet hp-card">Сейчас никто не превысил порог</p> : null}
          {current.length ? (
            <ul className="hp-card hp-list np-ul" aria-label="Превысили сейчас">
              {current.map((e) => exceedItem(e, true))}
            </ul>
          ) : null}
          <p className="hp-quiet">{windowNote(data.summary)}</p>
        </section>
      )}

      {data.off ? null : (
        <section className="hp-group" aria-labelledby="lm-ph-h">
          <h2 id="lm-ph-h" className="hp-h2">
            История
          </h2>
          {data.history !== null && history.length === 0 ? <p className="hp-quiet hp-card">Превышений ещё не было</p> : null}
          {history.length ? (
            <ul className="hp-card hp-list np-ul" aria-label="История превышений">
              {history.map((e) => exceedItem(e, false))}
            </ul>
          ) : null}
          {data.historyNext !== null ? (
            <button type="button" className="pr-padd press" onClick={() => void data.moreHistory()} disabled={data.more}>
              {data.more ? 'Загружаем…' : 'Показать ещё'}
            </button>
          ) : null}
        </section>
      )}

      <Quotas data={data} phone />

      {toast ? (
        <div className="np-toast-wrap" role="status">
          <p className="np-toast">{toast}</p>
        </div>
      ) : null}
    </div>
  );
}
