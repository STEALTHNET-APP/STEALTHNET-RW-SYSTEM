import { Fragment, useCallback, useEffect, useId, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { dateTime } from '../../lib/format';
import { usePhone } from '../../lib/media';
import { useShortList } from '../../lib/useShortList';
import { displayName, type ClientRow } from '../clients/types';
import { personName } from '../home/model';
import { PhoneHeader } from '../phone';
import { NoAccess } from '../promo/Promo';
import { useSession } from '../session';
import {
  actionAsk,
  actionNote,
  ACTIONS,
  actionText,
  authorText,
  BLOCKS,
  changeText,
  clientsText,
  deviceName,
  doneText,
  hitText,
  holdersNote,
  holdersOf,
  HWID_MAX,
  hwidText,
  kindText,
  liveText,
  looksLikeAddress,
  NET_ADMIN,
  nobodyText,
  nodeNote,
  OLD_REMNAWAVE,
  ownersText,
  placeText,
  REASON_MAX,
  removeText,
  shortHwid,
  termHours,
  TERMS,
  termText,
  uniqueDevices,
  waitingText,
  type AddressCheck,
  type BannedDevice,
  type Block,
  type BlockBody,
  type BlockList,
  type BlockNodes,
  type ClientDevice,
  type DeviceAction,
  type DeviceBody,
  type DeviceCheck,
  type DeviceList,
  type Term,
} from './blocksModel';
import { ClientsTabs } from './ClientsTabs';
import { failText, isOff } from './model';
import { PROTECT_CLOSED, seesProtect } from './sections';
import { AlertRow, Ask, ModuleOff, useWork, type Work } from './work';
import '../form.css';
import '../promo/promo.css';
import '../referral/referral.css';
import '../home/phone.css';
import './protect.css';

function useBlocks() {
  const [list, setList] = useState<BlockList | null>(null);
  const [devices, setDevices] = useState<DeviceList | null>(null);
  const [nodes, setNodes] = useState<BlockNodes | null>(null);
  const [nodesError, setNodesError] = useState<string | null>(null);
  const [off, setOff] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const loadNodes = useCallback(async () => {
    setNodesError(null);
    try {
      setNodes(await api<BlockNodes>(`${BLOCKS}/nodes`));
    } catch (err) {
      setNodesError(failText(err, 'Ноды не загрузились'));
    }
  }, []);

  const load = useCallback(async () => {
    try {
      const [addresses, banned] = await Promise.all([api<BlockList>(`${BLOCKS}/addresses`), api<DeviceList>(`${BLOCKS}/devices`)]);
      setList(addresses);
      setDevices(banned);
      setError(null);
    } catch (err) {
      setOff(isOff(err));
      setError(failText(err, 'Блокировки не загрузились'));
    }
  }, []);

  useEffect(() => {
    void load();
    void loadNodes();
  }, [load, loadNodes]);

  const block = async (body: BlockBody) => {
    const next = await api<BlockList>(`${BLOCKS}/addresses`, { method: 'POST', body });
    setList(next);
    void loadNodes();
    return doneText(next, 'block');
  };

  const lift = async (id: number) => {
    const next = await api<BlockList>(`${BLOCKS}/addresses/${id}/lift`, { method: 'POST', body: {} });
    setList(next);
    return doneText(next, 'lift');
  };

  const addDevice = async (body: DeviceBody) => {
    setDevices(await api<DeviceList>(`${BLOCKS}/devices`, { method: 'POST', body }));
    return 'Устройство в списке';
  };

  const changeDevice = async (id: number, action: DeviceAction) => {
    setDevices(await api<DeviceList>(`${BLOCKS}/devices/${id}`, { method: 'PUT', body: { action } }));
    return 'Сохранено';
  };

  const removeDevice = async (id: number) => {
    setDevices(await api<DeviceList>(`${BLOCKS}/devices/${id}/remove`, { method: 'POST', body: {} }));
    return 'Устройства больше нет в списке';
  };

  const alert = async (on: boolean) => {
    const state = await api<DeviceList['alert']>(`${BLOCKS}/alert`, { method: 'PUT', body: { on } });
    setDevices((now) => (now ? { ...now, alert: state } : now));
  };

  return { list, devices, nodes, nodesError, loadNodes, off, error, block, lift, addDevice, changeDevice, removeDevice, alert };
}

type Data = ReturnType<typeof useBlocks>;

type Check<T> = { key: string; result: T | null; error: string | null };

function useCheck<T>(path: string, body: object | null, fail: string) {
  const [last, setLast] = useState<Check<T> | null>(null);
  const [turn, setTurn] = useState(0);
  const key = body ? JSON.stringify(body) : null;

  useEffect(() => {
    if (key === null) {
      return undefined;
    }
    const controller = new AbortController();
    const timer = window.setTimeout(() => {
      api<T>(path, { method: 'POST', body: JSON.parse(key), signal: controller.signal })
        .then((result) => setLast({ key, result, error: null }))
        .catch((err) => {
          if (!controller.signal.aborted) {
            setLast({ key, result: null, error: failText(err, fail) });
          }
        });
    }, 350);
    return () => {
      window.clearTimeout(timer);
      controller.abort();
    };
  }, [path, key, fail, turn]);

  const now = last && last.key === key ? last : null;
  const again = () => {
    setLast(null);
    setTurn((n) => n + 1);
  };
  return { result: now?.result ?? null, error: now?.error ?? null, busy: key !== null && now === null, again };
}

type Checked<T> = ReturnType<typeof useCheck<T>>;

export function Blocks() {
  const { can } = useSession();
  return seesProtect(can) ? <BlocksPage /> : <NoAccess title="Блокировки" text={PROTECT_CLOSED} />;
}

function BlocksPage() {
  const phone = usePhone();
  const data = useBlocks();
  return phone ? <BlocksPhone data={data} /> : <BlocksDesk data={data} />;
}

function Segs<T extends string>({ label, options, value, onChange, disabled }: { label: string; options: Array<[T, string]>; value: T; onChange: (value: T) => void; disabled: boolean }) {
  return (
    <div role="group" aria-label={label} className="segs pt-segs pt-segs-wrap">
      {options.map(([key, text]) => (
        <button key={key} type="button" aria-pressed={value === key} onClick={() => onChange(key)} disabled={disabled}>
          {text}
        </button>
      ))}
    </div>
  );
}

function Hit<T>({ check, waiting, children }: { check: Checked<T>; waiting: string; children: ReactNode }) {
  let body: ReactNode = null;
  if (check.error) {
    body = (
      <div className="pt-hit pt-trouble">
        <span className="err">{check.error}</span>
        <button type="button" className="b34 on-surface hov" onClick={check.again}>
          Повторить
        </button>
      </div>
    );
  } else if (check.busy) {
    body = <p className="pt-hit muted">{waiting}</p>;
  } else if (children) {
    body = <div className="pt-hit">{children}</div>;
  }
  return (
    <div className="pt-live" role="status">
      {body}
    </div>
  );
}

const PLACES: Array<['all' | 'some', string]> = [
  ['all', 'На всех нодах'],
  ['some', 'На выбранных'],
];

const TERM_SEGS = TERMS.map(([key, label]): [Term, string] => [key, label]);

function NodePicks({ data, picked, onPick, disabled }: { data: Data; picked: string[]; onPick: (uuids: string[]) => void; disabled: boolean }) {
  const { nodes, nodesError, loadNodes } = data;
  if (nodesError) {
    return (
      <p className="pt-trouble">
        <span className="err">{nodesError}</span>
        <button type="button" className="b34 hov" onClick={() => void loadNodes()}>
          Повторить
        </button>
      </p>
    );
  }
  if (!nodes) {
    return <p className="cap">Спрашиваем у Remnawave…</p>;
  }
  if (!nodes.nodes.length) {
    return <p className="cap">В Remnawave нет ни одной ноды</p>;
  }
  return (
    <div className="pf-chips" role="group" aria-label="На каких нодах">
      {nodes.nodes.map((node) => {
        const note = nodeNote(node);
        return (
          <label key={node.uuid} className="pf-chip">
            <input type="checkbox" checked={picked.includes(node.uuid)} onChange={(event) => onPick(event.target.checked ? [...picked, node.uuid] : picked.filter((uuid) => uuid !== node.uuid))} disabled={disabled} />
            <span>
              {node.name}
              {note ? <span className="cap">, {note}</span> : null}
            </span>
          </label>
        );
      })}
    </div>
  );
}

function AddressHit({ check }: { check: AddressCheck }) {
  const hit = hitText(check);
  const kind = kindText(check.kind);
  return (
    <>
      <span>
        <b>{hit.strong}</b>
        {hit.rest}
      </span>
      {hit.note ? <span className="cap">{hit.note}</span> : null}
      {kind ? <span className="pt-warn">{kind}</span> : null}
    </>
  );
}

function AddressForm({ data, onDone, phone }: { data: Data; onDone: (text: string | null) => void; phone?: boolean }) {
  const id = useId();
  const [address, setAddress] = useState('');
  const [reason, setReason] = useState('');
  const [term, setTerm] = useState<Term>('week');
  const [place, setPlace] = useState<'all' | 'some'>('all');
  const [picked, setPicked] = useState<string[]>([]);
  const work = useWork();
  const wanted = looksLikeAddress(address) ? address.trim() : null;
  const check = useCheck<AddressCheck>(`${BLOCKS}/addresses/check`, wanted ? { address: wanted } : null, 'Адрес не проверился');
  const refusal = check.result?.refusal ?? null;
  const fine = check.result?.address && !refusal ? check.result.address : null;
  const ready = fine !== null && (place === 'all' || picked.length > 0);

  const save = () => {
    if (!fine || !ready) {
      return;
    }
    void work.run(
      () => data.block({ address: fine, reason: reason.trim(), hours: termHours(term), nodes: place === 'some' ? picked : null }),
      (text) => onDone(String(text)),
    );
  };

  return (
    <form
      className={phone ? 'hp-card pt-form' : 'card pt-form'}
      aria-labelledby={`${id}-h`}
      onSubmit={(event) => {
        event.preventDefault();
        save();
      }}
    >
      <h2 id={`${id}-h`} className="section-title">
        Заблокировать адрес
      </h2>
      <div className="pt-grid">
        <div className="pf-field">
          <label className="pf-label" htmlFor={`${id}-ip`}>
            IP-адрес
          </label>
          <input
            id={`${id}-ip`}
            className="field mono"
            autoFocus
            value={address}
            onChange={(event) => setAddress(event.target.value)}
            placeholder="Например, 203.0.113.24"
            maxLength={60}
            autoComplete="off"
            autoCapitalize="none"
            spellCheck={false}
            data-lpignore="true"
            aria-invalid={refusal !== null}
            aria-describedby={`${id}-ip-note`}
            disabled={work.busy}
          />
          <span id={`${id}-ip-note`} role="status">
            {refusal ? <span className="err">{refusal}</span> : address.trim() && !wanted ? <span className="cap">Нужен один адрес целиком</span> : null}
          </span>
        </div>
        <label className="pf-field">
          <span className="pf-label">Причина</span>
          <input className="field" value={reason} onChange={(event) => setReason(event.target.value)} maxLength={REASON_MAX} autoComplete="off" disabled={work.busy} />
          <span className="cap">Видят только администраторы</span>
        </label>
        <div className="pf-field">
          <span className="pf-label">На сколько</span>
          <Segs label="На сколько" options={TERM_SEGS} value={term} onChange={setTerm} disabled={work.busy} />
        </div>
        <div className="pf-field">
          <span className="pf-label">Где</span>
          <Segs label="Где" options={PLACES} value={place} onChange={setPlace} disabled={work.busy} />
          {place === 'some' ? <NodePicks data={data} picked={picked} onPick={setPicked} disabled={work.busy} /> : null}
        </div>
      </div>
      <Hit check={check} waiting="Смотрим, кого заденет…">
        {fine && check.result ? <AddressHit check={check.result} /> : null}
      </Hit>
      <p className="cap">{NET_ADMIN}.</p>
      {work.error ? (
        <p className="err" role="alert">
          {work.error}
        </p>
      ) : null}
      <div className="pf-actions">
        <button type="submit" className="btn-main btn" disabled={work.busy || !ready}>
          {work.busy ? 'Блокируем…' : 'Заблокировать'}
        </button>
        <button type="button" className="btn-line hov" onClick={() => onDone(null)} disabled={work.busy}>
          Отменить
        </button>
      </div>
    </form>
  );
}

type Picked = { id: number; name: string };

function contactOf(row: ClientRow): string {
  if (row.telegram_username) {
    return `@${row.telegram_username}`;
  }
  return row.telegram_id ? `Telegram ${row.telegram_id}` : (row.email ?? `№${row.client.id}`);
}

function ClientSearch({ id, onPick, disabled }: { id: string; onPick: (client: Picked) => void; disabled: boolean }) {
  const [query, setQuery] = useState('');
  const [found, setFound] = useState<ClientRow[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const needle = query.trim();
    if (!needle) {
      setFound(null);
      setError(null);
      return undefined;
    }
    const controller = new AbortController();
    const timer = window.setTimeout(() => {
      api<{ items: ClientRow[] }>(`/api/admin/clients?limit=6&q=${encodeURIComponent(needle)}`, { signal: controller.signal })
        .then((page) => {
          setFound(page.items);
          setError(null);
        })
        .catch((err) => {
          if (!controller.signal.aborted) {
            setError(failText(err, 'Поиск не сработал'));
          }
        });
    }, 300);
    return () => {
      window.clearTimeout(timer);
      controller.abort();
    };
  }, [query]);

  return (
    <div className="pf-field">
      <label className="pf-label" htmlFor={id}>
        Клиент
      </label>
      <input id={id} className="field" type="search" autoFocus value={query} onChange={(event) => setQuery(event.target.value)} placeholder="Имя, @username, Telegram ID или почта" maxLength={200} autoComplete="off" data-lpignore="true" disabled={disabled} />
      <div role="status">
        {error ? <span className="err">{error}</span> : null}
        {found && found.length === 0 ? <span className="cap">Никого не нашли</span> : null}
      </div>
      {found && found.length > 0 ? (
        <div className="pt-found">
          {found.map((row) => (
            <button key={row.client.id} type="button" className="hov" onClick={() => onPick({ id: row.client.id, name: displayName(row) })} disabled={disabled}>
              <span>{displayName(row)}</span>
              <span className="muted">{contactOf(row)}</span>
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );
}

function ClientDevices({ client, value, onPick, onBack, disabled }: { client: Picked; value: string | null; onPick: (hwid: string) => void; onBack: () => void; disabled: boolean }) {
  const name = useId();
  const [list, setList] = useState<ClientDevice[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [turn, setTurn] = useState(0);

  useEffect(() => {
    let alive = true;
    setList(null);
    setError(null);
    api<ClientDevice[]>(`${BLOCKS}/devices/of/${client.id}`)
      .then((rows) => alive && setList(uniqueDevices(rows)))
      .catch((err) => alive && setError(failText(err, 'Устройства не загрузились')));
    return () => {
      alive = false;
    };
  }, [client.id, turn]);

  return (
    <fieldset className="pt-modes">
      <legend className="pf-label">Устройства клиента {client.name}</legend>
      {error ? (
        <p className="pt-trouble">
          <span className="err">{error}</span>
          <button type="button" className="b34 hov" onClick={() => setTurn((n) => n + 1)}>
            Повторить
          </button>
        </p>
      ) : null}
      {!list && !error ? <p className="cap">Спрашиваем у Remnawave…</p> : null}
      {list && list.length === 0 ? <p className="cap">У этого клиента нет устройств</p> : null}
      {(list ?? []).map((device) => (
        <label key={device.hwid} className="pt-mode">
          <input type="radio" name={name} checked={value === device.hwid} onChange={() => onPick(device.hwid)} disabled={disabled} />
          <span>
            <span className="pt-mode-title">{deviceName(device.title)}</span>
            <span className="cap">
              HWID <span className="pt-code-in">{shortHwid(device.hwid)}</span>, подключено {dateTime(device.added_at).toLowerCase()}
            </span>
          </span>
        </label>
      ))}
      <button type="button" className="pt-more" onClick={onBack} disabled={disabled}>
        Выбрать другого клиента
      </button>
    </fieldset>
  );
}

const WAYS: Array<['client' | 'hwid', string]> = [
  ['client', 'У клиента'],
  ['hwid', 'По HWID'],
];

function DeviceForm({ data, onDone, phone }: { data: Data; onDone: (text: string | null) => void; phone?: boolean }) {
  const id = useId();
  const [way, setWay] = useState<'client' | 'hwid'>('client');
  const [client, setClient] = useState<Picked | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  const [typed, setTyped] = useState('');
  const [reason, setReason] = useState('');
  const [action, setAction] = useState<DeviceAction>('notify');
  const work = useWork();
  const hwid = way === 'client' ? picked : hwidText(typed);
  const check = useCheck<DeviceCheck>(`${BLOCKS}/devices/check`, hwid ? { hwid } : null, 'Устройство не проверилось');
  const listed = check.result?.listed ?? false;
  const ready = hwid !== null && check.result !== null && !listed;
  const ask = action === 'notify' ? null : actionAsk(action, check.result?.owners.length ?? 0);

  const add = () => {
    if (hwid && ready) {
      void work.run(
        () => data.addDevice({ hwid, action, reason: reason.trim() }),
        (text) => onDone(String(text)),
      );
    }
  };

  const change = (next: () => void) => {
    work.ask(null);
    next();
  };

  let found: ReactNode = null;
  if (check.result) {
    const owners = ownersText(check.result);
    found = listed ? (
      <span className="err">Это устройство уже в списке</span>
    ) : (
      <>
        <span>
          <b>{owners.strong}</b>
          {owners.rest}
        </span>
        {way === 'hwid' ? <span className="cap">{check.result.title === null ? 'Remnawave такого устройства сейчас не видит' : deviceName(check.result.title)}</span> : null}
      </>
    );
  }

  return (
    <form
      className={phone ? 'hp-card pt-form' : 'card pt-form'}
      aria-labelledby={`${id}-h`}
      onSubmit={(event) => {
        event.preventDefault();
        if (!ready) {
          return;
        }
        if (ask) {
          work.ask('add');
        } else {
          add();
        }
      }}
    >
      <h2 id={`${id}-h`} className="section-title">
        Добавить устройство
      </h2>
      <div className="pt-grid">
        <div className="pf-field">
          <span className="pf-label">Как найти</span>
          <Segs label="Как найти" options={WAYS} value={way} onChange={(next) => change(() => setWay(next))} disabled={work.busy} />
        </div>
        {way === 'hwid' ? (
          <label className="pf-field">
            <span className="pf-label">HWID</span>
            <input className="field mono" value={typed} onChange={(event) => change(() => setTyped(event.target.value))} maxLength={HWID_MAX} autoComplete="off" autoCapitalize="none" spellCheck={false} data-lpignore="true" disabled={work.busy} />
            <span className="cap">Код устройства целиком, как в Remnawave</span>
          </label>
        ) : client ? (
          <ClientDevices
            client={client}
            value={picked}
            onPick={(next) => change(() => setPicked(next))}
            onBack={() =>
              change(() => {
                setClient(null);
                setPicked(null);
              })
            }
            disabled={work.busy}
          />
        ) : (
          <ClientSearch id={`${id}-q`} onPick={setClient} disabled={work.busy} />
        )}
      </div>
      <Hit check={check} waiting="Смотрим, у кого оно…">
        {found}
      </Hit>
      <div className="pt-grid">
        <div className="pf-field">
          <span className="pf-label">Что делать</span>
          <Segs label="Что делать" options={ACTIONS} value={action} onChange={(next) => change(() => setAction(next))} disabled={work.busy} />
          <span className="cap">{actionNote(action)}</span>
        </div>
        <label className="pf-field">
          <span className="pf-label">Причина</span>
          <input className="field" value={reason} onChange={(event) => setReason(event.target.value)} maxLength={REASON_MAX} autoComplete="off" disabled={work.busy} />
          <span className="cap">Видят только администраторы</span>
        </label>
      </div>
      {work.asking === 'add' && ask ? (
        <Ask work={work} title={ask.title} action={ask.yes} busyText="Добавляем…" onYes={add} phone={phone} bad>
          {ask.text}
        </Ask>
      ) : (
        <>
          {work.error ? (
            <p className="err" role="alert">
              {work.error}
            </p>
          ) : null}
          <div className="pf-actions">
            <button type="submit" className="btn-main btn" disabled={work.busy || !ready}>
              {work.busy ? 'Добавляем…' : 'Добавить'}
            </button>
            <button type="button" className="btn-line hov" onClick={() => onDone(null)} disabled={work.busy}>
              Отменить
            </button>
          </div>
        </>
      )}
    </form>
  );
}

function Holders({ device }: { device: BannedDevice }) {
  const { names, more } = holdersOf(device);
  const note = holdersNote(device);
  return (
    <>
      <span>
        {names.length
          ? names.map((holder, index) => (
              <Fragment key={holder.client_id}>
                {index > 0 ? ', ' : ''}
                <Link to={`/admin/clients/${holder.client_id}`} className="pt-name">
                  {personName(holder.client, holder.client_id)}
                </Link>
              </Fragment>
            ))
          : nobodyText(device)}
        {more > 0 ? ` и ещё ${more}` : ''}
      </span>
      {note ? <span className={note.bad ? 'pr-sub pt-warn' : 'pr-sub'}>{note.text}</span> : null}
    </>
  );
}

function ActionForm({ device, data, work, onDone, phone }: { device: BannedDevice; data: Data; work: Work; onDone: (text: string) => void; phone?: boolean }) {
  const [action, setAction] = useState<DeviceAction>(device.action);
  const same = action === device.action;
  const view = changeText(device, action);
  return (
    <form
      className="pt-change"
      aria-label={`Что делать с устройством ${deviceName(device.title)}`}
      onSubmit={(event) => {
        event.preventDefault();
        void work.run(
          () => data.changeDevice(device.id, action),
          (text) => onDone(String(text)),
        );
      }}
    >
      <Segs label="Что делать" options={ACTIONS} value={action} onChange={setAction} disabled={work.busy} />
      <p>
        {view.title ? <b>{view.title} </b> : null}
        {view.text}
      </p>
      {work.error ? (
        <p className="err" role="alert">
          {work.error}
        </p>
      ) : null}
      <span className={phone ? 'np-ask-btns' : 'pr-ask-btns'}>
        <button type="submit" className={phone ? 'np-ok press' : 'b34 on-surface hov'} disabled={work.busy || same}>
          {work.busy ? 'Сохраняем…' : view.yes}
        </button>
        <button type="button" className={phone ? 'np-cancel press' : 'b34 on-surface hov'} disabled={work.busy} onClick={() => work.ask(null)}>
          Отменить
        </button>
      </span>
    </form>
  );
}

function Keep() {
  return (
    <>
      Адреса ваших нод, панели и администраторов заблокировать нельзя. Другие важные адреса добавьте в список «Не блокировать» в{' '}
      <Link to="/admin/modules/blocks" className="pr-inline-link">
        настройках модуля
      </Link>
      .
    </>
  );
}

const DEVICES_LEAD = 'Панель заметит устройство из списка у любого клиента';

const DEVICES_EMPTY = 'Список пуст. Сюда добавляют, например, устройство, с которого раз за разом берут пробный период.';

const ALERT_NOTE = 'В группу уведомлений, когда панель заметит устройство из списка';

type Open = 'address' | 'device' | null;

const ROWS = 30;

function useRows<T>(items: T[] | undefined) {
  const [limit, setLimit] = useState(ROWS);
  const all = items ?? [];
  return { rows: all.slice(0, limit), more: all.length > limit, showMore: () => setLimit((n) => n + ROWS) };
}

function BlocksDesk({ data }: { data: Data }) {
  const { can } = useSession();
  const work = useWork();
  const [open, setOpen] = useState<Open>(null);
  const [note, setNote] = useState<string | null>(null);
  const [deviceNote, setDeviceNote] = useState<string | null>(null);
  const writable = can('clients_write');
  const { list, devices, nodes } = data;
  const supported = nodes?.supported !== false;
  const known = nodes?.supported ? nodes.nodes : null;
  const blocks = useRows(list?.items);

  const blockRow = (block: Block) => {
    const key = `lift${block.id}`;
    const term = termText(block.until);
    const waiting = waitingText(block, known);
    return (
      <Fragment key={block.id}>
        <div role="row" className="pt-row pt-brow">
          <span role="cell" className="pr-cell">
            <span className="pt-addr pt-strong">{block.address}</span>
          </span>
          <span role="cell" className="pr-cell">
            <span>{block.reason || <span className="muted">Без причины</span>}</span>
            <span className="pr-sub">{authorText(block.by, block.created_at)}</span>
          </span>
          <span role="cell" className="pr-cell">
            <span>{term.main}</span>
            <span className="pr-sub">{term.note}</span>
          </span>
          <span role="cell" className="pr-cell">
            <span>{placeText(block, known)}</span>
            {waiting ? <span className="pr-sub pt-warn">{waiting}</span> : null}
          </span>
          <span role="cell" className="pr-cell">
            {list ? clientsText(block.clients, list.sources) : null}
          </span>
          <span role="cell" className="pr-cell pr-act">
            {writable ? (
              <button type="button" className="b34 hov" aria-expanded={work.asking === key} aria-label={`Снять блокировку с адреса ${block.address}`} onClick={() => work.ask(key)}>
                Снять
              </button>
            ) : null}
          </span>
        </div>
        {work.asking === key ? (
          <div role="row" className="pr-ask-row">
            <div role="cell">
              <Ask work={work} title={`Снять блокировку с адреса ${block.address}?`} action="Снять" busyText="Снимаем…" onYes={() => void work.run(() => data.lift(block.id), (text) => setNote(String(text)))}>
                С него снова можно будет подключиться.
              </Ask>
            </div>
          </div>
        ) : null}
      </Fragment>
    );
  };

  const deviceRow = (device: BannedDevice) => {
    const change = `change${device.id}`;
    const remove = `remove${device.id}`;
    const name = deviceName(device.title);
    return (
      <Fragment key={device.id}>
        <div role="row" className="pt-row pt-drow">
          <span role="cell" className="pr-cell">
            <span className="pt-strong">{name}</span>
            <span className="pr-sub" title={device.hwid}>
              HWID <span className="pt-code-in">{shortHwid(device.hwid)}</span>
            </span>
          </span>
          <span role="cell" className="pr-cell">
            <span className="pt-strong">{actionText(device.action)}</span>
            {writable ? (
              <button type="button" className="pt-more" aria-expanded={work.asking === change} aria-label={`Изменить, что делать с устройством ${name}`} onClick={() => work.ask(change)}>
                Изменить
              </button>
            ) : null}
          </span>
          <span role="cell" className="pr-cell">
            <span>{device.reason || <span className="muted">Без причины</span>}</span>
            <span className="pr-sub">{authorText(device.by, device.created_at)}</span>
          </span>
          <span role="cell" className="pr-cell">
            <Holders device={device} />
          </span>
          <span role="cell" className="pr-cell pr-act">
            {writable ? (
              <button type="button" className="b34 hov" aria-expanded={work.asking === remove} aria-label={`Убрать устройство ${name} из списка`} onClick={() => work.ask(remove)}>
                Убрать
              </button>
            ) : null}
          </span>
        </div>
        {work.asking === change ? (
          <div role="row" className="pr-ask-row">
            <div role="cell">
              <ActionForm device={device} data={data} work={work} onDone={setDeviceNote} />
            </div>
          </div>
        ) : null}
        {work.asking === remove ? (
          <div role="row" className="pr-ask-row">
            <div role="cell">
              <Ask work={work} title="Убрать устройство из списка?" action="Убрать" busyText="Убираем…" onYes={() => void work.run(() => data.removeDevice(device.id), (text) => setDeviceNote(String(text)))}>
                {removeText(device)}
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
        <h1 className="page-title tight">Блокировки</h1>
        {writable && supported && !data.off ? (
          <span className="pr-head-acts">
            <button type="button" className="btn-main btn" onClick={() => setOpen('address')} disabled={open === 'address'}>
              Заблокировать адрес
            </button>
          </span>
        ) : null}
      </div>
      <ClientsTabs />
      {data.off ? <ModuleOff module="blocks" name="Блокировки" /> : null}
      {data.error && !data.off ? (
        <p className="rf-lead" role="alert">
          <span className="err rf-err">{data.error}</span>
        </p>
      ) : null}
      {open === 'address' ? (
        <AddressForm
          data={data}
          onDone={(text) => {
            setOpen(null);
            setNote(text);
          }}
        />
      ) : null}

      {data.off ? null : (
        <section className="card pr-list" aria-labelledby="bl-a-h">
          <div className="pr-top">
            <h2 id="bl-a-h" className="section-title">
              IP-адреса
            </h2>
            {list?.items.length ? <span className="muted">{liveText(list.items.length)}</span> : null}
          </div>
          {nodes && !nodes.supported ? <p className="pr-note">{OLD_REMNAWAVE}</p> : null}
          {data.nodesError ? (
            <p className="pr-note pt-trouble">
              <span className="err">{data.nodesError}</span>
              <button type="button" className="b34 on-surface hov" onClick={() => void data.loadNodes()}>
                Повторить
              </button>
            </p>
          ) : null}
          {note ? (
            <p className="pr-note" role="status">
              {note}
            </p>
          ) : null}
          {list === null && !data.error ? <p className="muted pr-pad">Загружаем список…</p> : null}
          {list !== null && list.items.length === 0 ? <p className="muted pr-pad">Заблокированных адресов нет</p> : null}
          {list?.items.length ? (
            <div role="table" aria-label="Заблокированные адреса">
              <div role="row" className="pt-row pt-brow pr-th">
                <span role="columnheader">Адрес</span>
                <span role="columnheader">Причина</span>
                <span role="columnheader">Срок</span>
                <span role="columnheader">Ноды</span>
                <span role="columnheader">Кого задевает</span>
                <span role="columnheader">
                  <span className="sr-only">Действия</span>
                </span>
              </div>
              {blocks.rows.map(blockRow)}
            </div>
          ) : null}
          {blocks.more ? (
            <div className="pr-pad">
              <button type="button" className="b40 hov" onClick={blocks.showMore}>
                Показать ещё
              </button>
            </div>
          ) : null}
        </section>
      )}

      {open === 'device' ? (
        <DeviceForm
          data={data}
          onDone={(text) => {
            setOpen(null);
            setDeviceNote(text);
          }}
        />
      ) : null}

      {data.off ? null : (
        <section className="card pr-list" aria-labelledby="bl-d-h">
          <div className="pr-top">
            <div className="pr-cell">
              <h2 id="bl-d-h" className="section-title">
                Устройства
              </h2>
              <span className="muted">{DEVICES_LEAD}</span>
            </div>
            {writable ? (
              <button type="button" className="b36 hov" onClick={() => setOpen('device')} disabled={open === 'device'}>
                Добавить устройство
              </button>
            ) : null}
          </div>
          {deviceNote ? (
            <p className="pr-note" role="status">
              {deviceNote}
            </p>
          ) : null}
          {devices === null && !data.error ? <p className="muted pr-pad">Загружаем список…</p> : null}
          {devices !== null && devices.items.length === 0 ? <p className="muted pr-pad">{DEVICES_EMPTY}</p> : null}
          {devices?.items.length ? (
            <div role="table" aria-label="Устройства">
              <div role="row" className="pt-row pt-drow pr-th">
                <span role="columnheader">Устройство</span>
                <span role="columnheader">Что делать</span>
                <span role="columnheader">Причина</span>
                <span role="columnheader">У кого</span>
                <span role="columnheader">
                  <span className="sr-only">Действия</span>
                </span>
              </div>
              {devices.items.map(deviceRow)}
            </div>
          ) : null}
          {devices ? <AlertRow id="bl-alert" alert={devices.alert} note={ALERT_NOTE} onSet={data.alert} /> : null}
        </section>
      )}
      {data.off ? null : (
        <p className="rf-lead muted">
          <Keep />
        </p>
      )}
    </div>
  );
}

function BlocksPhone({ data }: { data: Data }) {
  const { can } = useSession();
  const work = useWork();
  const [open, setOpen] = useState<Open>(null);
  const [toast, setToast] = useState<string | null>(null);
  const writable = can('clients_write');
  const { list, devices, nodes } = data;
  const supported = nodes?.supported !== false;
  const known = nodes?.supported ? nodes.nodes : null;
  const blocks = useRows(list?.items);
  const shownBlocks = useShortList(blocks.rows, true);
  const shownDevices = useShortList(devices?.items ?? [], true);

  useEffect(() => {
    if (!toast) {
      return undefined;
    }
    const timer = window.setTimeout(() => setToast(null), 4000);
    return () => window.clearTimeout(timer);
  }, [toast]);

  const done = (text: string | null) => {
    setOpen(null);
    setToast(text);
  };

  const blockItem = (block: Block) => {
    const key = `lift${block.id}`;
    const term = termText(block.until);
    const waiting = waitingText(block, known);
    return (
      <li key={block.id} className="pt-pitem">
        <span className="pt-plink">
          <span className="pt-addr pt-strong">{block.address}</span>
          {block.reason ? <span>{block.reason}</span> : null}
          <span className="hp-note">
            {term.main}, {term.note}
          </span>
          <span className="hp-note">
            {placeText(block, known)}
            {list ? `. Кого задевает: ${clientsText(block.clients, list.sources).toLowerCase()}` : ''}
          </span>
          {waiting ? <span className="hp-note pt-warn">{waiting}</span> : null}
          <span className="hp-note muted">{authorText(block.by, block.created_at)}</span>
        </span>
        {work.asking === key ? (
          <Ask phone work={work} title="Снять блокировку?" action="Снять" busyText="Снимаем…" onYes={() => void work.run(() => data.lift(block.id), (text) => setToast(String(text)))}>
            С этого адреса снова можно будет подключиться.
          </Ask>
        ) : writable ? (
          <button type="button" className="hp-pill pt-pbtn" aria-label={`Снять блокировку с адреса ${block.address}`} onClick={() => work.ask(key)}>
            <span>Снять</span>
          </button>
        ) : null}
      </li>
    );
  };

  const deviceItem = (device: BannedDevice) => {
    const change = `change${device.id}`;
    const remove = `remove${device.id}`;
    const name = deviceName(device.title);
    return (
      <li key={device.id} className="pt-pitem">
        <span className="pt-plink">
          <span className="hp-title">{name}</span>
          <span className="hp-note muted">
            HWID <span className="pt-code-in">{shortHwid(device.hwid)}</span>
          </span>
          <span className="pt-strong">{actionText(device.action)}</span>
          {device.reason ? <span>{device.reason}</span> : null}
          <Holders device={device} />
          <span className="hp-note muted">{authorText(device.by, device.created_at)}</span>
        </span>
        {work.asking === change ? <ActionForm phone device={device} data={data} work={work} onDone={setToast} /> : null}
        {work.asking === remove ? (
          <Ask phone work={work} title="Убрать устройство из списка?" action="Убрать" busyText="Убираем…" onYes={() => void work.run(() => data.removeDevice(device.id), (text) => setToast(String(text)))}>
            {removeText(device)}
          </Ask>
        ) : null}
        {writable && work.asking !== change && work.asking !== remove ? (
          <span className="pt-pbtns">
            <button type="button" className="hp-pill" aria-label={`Изменить, что делать с устройством ${name}`} onClick={() => work.ask(change)}>
              <span>Изменить</span>
            </button>
            <button type="button" className="hp-pill" aria-label={`Убрать устройство ${name} из списка`} onClick={() => work.ask(remove)}>
              <span>Убрать</span>
            </button>
          </span>
        ) : null}
      </li>
    );
  };

  return (
    <div className="hp pt-phone">
      <PhoneHeader title="Блокировки" back={{ to: '/admin/clients', label: 'Все клиенты' }} />
      <ClientsTabs />
      {data.off ? <ModuleOff module="blocks" name="Блокировки" phone /> : null}
      {data.error && !data.off ? (
        <p className="hp-quiet hp-card" role="alert">
          <span className="err">{data.error}</span>
        </p>
      ) : null}
      {open === 'address' ? (
        <AddressForm phone data={data} onDone={done} />
      ) : writable && supported && !data.off ? (
        <button type="button" className="pr-padd press" onClick={() => setOpen('address')}>
          Заблокировать адрес
        </button>
      ) : null}

      {data.off ? null : (
        <section className="hp-group" aria-labelledby="bl-pa-h">
          <h2 id="bl-pa-h" className="hp-h2">
            IP-адреса
          </h2>
          {nodes && !nodes.supported ? <p className="hp-quiet hp-card">{OLD_REMNAWAVE}</p> : null}
          {data.nodesError ? (
            <p className="hp-quiet hp-card">
              <span className="err">{data.nodesError}</span>{' '}
              <button type="button" className="hp-pill pt-pbtn" onClick={() => void data.loadNodes()}>
                <span>Повторить</span>
              </button>
            </p>
          ) : null}
          {list === null && !data.error ? <p className="hp-quiet hp-card">Загружаем список…</p> : null}
          {list !== null && list.items.length === 0 ? <p className="hp-quiet hp-card">Заблокированных адресов нет</p> : null}
          {list?.items.length ? (
            <ul className="hp-card hp-list np-ul" aria-label="Заблокированные адреса">
              {shownBlocks.rows.map(blockItem)}
            </ul>
          ) : null}
          {shownBlocks.rest ? (
            <button type="button" className="pr-padd press" onClick={shownBlocks.showAll}>
              Показать ещё {shownBlocks.rest}
            </button>
          ) : blocks.more ? (
            <button type="button" className="pr-padd press" onClick={blocks.showMore}>
              Показать ещё
            </button>
          ) : null}
        </section>
      )}

      {data.off ? null : (
        <section className="hp-group" aria-labelledby="bl-pd-h">
          <h2 id="bl-pd-h" className="hp-h2">
            Устройства
          </h2>
          <p className="pt-plead">{DEVICES_LEAD}</p>
          {devices === null && !data.error ? <p className="hp-quiet hp-card">Загружаем список…</p> : null}
          {devices !== null && devices.items.length === 0 ? <p className="hp-quiet hp-card">{DEVICES_EMPTY}</p> : null}
          {devices?.items.length ? (
            <ul className="hp-card hp-list np-ul" aria-label="Устройства">
              {shownDevices.rows.map(deviceItem)}
            </ul>
          ) : null}
          {shownDevices.rest ? (
            <button type="button" className="pr-padd press" onClick={shownDevices.showAll}>
              Показать все, ещё {shownDevices.rest}
            </button>
          ) : null}
          {open === 'device' ? (
            <DeviceForm phone data={data} onDone={done} />
          ) : writable ? (
            <button type="button" className="pr-padd press" onClick={() => setOpen('device')}>
              Добавить устройство
            </button>
          ) : null}
          {devices ? (
            <div className="hp-card hp-list">
              <AlertRow id="bl-palert" alert={devices.alert} note={ALERT_NOTE} onSet={data.alert} />
            </div>
          ) : null}
          <p className="pt-plead">
            <Keep />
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
