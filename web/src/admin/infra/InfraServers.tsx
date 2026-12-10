import { Fragment, useCallback, useEffect, useState, type FormEvent } from 'react';
import { Link, useSearchParams } from 'react-router';
import { api } from '../../lib/api';
import { Flag } from '../../lib/Flag';
import { count, groupDigits, timeHM } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { useSession } from '../session';
import { failText } from './hosts';
import { InfraHead } from './InfraHead';
import { portsFrom } from './quality';
import { DayCharts, Spark } from './ServerCharts';
import {
  daysText,
  gigabytes,
  installText,
  limitFields,
  limitsFrom,
  ordered,
  percent,
  placeOf,
  REMOVE_COMMAND,
  share,
  signsText,
  speed,
  speedPair,
  stateOf,
  summaryText,
  updateCommand,
  type DaySeries,
  type Install,
  type Limits,
  type NodeChoice,
  type ServersStatus,
  type ServerView,
  type Tone,
} from './servers';
import { ServersOff, useNodes } from './serversShared';
import '../form.css';
import '../analytics/analytics.css';
import './infra.css';
import './servers.css';

const BASE = '/api/admin/m/servers';
const NAME_MAX = 40;

const TONES: Record<Tone, string> = { ok: 'var(--ink-2)', bad: 'var(--bad)', warn: 'var(--ink-2)', muted: 'var(--muted)' };

export function InfraServers() {
  const { me } = useSession();
  return (me.modules ?? []).includes('servers') ? <ServersPage /> : <ServersOff current="servers" />;
}

function ServersPage() {
  const [params] = useSearchParams();
  const nodes = useNodes();
  const [data, setData] = useState<ServersStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState<number | null>(() => Number(params.get('server')) || null);
  const [adding, setAdding] = useState(params.has('add'));

  const load = useCallback(async () => {
    try {
      setData(await api<ServersStatus>(`${BASE}/status`));
      setError(null);
    } catch (err) {
      setError(failText(err, 'Серверы не загрузились'));
    }
  }, []);

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => void load(), 20_000);
    return () => window.clearInterval(timer);
  }, [load]);

  const servers = data ? ordered(data.servers) : [];
  const alarms = servers.filter((s) => s.state === 'lost' || s.troubles.some((t) => t.kind === 'attack'));
  const country = (server: ServerView) => nodes.find((n) => n.uuid === server.node)?.country ?? null;

  return (
    <div className="inf">
      <InfraHead
        current="servers"
        action={
          <button type="button" className={adding ? 'btn-line hov' : 'btn-main btn'} aria-expanded={adding} aria-controls="add-server" onClick={() => setAdding(!adding)} disabled={!data}>
            Добавить сервер
          </button>
        }
      />
      {adding && data ? <AddServer status={data} nodes={nodes} onClose={() => setAdding(false)} onAdded={() => void load()} /> : null}
      <div className="inf-col" style={{ gap: 6 }}>
        <p className="inf-summary" aria-live="polite">
          {error && !data ? error : summaryText(data)}
        </p>
        {alarms.map((server) => (
          <p key={server.id} className="sv-alarm">
            <strong>{server.state === 'lost' ? `${server.name} не на связи` : `${server.name} под атакой`}</strong>
            {alarmSince(server)}
          </p>
        ))}
        {error && data ? (
          <p className="err" role="alert">
            {error}
          </p>
        ) : null}
      </div>
      {data ? (
        <section className="inf-card" aria-label="Список серверов">
          <div className="inf-scroll">
            <div role="table" aria-label="Серверы" className="sv-table">
              <div role="row" className="inf-row sv-row head">
                <span role="columnheader">Сервер</span>
                <span role="columnheader">Состояние</span>
                <span role="columnheader">Процессор</span>
                <span role="columnheader">Память</span>
                <span role="columnheader">Диск</span>
                <span role="columnheader">Сеть</span>
                <span role="columnheader">Трафик за сутки</span>
              </div>
              {servers.length === 0 ? <div className="inf-empty">Добавьте первый сервер: панель покажет команду, которую нужно один раз выполнить на нём</div> : null}
              {servers.map((server) => (
                <Fragment key={server.id}>
                  <Row server={server} status={data} country={country(server)} open={open === server.id} onOpen={() => setOpen(open === server.id ? null : server.id)} />
                  {open === server.id ? (
                    <Details
                      server={server}
                      status={data}
                      nodes={nodes}
                      country={country(server)}
                      onChanged={(next) => {
                        setData(next);
                        if (!next.servers.some((s) => s.id === server.id)) {
                          setOpen(null);
                        }
                      }}
                      onReload={() => void load()}
                    />
                  ) : null}
                </Fragment>
              ))}
            </div>
          </div>
        </section>
      ) : null}
    </div>
  );
}

function alarmSince(server: ServerView): string {
  const since = server.state === 'lost' ? server.lost_since : (server.troubles.find((t) => t.kind === 'attack')?.since ?? null);
  return since ? ` с ${timeHM(since)}` : '';
}

type RowProps = { server: ServerView; status: ServersStatus; country: string | null; open: boolean; onOpen: () => void };

function Row({ server, status, country, open, onOpen }: RowProps) {
  const st = stateOf(server, Date.parse(status.now));
  const last = server.state === 'ok' ? server.last : null;
  const limits = { ...status.limits, ...server.limits };
  const memory = last ? share(last.mem_used, last.mem_total) : null;
  const disk = last ? share(last.disk_used, last.disk_total) : null;
  const hot = (value: number | null, limit: number) => (value !== null && limit > 0 && value >= limit ? 'sv-hot' : undefined);
  return (
    <div role="row" className={`inf-row sv-row${open ? ' open' : ''}${last ? '' : ' quiet'}`}>
      <span role="cell" className="inf-col sv-name">
        <button type="button" className="inf-rowbtn" aria-expanded={open} aria-controls={`server-${server.id}`} onClick={onOpen}>
          {country ? <Flag code={country} /> : null}
          {server.name}
        </button>
        <span className="inf-sub">
          {placeOf(server)}
          {server.muted ? ' · без уведомлений' : ''}
        </span>
      </span>
      <span role="cell" className="inf-col sv-state">
        <span style={{ color: TONES[st.tone], fontWeight: st.tone === 'bad' ? 600 : 500 }}>
          <span className={`st-dot ${st.tone}`} aria-hidden="true" />
          {st.text}
        </span>
        {st.note ? <span className={st.tone === 'warn' ? 'inf-sub sv-hot' : 'inf-sub'}>{st.note}</span> : null}
      </span>
      <span role="cell" className="num inf-col sv-cell" data-label="Процессор">
        <span className={hot(last?.cpu ?? null, limits.cpu)}>{last?.cpu != null ? percent(last.cpu) : '—'}</span>
        {last?.steal != null && last.steal >= 3 ? <span className={`inf-sub ${hot(last.steal, limits.steal) ?? ''}`}>steal {percent(last.steal)}</span> : null}
      </span>
      <span role="cell" className="num inf-col sv-cell" data-label="Память">
        <span className={hot(memory, limits.memory)}>{memory !== null ? percent(memory) : '—'}</span>
        {last?.mem_total ? <span className="inf-sub">{gigabytes(last.mem_used ?? 0, last.mem_total)}</span> : null}
      </span>
      <span role="cell" className="num inf-col sv-cell" data-label="Диск">
        <span className={hot(disk, limits.disk)}>{disk !== null ? percent(disk) : '—'}</span>
        {last?.disk_total ? <span className="inf-sub">{gigabytes(last.disk_used ?? 0, last.disk_total)}</span> : null}
      </span>
      <span role="cell" className="num inf-col sv-cell" data-label="Сеть">
        <span>{last?.rx != null && last.tx != null ? speedPair(last.rx, last.tx) : '—'}</span>
        {last?.rx_peak != null ? <span className="inf-sub">пик {speed(Math.max(last.rx_peak, last.tx_peak ?? 0))}</span> : null}
      </span>
      <span role="cell" className="inf-server sv-line-cell">
        <Spark values={server.line} bad={server.troubles.some((t) => t.kind === 'attack')} />
        <span className="inf-chev" aria-hidden="true" style={{ transform: open ? 'rotate(180deg)' : undefined }}>
          <Icon name="chevron-down" size={16} stroke={2} />
        </span>
      </span>
    </div>
  );
}

type Panel = '' | 'limits' | 'edit' | 'install' | 'remove';

type DetailsProps = {
  server: ServerView;
  status: ServersStatus;
  nodes: NodeChoice[];
  country: string | null;
  onChanged: (next: ServersStatus) => void;
  onReload: () => void;
};

function Details({ server, status, nodes, country, onChanged, onReload }: DetailsProps) {
  const [panel, setPanel] = useState<Panel>('');
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [install, setInstall] = useState<Install | null>(null);
  const st = stateOf(server, Date.parse(status.now));
  const attack = server.troubles.find((t) => t.kind === 'attack') ?? null;
  const flip = (next: Panel) => {
    setProblem(null);
    setPanel(panel === next ? '' : next);
  };

  const send = async (method: 'PUT' | 'POST' | 'DELETE', path: string, body: object, fallback: string): Promise<boolean> => {
    setBusy(true);
    setProblem(null);
    try {
      onChanged(await api<ServersStatus>(`${BASE}/${server.id}${path}`, { method, body }));
      return true;
    } catch (err) {
      setProblem(failText(err, fallback));
      return false;
    } finally {
      setBusy(false);
    }
  };

  const command = async () => {
    if (panel === 'install') {
      setPanel('');
      return;
    }
    setBusy(true);
    setProblem(null);
    try {
      setInstall(await api<Install>(`${BASE}/${server.id}/code`, { method: 'POST', body: {} }));
      setPanel('install');
      onReload();
    } catch (err) {
      setProblem(failText(err, 'Команда не получилась'));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div role="row" className="inf-details" id={`server-${server.id}`}>
      <div className="inf-dhead">
        <div className="inf-col" style={{ flex: '1 1 260px' }}>
          <h2 className="inf-h2">
            {country ? <Flag code={country} /> : null}
            {server.name}
          </h2>
          <span>
            <span style={{ color: TONES[st.tone], fontWeight: 600 }}>
              <span className={`st-dot ${st.tone}`} aria-hidden="true" />
              {st.text}
            </span>
            {attack ? (
              <span className="muted">
                {' · '}
                {st.note}: {signsText(attack.signs)}
              </span>
            ) : st.note ? (
              <span className="muted"> · {st.note}</span>
            ) : null}
          </span>
        </div>
        <div role="group" aria-label={`Действия с ${server.name}`} className="cc-btns" style={{ gap: 8 }}>
          <button type="button" className="inf-b hov" onClick={() => void send('PUT', '', { muted: !server.muted }, 'Не получилось сохранить')} disabled={busy}>
            {server.muted ? 'Присылать уведомления' : 'Не присылать уведомления'}
          </button>
          <button type="button" className="inf-b hov" aria-expanded={panel === 'limits'} onClick={() => flip('limits')} disabled={busy}>
            Пороги
          </button>
          <button type="button" className="inf-b hov" aria-expanded={panel === 'edit'} onClick={() => flip('edit')} disabled={busy}>
            Изменить
          </button>
          <button type="button" className={server.state === 'waiting' || server.state === 'revoked' ? 'inf-b main btn' : 'inf-b hov'} aria-expanded={panel === 'install'} onClick={() => void command()} disabled={busy || !status.address || !status.ready}>
            Команда установки
          </button>
        </div>
      </div>
      {problem ? (
        <p className="err" role="alert">
          {problem}
        </p>
      ) : null}
      {panel === 'limits' ? (
        <LimitsForm server={server} common={status.limits} busy={busy} onSave={(limits) => void send('PUT', '', { limits }, 'Пороги не сохранились').then((ok) => ok && setPanel(''))} onClose={() => setPanel('')} />
      ) : null}
      {panel === 'edit' ? (
        <EditForm
          server={server}
          nodes={nodes}
          ports={status.quality}
          busy={busy}
          onSave={(change) => void send('PUT', '', change, 'Изменения не сохранились').then((ok) => ok && setPanel(''))}
          onClose={() => setPanel('')}
        />
      ) : null}
      {panel === 'install' && install ? <InstallCommand install={install} again={server.state === 'ok' || server.state === 'lost'} /> : null}
      {server.last || server.state === 'ok' ? <Day id={server.id} /> : null}
      {server.state === 'ok' || server.state === 'lost' ? <Facts server={server} latest={status.agent} address={status.address} /> : null}
      <details className="inf-danger">
        <summary>Убрать сервер</summary>
        <div className="inf-col sv-remove">
          <p>
            <strong>1. Удалите агент.</strong> Выполните на сервере от имени root, файлов агента и службы после этого не останется:
          </p>
          <Command text={REMOVE_COMMAND} />
          <p>
            <strong>2. Уберите сервер из панели.</strong> Его показатели и графики пропадут, отменить будет нельзя. Если токен сервера мог попасть в чужие руки, достаточно отозвать доступ: сервер останется в списке, но панель перестанет
            принимать от него данные, пока вы не установите агент заново.
          </p>
          <div className="cc-btns" style={{ gap: 8 }}>
            {panel === 'remove' ? (
              <>
                <button type="button" className="b36 bad hov" onClick={() => void send('DELETE', '', {}, 'Сервер не убрался')} disabled={busy}>
                  Да, убрать {server.name}
                </button>
                <button type="button" className="b36 hov" onClick={() => setPanel('')} disabled={busy}>
                  Отменить
                </button>
              </>
            ) : (
              <>
                <button type="button" className="b36 bad hov" onClick={() => setPanel('remove')} disabled={busy}>
                  Убрать из панели
                </button>
                {server.enrolled && server.state !== 'revoked' ? (
                  <button type="button" className="b36 hov" onClick={() => void send('POST', '/revoke', {}, 'Доступ не отозвался')} disabled={busy}>
                    Отозвать доступ
                  </button>
                ) : null}
              </>
            )}
          </div>
        </div>
      </details>
    </div>
  );
}

function Day({ id }: { id: number }) {
  const [day, setDay] = useState<DaySeries | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    const load = () =>
      api<DaySeries>(`${BASE}/${id}/day`)
        .then((next) => {
          if (alive) {
            setDay(next);
            setProblem(null);
          }
        })
        .catch((err) => alive && setProblem(failText(err, 'Графики не загрузились')));
    void load();
    const timer = window.setInterval(() => void load(), 60_000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [id]);
  if (!day) {
    return <p className={problem ? 'err' : 'muted'}>{problem ?? 'Загружаем графики…'}</p>;
  }
  return <DayCharts day={day} />;
}

function Facts({ server, latest, address }: { server: ServerView; latest: string; address: string | null }) {
  const { system, last } = server;
  const table = last?.conntrack != null && last.conntrack_max ? `${groupDigits(last.conntrack)} из ${groupDigits(last.conntrack_max)}, ${percent((last.conntrack / last.conntrack_max) * 100)}` : 'не ведётся';
  const outdated = Boolean(system?.agent && system.agent !== latest);
  const left: Array<[string, string]> = [
    ['Система', [system?.os, system?.kernel ? `ядро ${system.kernel}` : null].filter(Boolean).join(' · ') || '—'],
    [
      'Железо',
      [system?.cores ? count(system.cores, 'ядро', 'ядра', 'ядер') : null, last?.mem_total ? `${gigabytes(last.mem_total, last.mem_total).split(' из ')[1]} памяти` : null, last?.disk_total ? `диск ${gigabytes(last.disk_total, last.disk_total).split(' из ')[1]}` : null]
        .filter(Boolean)
        .join(' · ') || '—',
    ],
    ['Без перезагрузки', last?.uptime ? daysText(last.uptime) : '—'],
  ];
  const right: Array<[string, string]> = [
    ['Открытых соединений', last?.tcp != null ? groupDigits(last.tcp) : '—'],
    ['Таблица соединений', table],
    ['Агент', system?.agent ? `${system.agent}${outdated ? `, есть новая версия ${latest}` : ''}` : '—'],
  ];
  return (
    <>
      <div className="inf-facts">
        {[left, right].map((rows, i) => (
          <div key={i} className="inf-col">
            {rows.map(([k, v]) => (
              <div key={k} className="inf-fact">
                <span className="muted">{k}</span>
                <span>{v}</span>
              </div>
            ))}
          </div>
        ))}
      </div>
      {outdated && address ? (
        <div className="inf-col" style={{ gap: 8 }}>
          <p>Агент сам не обновляется. Чтобы поставить новую версию, выполните на сервере:</p>
          <Command text={updateCommand(address)} />
        </div>
      ) : null}
    </>
  );
}

function Command({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  const [problem, setProblem] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch {
      setProblem(true);
    }
  };
  return (
    <div className="inf-col" style={{ gap: 8 }}>
      <div className="sv-cmd">
        <pre className="inf-cmd mono">{text}</pre>
        <button type="button" className="b36 hov" onClick={() => void copy()}>
          {copied ? 'Скопировано' : 'Скопировать'}
        </button>
      </div>
      {problem ? <p className="err">Браузер не дал скопировать: выделите команду вручную</p> : null}
    </div>
  );
}

function InstallCommand({ install, again }: { install: Install; again: boolean }) {
  return (
    <div className="inf-col sv-install">
      <p>{installText(install, again)}</p>
      <Command text={install.command} />
      <p className="cap">
        Агент только читает показатели сервера и отправляет их панели. Он работает без прав root, не открывает портов, не выполняет команд панели и ничего не меняет на сервере. Нужен Linux с systemd.
      </p>
    </div>
  );
}

function NodeSelect({ nodes, value, busy, onChange }: { nodes: NodeChoice[]; value: string; busy: boolean; onChange: (value: string) => void }) {
  return (
    <select className="field" value={value} onChange={(e) => onChange(e.target.value)} disabled={busy}>
      <option value="">Не нода</option>
      {value && !nodes.some((n) => n.uuid === value) ? <option value={value}>Нода, которой уже нет в Remnawave</option> : null}
      {nodes.map((node) => (
        <option key={node.uuid} value={node.uuid}>
          {node.name}
        </option>
      ))}
    </select>
  );
}

type AddProps = { status: ServersStatus; nodes: NodeChoice[]; onClose: () => void; onAdded: () => void };

function AddServer({ status, nodes, onClose, onAdded }: AddProps) {
  const [name, setName] = useState('');
  const [node, setNode] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<(Install & { name: string }) | null>(null);
  const free = nodes.filter((n) => !status.servers.some((s) => s.node === n.uuid));
  const added = done ? status.servers.find((s) => s.id === done.id) : null;

  const pick = (uuid: string) => {
    const before = nodes.find((n) => n.uuid === node)?.name ?? '';
    const next = nodes.find((n) => n.uuid === uuid)?.name ?? '';
    setNode(uuid);
    if (name.trim() === '' || name === before) {
      setName(next);
    }
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const title = name.trim();
    if (!title) {
      setError('Впишите название сервера');
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const install = await api<Install>(`${BASE}/add`, { method: 'POST', body: { name: title, node: node || null } });
      setDone({ ...install, name: title });
      onAdded();
    } catch (err) {
      setError(failText(err, 'Сервер не добавился'));
    } finally {
      setBusy(false);
    }
  };

  if (!status.address || !status.ready) {
    return (
      <section className="inf-card inf-add" id="add-server" aria-label="Добавить сервер">
        <h2 className="inf-h2">Добавить сервер</h2>
        {status.address ? (
          <p>В этой сборке панели нет файлов агента. Обновите панель до последнего выпуска.</p>
        ) : (
          <p>
            Агент отправляет данные на адрес панели по HTTPS, а адрес не задан.{' '}
            <Link className="link" to="/admin/settings/general">
              Укажите его в настройках
            </Link>
            .
          </p>
        )}
      </section>
    );
  }

  if (done) {
    return (
      <section className="inf-card inf-add" id="add-server" aria-label="Установка агента">
        <h2 className="inf-h2">Установите агент на {done.name}</h2>
        <InstallCommand install={done} again={false} />
        <div className="cc-btns" style={{ gap: 10, alignItems: 'center' }}>
          <span role="status" className={added?.state === 'ok' ? undefined : 'muted'} style={{ flex: 1 }}>
            {added?.state === 'ok' ? (
              <>
                <span className="st-dot ok" aria-hidden="true" />
                {done.name} на связи
              </>
            ) : added?.enrolled ? (
              'Агент установлен, ждём первых данных'
            ) : (
              'Ждём, пока вы выполните команду'
            )}
          </span>
          <button type="button" className="btn-line hov" onClick={onClose}>
            Готово
          </button>
        </div>
      </section>
    );
  }

  return (
    <section className="inf-card" id="add-server" aria-labelledby="add-server-h">
      <form className="inf-add" onSubmit={(e) => void submit(e)} noValidate>
        <div className="inf-col" style={{ gap: 2 }}>
          <h2 id="add-server-h" className="inf-h2">
            Новый сервер
          </h2>
          <span className="muted">Нода или любой другой ваш сервер: панель, бот, мост. Дальше покажем команду для установки агента</span>
        </div>
        <div className="inf-grid">
          <label className="tf-field">
            <span>Нода Remnawave</span>
            <NodeSelect nodes={free} value={node} busy={busy} onChange={pick} />
          </label>
          <label className="tf-field">
            <span>Название</span>
            <input className="field" value={name} maxLength={NAME_MAX} placeholder="Например, Панель" onChange={(e) => setName(e.target.value)} disabled={busy} />
          </label>
        </div>
        {error ? (
          <p className="err" role="alert">
            {error}
          </p>
        ) : null}
        <div className="cc-btns" style={{ gap: 10 }}>
          <button type="submit" className="btn-main btn" disabled={busy}>
            {busy ? 'Добавляем…' : 'Получить команду'}
          </button>
          <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
            Отменить
          </button>
        </div>
      </form>
    </section>
  );
}

type Change = { name: string; node: string | null; ports?: number[] };

type EditProps = { server: ServerView; nodes: NodeChoice[]; ports: boolean; busy: boolean; onSave: (change: Change) => void; onClose: () => void };

function EditForm({ server, nodes, ports, busy, onSave, onClose }: EditProps) {
  const [name, setName] = useState(server.name);
  const [node, setNode] = useState(server.node ?? '');
  const [list, setList] = useState(server.ports.join(', '));
  const [error, setError] = useState<string | null>(null);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const read = portsFrom(list);
    if (ports && typeof read === 'string') {
      setError(read);
      return;
    }
    setError(null);
    if (name.trim()) {
      onSave({ name: name.trim(), node: node || null, ...(ports && typeof read !== 'string' ? { ports: read } : {}) });
    }
  };
  return (
    <form className="inf-edit" onSubmit={submit} aria-label={`Изменить ${server.name}`}>
      <div className="inf-grid">
        <label className="tf-field">
          <span>Название</span>
          <input className="field" value={name} maxLength={NAME_MAX} onChange={(e) => setName(e.target.value)} disabled={busy} />
        </label>
        <label className="tf-field">
          <span>Нода Remnawave</span>
          <NodeSelect nodes={nodes} value={node} busy={busy} onChange={setNode} />
        </label>
        {ports ? (
          <label className="tf-field sv-ports">
            <span>Порты, к которым подключаются клиенты</span>
            <input
              className="field num"
              inputMode="numeric"
              value={list}
              maxLength={120}
              placeholder={server.node_ports.length ? `Из Remnawave: ${server.node_ports.join(', ')}` : node ? 'Пусто: возьмём из хостов Remnawave' : 'Например, 443, 8443'}
              onChange={(e) => setList(e.target.value)}
              disabled={busy}
            />
          </label>
        ) : null}
      </div>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="cc-btns" style={{ gap: 10 }}>
        <button type="submit" className="btn-main btn" disabled={busy || !name.trim()}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </form>
  );
}

function LimitsForm({ server, common, busy, onSave, onClose }: { server: ServerView; common: Limits; busy: boolean; onSave: (limits: Partial<Limits>) => void; onClose: () => void }) {
  const [values, setValues] = useState<Record<string, string>>(() => Object.fromEntries(Object.entries(server.limits).map(([k, v]) => [k, String(v)])));
  const [error, setError] = useState<string | null>(null);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const read = limitsFrom(values);
    if (typeof read === 'string') {
      setError(read);
      return;
    }
    setError(null);
    onSave(read);
  };
  return (
    <form className="inf-edit" onSubmit={submit} aria-label={`Пороги ${server.name}`}>
      <p className="muted">
        Пустое поле — общий порог из{' '}
        <Link className="link" to="/admin/modules/servers">
          настроек модуля
        </Link>
        . Ноль — не предупреждать.
      </p>
      <div className="inf-grid">
        {limitFields.map((field) => (
          <label key={field.key} className="tf-field">
            <span>{field.label}</span>
            <input
              className="field num"
              inputMode="numeric"
              value={values[field.key] ?? ''}
              placeholder={`Общий: ${groupDigits(common[field.key])}`}
              maxLength={9}
              onChange={(e) => setValues({ ...values, [field.key]: e.target.value })}
              disabled={busy}
            />
          </label>
        ))}
      </div>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="cc-btns" style={{ gap: 10 }}>
        <button type="submit" className="btn-main btn" disabled={busy}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </form>
  );
}
