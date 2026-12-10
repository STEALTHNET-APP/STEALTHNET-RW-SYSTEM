import { Fragment, useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { usePhone } from '../../lib/media';
import { Avatar } from '../Avatar';
import { personName } from '../home/model';
import { PhoneHeader } from '../phone';
import { NoAccess } from '../promo/Promo';
import { contactLine } from '../referral/model';
import { useSession } from '../session';
import { Switch } from '../ui';
import { ClientsTabs } from './ClientsTabs';
import { failText, isOff } from './model';
import { PROTECT_CLOSED, seesProtect } from './sections';
import {
  ADDRESSES_SHOWN,
  addressText,
  emptyText,
  hiddenText,
  lastText,
  measuresBody,
  measuresLead,
  nodesLead,
  nodesText,
  OLD_REMNAWAVE,
  overText,
  pausedText,
  PLUGIN_DOCS,
  pollTrouble,
  previewText,
  reportsText,
  restrictText,
  shownAddresses,
  spans,
  spanText,
  thresholdOf,
  thresholdProblem,
  TORRENTS,
  TORRENTS_LEAD,
  troubleText,
  turnOffText,
  turnOnText,
  unblockAsk,
  unblockedText,
  warnText,
  type MeasureKind,
  type PluginNode,
  type PluginNodes,
  type TorrentAddress,
  type TorrentClient,
  type TorrentPage,
  type TorrentSummary,
} from './torrentsModel';
import '../form.css';
import '../promo/promo.css';
import '../referral/referral.css';
import '../home/phone.css';
import './protect.css';

const PAGE = 50;
const PAGE_MAX = 200;

function useTorrents() {
  const [summary, setSummary] = useState<TorrentSummary | null>(null);
  const [off, setOff] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [span, setSpan] = useState(7);
  const [list, setList] = useState<TorrentPage | null>(null);
  const [more, setMore] = useState(false);
  const [nodes, setNodes] = useState<PluginNodes | null>(null);
  const [nodesError, setNodesError] = useState<string | null>(null);
  const turn = useRef(0);

  const loadList = useCallback(async (days: number, limit: number) => {
    const mine = ++turn.current;
    try {
      const page = await api<TorrentPage>(`${TORRENTS}/clients?days=${days}&limit=${limit}`);
      if (mine === turn.current) {
        setList(page);
        setError(null);
      }
    } catch (err) {
      if (mine === turn.current) {
        setOff(isOff(err));
        setError(failText(err, 'Список не загрузился'));
      }
    }
  }, []);

  const loadSummary = useCallback(async () => {
    try {
      setSummary(await api<TorrentSummary>(`${TORRENTS}/summary`));
    } catch (err) {
      setOff(isOff(err));
      setError(failText(err, 'Сводка не загрузилась'));
    }
  }, []);

  const loadNodes = useCallback(async () => {
    setNodesError(null);
    try {
      setNodes(await api<PluginNodes>(`${TORRENTS}/nodes`));
    } catch (err) {
      setNodesError(failText(err, 'Ноды не загрузились'));
    }
  }, []);

  useEffect(() => {
    void loadList(span, PAGE);
  }, [loadList, span]);

  useEffect(() => {
    void loadSummary();
    void loadNodes();
  }, [loadSummary, loadNodes]);

  const refresh = async () => {
    await Promise.all([loadSummary(), loadList(span, Math.min(PAGE_MAX, Math.max(PAGE, list?.items.length ?? 0)))]);
  };

  const showMore = async () => {
    if (!list || list.next === null) {
      return;
    }
    const mine = turn.current;
    setMore(true);
    try {
      const page = await api<TorrentPage>(`${TORRENTS}/clients?days=${span}&limit=${PAGE}&offset=${list.next}`);
      if (mine === turn.current) {
        const known = new Set(list.items.map((item) => item.client_id));
        setList({ ...page, items: [...list.items, ...page.items.filter((item) => !known.has(item.client_id))] });
      }
    } catch (err) {
      setError(failText(err, 'Список не загрузился'));
    } finally {
      setMore(false);
    }
  };

  const unblock = async (id: number) => {
    const done = await api<{ unblocked: number }>(`${TORRENTS}/clients/${id}/unblock`, { method: 'POST', body: {} });
    await refresh();
    return unblockedText(done.unblocked);
  };

  const lift = async (measure: number) => {
    await api(`${TORRENTS}/measures/${measure}/lift`, { method: 'POST', body: {} });
    await refresh();
    return 'Подписка снова включена';
  };

  const measures = async (change: Parameters<typeof measuresBody>[1]) => {
    if (!summary) {
      return;
    }
    setSummary(await api<TorrentSummary>(`${TORRENTS}/measures`, { method: 'PUT', body: measuresBody(summary.measures, change) }));
  };

  const alert = async (on: boolean) => {
    const state = await api<TorrentSummary['alert']>(`${TORRENTS}/alert`, { method: 'PUT', body: { on } });
    setSummary((now) => (now ? { ...now, alert: state } : now));
  };

  return { summary, off, error, span, setSpan, list, more, showMore, nodes, nodesError, loadNodes, unblock, lift, measures, alert };
}

type Data = ReturnType<typeof useTorrents>;

export function Torrents() {
  const { can } = useSession();
  return seesProtect(can) ? <TorrentsPage /> : <NoAccess title="Торренты" text={PROTECT_CLOSED} />;
}

function TorrentsPage() {
  const phone = usePhone();
  const data = useTorrents();
  return phone ? <TorrentsPhone data={data} /> : <TorrentsDesk data={data} />;
}

function useWork() {
  const [asking, setAsking] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ask = (key: string | null) => {
    setError(null);
    setAsking((now) => (now === key ? null : key));
  };
  const run = async (work: () => Promise<unknown>, done?: (result: unknown) => void) => {
    setBusy(true);
    setError(null);
    try {
      const result = await work();
      setAsking(null);
      done?.(result);
    } catch (err) {
      setError(failText(err, 'Не получилось'));
    } finally {
      setBusy(false);
    }
  };
  return { asking, ask, busy, error, run };
}

type Work = ReturnType<typeof useWork>;

function Ask({ work, title, children, action, busyText, onYes, phone, bad }: { work: Work; title: string; children?: ReactNode; action: string; busyText: string; onYes: () => void; phone?: boolean; bad?: boolean }) {
  const failed = work.error ? (
    <span className="err rf-ask-err" role="alert">
      {work.error}
    </span>
  ) : null;
  if (phone) {
    return (
      <div className="np-ask pt-ask">
        <p>
          <strong>{title}</strong> {children}
        </p>
        {failed}
        <div className="np-ask-btns">
          <button type="button" className="np-ok press" disabled={work.busy} onClick={onYes}>
            {work.busy ? busyText : action}
          </button>
          <button type="button" className="np-cancel press" disabled={work.busy} onClick={() => work.ask(null)}>
            Отменить
          </button>
        </div>
      </div>
    );
  }
  return (
    <div className="pr-ask">
      <span>
        <b>{title}</b> {children}
      </span>
      <span className="pr-ask-btns">
        <button type="button" className={bad ? 'b34 on-surface hov rf-bad' : 'b34 on-surface hov'} disabled={work.busy} onClick={onYes}>
          {work.busy ? busyText : action}
        </button>
        <button type="button" className="b34 on-surface hov" disabled={work.busy} onClick={() => work.ask(null)}>
          Отменить
        </button>
      </span>
      {failed}
    </div>
  );
}

function Who({ item }: { item: TorrentClient }) {
  const name = personName(item.client, item.client_id);
  const line = contactLine(item.client);
  const contact = line === name ? null : line;
  return (
    <Link to={`/admin/clients/${item.client_id}`} className="rf-who">
      <Avatar id={item.client_id} name={name} className="rf-ava" />
      <span className="pr-cell">
        <span className="rf-name">{name}</span>
        {contact ? <span className="pr-sub">{contact}</span> : null}
      </span>
    </Link>
  );
}

function Addresses({ list }: { list: TorrentAddress[] }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      {shownAddresses(list, open).map((address) => (
        <span key={address.address} className="pt-addr-row">
          <span className="pt-addr">{address.address}</span>
          <span className={address.state === 'blocked' ? 'pr-sub pt-warn' : 'pr-sub'}>{addressText(address)}</span>
        </span>
      ))}
      {list.length > ADDRESSES_SHOWN ? (
        <button type="button" className="pt-more" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? 'Свернуть' : hiddenText(list)}
        </button>
      ) : null}
    </>
  );
}

function Off({ phone }: { phone?: boolean }) {
  const text = (
    <>
      <span className="muted">Модуль «Торренты» выключен. </span>
      <Link to="/admin/modules/torrents" className="pr-inline-link">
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

function Steps({ node, steps }: { node: PluginNode; steps: string[] }) {
  return (
    <div className="pt-help" id={`tr-help-${node.uuid}`}>
      <ol>
        {steps.map((step) => (
          <li key={step}>{step}</li>
        ))}
      </ol>
      <a href={PLUGIN_DOCS} target="_blank" rel="noreferrer" className="pr-inline-link">
        Документация Remnawave
      </a>
    </div>
  );
}

function NodeRows({ nodes, phone }: { nodes: PluginNode[]; phone?: boolean }) {
  const [open, setOpen] = useState<string | null>(null);
  const bad = nodes.filter((node) => node.trouble);
  const fine = nodes.filter((node) => !node.trouble);
  const rows = bad.map((node) => {
    const text = troubleText(node);
    if (!text) {
      return null;
    }
    const shown = open === node.uuid;
    const steps = text.steps;
    const toggle = steps ? (
      <button
        type="button"
        className={phone ? 'hp-pill pt-pbtn' : 'b34 hov'}
        aria-expanded={shown}
        aria-controls={`tr-help-${node.uuid}`}
        aria-label={`Что сделать: ${node.name}`}
        onClick={() => setOpen(shown ? null : node.uuid)}
      >
        {phone ? <span>{shown ? 'Скрыть' : 'Что сделать'}</span> : shown ? 'Скрыть' : 'Что сделать'}
      </button>
    ) : null;
    const help = shown && steps ? <Steps node={node} steps={steps} /> : null;
    return phone ? (
      <li key={node.uuid} className="pt-pitem">
        <span className="pt-plink">
          <span className="hp-title">{node.name}</span>
          <span className="hp-note pt-warn">{text.title}</span>
          <span className="hp-note muted">{text.note}</span>
        </span>
        {toggle}
        {help}
      </li>
    ) : (
      <Fragment key={node.uuid}>
        <div className="pt-row pt-nrow">
          <span className="pt-strong">{node.name}</span>
          <span className="pr-cell">
            <span className="pt-warn">{text.title}</span>
            <span className="pr-sub">{text.note}</span>
          </span>
          <span className="pr-cell pr-act">{toggle}</span>
        </div>
        {help}
      </Fragment>
    );
  });
  const working = fine.length ? `Работает: ${fine.map((node) => node.name).join(', ')}` : null;
  if (phone) {
    return (
      <ul className="hp-card hp-list np-ul" aria-label="Ноды">
        {rows}
        {working ? <li className="pt-pitem hp-note muted">{working}</li> : null}
      </ul>
    );
  }
  return (
    <>
      {rows}
      {working ? <p className="pt-row pt-fine">{working}</p> : null}
    </>
  );
}

function Nodes({ data, phone }: { data: Data; phone?: boolean }) {
  const { nodes, nodesError, loadNodes } = data;
  const trouble = nodesError ? (
    <>
      <span className="err">{nodesError}</span>{' '}
      <button type="button" className={phone ? 'hp-pill pt-pbtn' : 'b34 hov'} onClick={() => void loadNodes()}>
        {phone ? <span>Повторить</span> : 'Повторить'}
      </button>
    </>
  ) : null;
  const lead = nodes?.supported ? nodesLead(nodes.nodes) : null;
  if (phone) {
    return (
      <section className="hp-group" aria-labelledby="tr-pn-h">
        <h2 id="tr-pn-h" className="hp-h2">
          Ноды
        </h2>
        {lead ? <p className="pt-plead">{lead}</p> : null}
        {trouble ? <p className="hp-quiet hp-card">{trouble}</p> : null}
        {!nodes && !trouble ? <p className="hp-quiet hp-card">Спрашиваем у Remnawave…</p> : null}
        {nodes && !nodes.supported ? <p className="hp-quiet hp-card">{OLD_REMNAWAVE}</p> : null}
        {nodes?.supported && nodes.nodes.length ? <NodeRows nodes={nodes.nodes} phone /> : null}
      </section>
    );
  }
  return (
    <section className="card pr-list" aria-labelledby="tr-n-h">
      <div className="pr-top">
        <div className="pr-cell">
          <h2 id="tr-n-h" className="section-title">
            Ноды
          </h2>
          {lead ? <span className="muted">{lead}</span> : null}
        </div>
      </div>
      {trouble ? <p className="pr-pad pt-trouble">{trouble}</p> : null}
      {!nodes && !trouble ? <p className="muted pr-pad">Спрашиваем у Remnawave…</p> : null}
      {nodes && !nodes.supported ? <p className="pr-pad">{OLD_REMNAWAVE}</p> : null}
      {nodes?.supported && nodes.nodes.length ? <NodeRows nodes={nodes.nodes} /> : null}
    </section>
  );
}

function MeasureForm({ kind, summary, data, onDone }: { kind: MeasureKind; summary: TorrentSummary; data: Data; onDone: () => void }) {
  const rule = summary.measures[kind];
  const [reports, setReports] = useState(String(rule.reports));
  const [days, setDays] = useState(String(rule.days));
  const [hours, setHours] = useState(String(summary.measures.restrict.hours));
  const [found, setFound] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const value = { reports: thresholdOf(reports), days: thresholdOf(days), hours: thresholdOf(hours) };
  const problem = thresholdProblem(kind, value, summary.days);
  const wanted = problem ? null : `reports=${value.reports}&days=${value.days}`;

  useEffect(() => {
    if (!wanted) {
      setFound(null);
      return;
    }
    let alive = true;
    const timer = window.setTimeout(() => {
      api<{ clients: number }>(`${TORRENTS}/preview?${wanted}`)
        .then((view) => alive && setFound(view.clients))
        .catch(() => alive && setFound(null));
    }, 250);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [wanted]);

  const save = async () => {
    if (problem || value.reports === null || value.days === null) {
      setError(problem);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const shared = { reports: value.reports, days: value.days };
      await data.measures(kind === 'warn' ? { warn: shared } : { restrict: { ...shared, hours: value.hours ?? summary.measures.restrict.hours } });
      onDone();
    } catch (err) {
      setError(failText(err, 'Не сохранилось'));
      setBusy(false);
    }
  };

  return (
    <form
      className="pt-set-form"
      aria-label={kind === 'warn' ? 'Когда сообщать клиенту' : 'Когда выключать подписку'}
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <div className="pt-set-fields">
        <label className="pf-field">
          <span className="pf-label">Отчётов</span>
          <input className="field num" inputMode="numeric" value={reports} onChange={(event) => setReports(event.target.value)} maxLength={4} disabled={busy} />
        </label>
        <label className="pf-field">
          <span className="pf-label">За сколько дней</span>
          <input className="field num" inputMode="numeric" value={days} onChange={(event) => setDays(event.target.value)} maxLength={2} disabled={busy} />
        </label>
        {kind === 'restrict' ? (
          <label className="pf-field">
            <span className="pf-label">Выключить на, часов</span>
            <input className="field num" inputMode="numeric" value={hours} onChange={(event) => setHours(event.target.value)} maxLength={3} disabled={busy} />
          </label>
        ) : null}
      </div>
      <p className="cap" role="status">
        {found === null ? ' ' : previewText(kind, found)}
      </p>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="pf-actions">
        <button type="submit" className="btn-main btn" disabled={busy}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line hov" onClick={onDone} disabled={busy}>
          Отменить
        </button>
      </div>
    </form>
  );
}

function MeasureRow({ kind, summary, data, phone }: { kind: MeasureKind; summary: TorrentSummary; data: Data; phone?: boolean }) {
  const work = useWork();
  const [editing, setEditing] = useState(false);
  const rule = summary.measures[kind];
  const title = kind === 'warn' ? 'Сообщить клиенту' : 'Выключить подписку';
  const note = kind === 'warn' ? warnText(summary) : restrictText(summary);
  const id = `tr-set-${kind}`;
  const set = (on: boolean) => void work.run(() => data.measures(kind === 'warn' ? { warn: { on } } : { restrict: { on } }));
  const toggle = () => {
    setEditing(false);
    if (!rule.on) {
      work.ask('on');
    } else if (kind === 'restrict' && summary.restricted > 0) {
      work.ask('off');
    } else {
      set(false);
    }
  };
  return (
    <div className="pt-set-block">
      <div className="pt-set">
        <div className="pt-set-text">
          <b>{title}</b>
          <span id={id} className="cap">
            {note}
          </span>
        </div>
        <button
          type="button"
          className={phone ? 'hp-pill' : 'b34 hov'}
          aria-expanded={editing}
          aria-label={`Настроить: ${title}`}
          onClick={() => {
            work.ask(null);
            setEditing(!editing);
          }}
        >
          {phone ? <span>Настроить</span> : 'Настроить'}
        </button>
        <Switch on={rule.on} onToggle={toggle} label={title} describedBy={id} disabled={work.busy} />
      </div>
      {work.error && work.asking === null ? (
        <p className="err pt-set-err" role="alert">
          {work.error}
        </p>
      ) : null}
      {work.asking === 'on' ? (
        <div className="pt-set-ask">
          <Ask work={work} title={kind === 'warn' ? 'Писать клиентам о торрентах?' : 'Выключать подписки за торренты?'} action="Включить" busyText="Включаем…" onYes={() => set(true)} phone={phone}>
            {turnOnText(kind, summary)}
          </Ask>
        </div>
      ) : null}
      {work.asking === 'off' ? (
        <div className="pt-set-ask">
          <Ask work={work} title="Больше не выключать подписки?" action="Выключить меру" busyText="Выключаем…" onYes={() => set(false)} phone={phone}>
            {turnOffText(summary)}
          </Ask>
        </div>
      ) : null}
      {editing ? <MeasureForm kind={kind} summary={summary} data={data} onDone={() => setEditing(false)} /> : null}
    </div>
  );
}

function AlertRow({ summary, data }: { summary: TorrentSummary; data: Data }) {
  const { can } = useSession();
  const work = useWork();
  const editable = can('settings');
  return (
    <div className="pt-set-block">
      <div className="pt-set">
        <div className="pt-set-text">
          <b>Написать администраторам</b>
          <span id="tr-set-alert" className="cap">
            В группу уведомлений, без адреса клиента
          </span>
          {summary.alert.ready ? null : (
            <span className="cap">
              Группа ещё не подключена{editable ? ': ' : ''}
              {editable ? (
                <Link to="/admin/settings/alerts" className="pr-inline-link">
                  подключить
                </Link>
              ) : null}
            </span>
          )}
        </div>
        <Switch
          on={summary.alert.on}
          onToggle={() => void work.run(() => data.alert(!summary.alert.on))}
          label="Написать администраторам"
          describedBy="tr-set-alert"
          disabled={!editable || work.busy}
        />
      </div>
      {work.error ? (
        <p className="err pt-set-err" role="alert">
          {work.error}
        </p>
      ) : null}
    </div>
  );
}

function MeasureRows({ summary, data, phone }: { summary: TorrentSummary; data: Data; phone?: boolean }) {
  return (
    <>
      <MeasureRow kind="warn" summary={summary} data={data} phone={phone} />
      <MeasureRow kind="restrict" summary={summary} data={data} phone={phone} />
      <AlertRow summary={summary} data={data} />
    </>
  );
}

function Keep({ summary }: { summary: TorrentSummary }) {
  return (
    <>
      Панель хранит отчёты с адресами {spanText(summary.days).toLowerCase()} и удаляет старые. Срок и список «Не трогать» — в{' '}
      <Link to="/admin/modules/torrents" className="pr-inline-link">
        настройках модуля
      </Link>
      .
    </>
  );
}

function Segs({ data }: { data: Data }) {
  const days = data.list?.days ?? data.span;
  const all = spans(data.summary?.days ?? 14);
  if (all.length < 2) {
    return null;
  }
  return (
    <div role="group" aria-label="За сколько дней" className="segs">
      {all.map((item) => (
        <button key={item} type="button" aria-pressed={days === item} onClick={() => data.setSpan(item)}>
          {spanText(item)}
        </button>
      ))}
    </div>
  );
}

function TorrentsDesk({ data }: { data: Data }) {
  const { can } = useSession();
  const work = useWork();
  const [note, setNote] = useState<string | null>(null);
  const writable = can('clients_write');
  const { list, summary } = data;
  const items = list?.items ?? [];
  const days = list?.days ?? data.span;
  const poll = pollTrouble(summary);

  const row = (item: TorrentClient) => {
    const free = `free${item.client_id}`;
    const back = `back${item.client_id}`;
    const paused = item.paused;
    return (
      <Fragment key={item.client_id}>
        <div role="row" className="pt-row pt-trow">
          <span role="cell" className="pr-cell">
            <Who item={item} />
          </span>
          <span role="cell" className="pr-cell">
            <span className="pt-strong">{reportsText(item.reports)}</span>
            {item.last_at ? <span className="pr-sub">{lastText(item.last_at)}</span> : null}
            {paused ? <span className="pr-sub pt-warn">{pausedText(paused)}</span> : null}
          </span>
          <span role="cell" className="pr-cell" title={item.nodes.map((node) => node.name).join(', ')}>
            {nodesText(item.nodes)}
          </span>
          <span role="cell" className="pr-cell">
            <Addresses list={item.addresses} />
          </span>
          <span role="cell" className="pr-cell pr-act">
            {writable && item.blocked ? (
              <button type="button" className="b34 hov" aria-expanded={work.asking === free} onClick={() => work.ask(free)}>
                Снять блокировку
              </button>
            ) : null}
            {writable && paused ? (
              <button type="button" className="b34 hov" aria-expanded={work.asking === back} onClick={() => work.ask(back)}>
                Включить подписку
              </button>
            ) : null}
          </span>
        </div>
        {work.asking === free ? (
          <div role="row" className="pr-ask-row">
            <div role="cell">
              <Ask work={work} title={unblockAsk(item)} action="Снять" busyText="Снимаем…" onYes={() => void work.run(() => data.unblock(item.client_id), (text) => setNote(String(text)))}>
                Если торренты продолжатся, плагин заблокирует адрес снова.
              </Ask>
            </div>
          </div>
        ) : null}
        {work.asking === back && paused ? (
          <div role="row" className="pr-ask-row">
            <div role="cell">
              <Ask work={work} title="Включить подписку сейчас?" action="Включить" busyText="Включаем…" onYes={() => void work.run(() => data.lift(paused.id), (text) => setNote(String(text)))}>
                {personName(item.client, item.client_id)} снова сможет подключиться. Отчёты, за которые подписку выключили, второй раз не считаются.
              </Ask>
            </div>
          </div>
        ) : null}
      </Fragment>
    );
  };

  return (
    <div className="pr-page">
      <div className="pr-head">
        <h1 className="page-title tight">Торренты</h1>
      </div>
      <ClientsTabs />
      {data.off ? <Off /> : <p className="rf-lead">{TORRENTS_LEAD}</p>}
      {data.error && !data.off ? (
        <p className="rf-lead" role="alert">
          <span className="err rf-err">{data.error}</span>
        </p>
      ) : null}

      {data.off ? null : (
        <section className="card pr-list" aria-labelledby="tr-c-h">
          <div className="pr-top">
            <h2 id="tr-c-h" className="section-title">
              Кто качает торренты
            </h2>
            <Segs data={data} />
          </div>
          {poll ? <p className="pr-note">{poll}</p> : null}
          {note ? (
            <p className="pr-note" role="status">
              {note}
            </p>
          ) : null}
          {list === null && !data.error ? <p className="muted pr-pad">Загружаем отчёты…</p> : null}
          {list !== null && items.length === 0 ? <p className="muted pr-pad">{emptyText(summary, days)}</p> : null}
          {items.length ? (
            <div role="table" aria-label="Кто качает торренты">
              <div role="row" className="pt-row pt-trow pr-th">
                <span role="columnheader">Клиент</span>
                <span role="columnheader">Отчёты {overText(days)}</span>
                <span role="columnheader">Ноды</span>
                <span role="columnheader">Адрес</span>
                <span role="columnheader">
                  <span className="sr-only">Действия</span>
                </span>
              </div>
              {items.map(row)}
            </div>
          ) : null}
          {list && list.next !== null ? (
            <div className="pr-pad">
              <button type="button" className="b40 hov" onClick={() => void data.showMore()} disabled={data.more}>
                {data.more ? 'Загружаем…' : 'Показать ещё'}
              </button>
            </div>
          ) : null}
        </section>
      )}

      {data.off ? null : <Nodes data={data} />}

      {data.off || !summary ? null : (
        <section className="card pr-list" aria-labelledby="tr-m-h">
          <div className="pr-top">
            <div className="pr-cell">
              <h2 id="tr-m-h" className="section-title">
                Что делать с торрентами
              </h2>
              <span className="muted">{measuresLead(summary)}</span>
            </div>
          </div>
          <MeasureRows summary={summary} data={data} />
        </section>
      )}
      {data.off || !summary ? null : (
        <p className="rf-lead muted">
          <Keep summary={summary} />
        </p>
      )}
    </div>
  );
}

function TorrentsPhone({ data }: { data: Data }) {
  const { can } = useSession();
  const work = useWork();
  const [toast, setToast] = useState<string | null>(null);
  const writable = can('clients_write');
  const { list, summary } = data;
  const items = list?.items ?? [];
  const days = list?.days ?? data.span;
  const poll = pollTrouble(summary);

  useEffect(() => {
    if (!toast) {
      return undefined;
    }
    const timer = window.setTimeout(() => setToast(null), 4000);
    return () => window.clearTimeout(timer);
  }, [toast]);

  const entry = (item: TorrentClient) => {
    const free = `free${item.client_id}`;
    const back = `back${item.client_id}`;
    const paused = item.paused;
    return (
      <li key={item.client_id} className="pt-pitem">
        <Link to={`/admin/clients/${item.client_id}`} className="pt-plink">
          <span className="hp-title">{personName(item.client, item.client_id)}</span>
          <span className="hp-note">{[`${reportsText(item.reports)} ${overText(days)}`, lastText(item.last_at)].filter(Boolean).join(', ')}</span>
          {item.nodes.length ? <span className="hp-note muted">{nodesText(item.nodes)}</span> : null}
          {paused ? <span className="hp-note pt-warn">{pausedText(paused)}</span> : null}
        </Link>
        {item.addresses.length ? (
          <span className="pt-plink">
            <Addresses list={item.addresses} />
          </span>
        ) : null}
        {work.asking === free ? (
          <Ask phone work={work} title={unblockAsk(item)} action="Снять" busyText="Снимаем…" onYes={() => void work.run(() => data.unblock(item.client_id), (text) => setToast(String(text)))}>
            Если торренты продолжатся, плагин заблокирует адрес снова.
          </Ask>
        ) : null}
        {work.asking === back && paused ? (
          <Ask phone work={work} title="Включить подписку сейчас?" action="Включить" busyText="Включаем…" onYes={() => void work.run(() => data.lift(paused.id), (text) => setToast(String(text)))}>
            Клиент снова сможет подключиться.
          </Ask>
        ) : null}
        {writable && (item.blocked || paused) && work.asking !== free && work.asking !== back ? (
          <span className="pt-pbtns">
            {item.blocked ? (
              <button type="button" className="hp-pill" onClick={() => work.ask(free)}>
                <span>Снять блокировку</span>
              </button>
            ) : null}
            {paused ? (
              <button type="button" className="hp-pill" onClick={() => work.ask(back)}>
                <span>Включить подписку</span>
              </button>
            ) : null}
          </span>
        ) : null}
      </li>
    );
  };

  return (
    <div className="hp pt-phone">
      <PhoneHeader title="Торренты" back={{ to: '/admin/clients', label: 'Все клиенты' }} />
      <ClientsTabs />
      {data.off ? <Off phone /> : <p className="pt-lead">{TORRENTS_LEAD}</p>}
      {data.error && !data.off ? (
        <p className="hp-quiet hp-card" role="alert">
          <span className="err">{data.error}</span>
        </p>
      ) : null}

      {data.off ? null : (
        <section className="hp-group" aria-labelledby="tr-pc-h">
          <h2 id="tr-pc-h" className="hp-h2">
            Кто качает торренты
          </h2>
          <Segs data={data} />
          {poll ? <p className="hp-quiet hp-card">{poll}</p> : null}
          {list === null && !data.error ? <p className="hp-quiet hp-card">Загружаем отчёты…</p> : null}
          {list !== null && items.length === 0 ? <p className="hp-quiet hp-card">{emptyText(summary, days)}</p> : null}
          {items.length ? (
            <ul className="hp-card hp-list np-ul" aria-label="Кто качает торренты">
              {items.map(entry)}
            </ul>
          ) : null}
          {list && list.next !== null ? (
            <button type="button" className="pr-padd press" onClick={() => void data.showMore()} disabled={data.more}>
              {data.more ? 'Загружаем…' : 'Показать ещё'}
            </button>
          ) : null}
        </section>
      )}

      {data.off ? null : <Nodes data={data} phone />}

      {data.off || !summary ? null : (
        <section className="hp-group" aria-labelledby="tr-pm-h">
          <h2 id="tr-pm-h" className="hp-h2">
            Что делать с торрентами
          </h2>
          <p className="pt-plead">{measuresLead(summary)}</p>
          <div className="hp-card hp-list">
            <MeasureRows summary={summary} data={data} phone />
          </div>
          <p className="pt-plead">
            <Keep summary={summary} />
          </p>
        </section>
      )}

      {toast ? (
        <div className="np-toast-wrap">
          <p className="np-toast" role="status">
            {toast}
          </p>
        </div>
      ) : null}
    </div>
  );
}
