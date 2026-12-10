import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { Link, useParams } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { count, days, groupDigits } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { Avatar } from '../Avatar';
import { ConfirmDialog, Dialog } from '../client/dialogs';
import { personName } from '../home/model';
import { PhoneHeader } from '../phone';
import { NoAccess } from '../promo/Promo';
import { contactLine } from '../referral/model';
import { useSession } from '../session';
import {
  addressWhen,
  ANTISHARE,
  ANTISHARE_PAGE,
  caseLine,
  closeHours,
  DAY_HOURS,
  decisionText,
  doneLine,
  heldText,
  heldUntil,
  ipsText,
  limitOf,
  mainReason,
  networkName,
  networkNote,
  pointsText,
  rangeLabel,
  spansOf,
  subscriptionLine,
  unusedNote,
  WARN_TEXT,
  type Address,
  type CaseDetails,
  type DeviceUse,
} from './shareModel';
import { AntishareOff } from './Antishare';
import { AntishareLanes } from './AntishareLanes';
import { failText, isOff } from './model';
import { PROTECT_CLOSED, seesProtect } from './sections';
import '../form.css';
import '../promo/promo.css';
import '../referral/referral.css';
import '../home/phone.css';
import '../client/client.css';
import '../client/phone.css';
import './protect.css';
import './antishare.css';

const POLL_MS = 60_000;
const TEXT_MAX = 3500;

type Asking = 'warn' | 'drop' | 'dismiss';

function useCase(id: string) {
  const [hours, setHours] = useState(DAY_HOURS);
  const [close, setClose] = useState(true);
  const [data, setData] = useState<CaseDetails | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [off, setOff] = useState(false);
  const turn = useRef(0);
  const settled = useRef(false);

  const load = useCallback(async () => {
    const mine = (turn.current += 1);
    try {
      const found = await api<CaseDetails>(`${ANTISHARE}/cases/${id}?hours=${hours}`);
      if (mine === turn.current) {
        const enough = settled.current ? hours : (closeHours(found) ?? hours);
        settled.current = true;
        setOff(false);
        setError(null);
        if (enough === hours) {
          setData(found);
        } else {
          setHours(enough);
        }
      }
    } catch (err) {
      if (mine === turn.current) {
        setOff(isOff(err));
        const gone = err instanceof ApiError && (err.status === 404 || err.status === 400);
        if (gone) {
          setData(null);
        }
        setError(gone ? 'Такого подозрения нет: возможно, подписку удалили или признаки больше не подтверждаются' : failText(err, 'Улики не загрузились'));
      }
    }
  }, [id, hours]);

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') {
        void load();
      }
    }, POLL_MS);
    return () => window.clearInterval(timer);
  }, [load]);

  const spot = data ? closeHours(data) : null;
  const show = (next: number, near = false) => {
    setClose(near);
    setHours(next);
  };

  return { data, error, off, hours, spot, close: close && spot !== null, show, load };
}

export function AntishareCase() {
  const { id = '' } = useParams();
  const { can } = useSession();
  return seesProtect(can) ? <CasePage key={id} id={id} /> : <NoAccess title="Анти-шаринг" text={PROTECT_CLOSED} />;
}

function CasePage({ id }: { id: string }) {
  const phone = usePhone();
  const { can } = useSession();
  const found = useCase(id);
  const [asking, setAsking] = useState<Asking | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const { data, load } = found;

  if (!data) {
    const body = found.off ? (
      <AntishareOff phone={phone} />
    ) : found.error ? (
      <p className={phone ? 'hp-quiet hp-card' : undefined} role="alert">
        <span className="err">{found.error}</span>
      </p>
    ) : (
      <p className={phone ? 'hp-quiet hp-card' : 'muted'}>Загружаем…</p>
    );
    return phone ? (
      <div className="hp pt-phone">
        <PhoneTop />
        {body}
      </div>
    ) : (
      <div className="cc">
        <Back />
        {body}
      </div>
    );
  }

  const done = async (text: string) => {
    setAsking(null);
    setNotice(text);
    await load();
  };

  const act = async (path: string, text: string) => {
    setBusy(true);
    try {
      await api(`${ANTISHARE}/${path}`, { method: 'POST', body: {} });
      await done(text);
    } catch (err) {
      setNotice(failText(err, 'Не получилось'));
    } finally {
      setBusy(false);
    }
  };

  const writable = can('clients_write');
  const open = data.decision === null;
  const held = heldUntil(data);
  const buttons: Array<{ key: Asking; text: string }> = [];
  if (writable && open) {
    buttons.push({ key: 'warn', text: 'Предупредить' });
  }
  if (writable && (open || data.decision === 'warned' || data.decision === 'measured')) {
    if (!held) {
      buttons.push({ key: 'drop', text: 'Сбросить подключения' });
    }
    buttons.push({ key: 'dismiss', text: 'Это не нарушение' });
  }
  const back: BackButton | null = !writable
    ? null
    : held && data.measure
      ? { text: 'Вернуть доступ', busy: 'Возвращаем…', run: () => void act(`measures/${data.measure?.id}/lift`, 'Доступ вернулся') }
      : open
        ? null
        : { text: 'Вернуть в список', busy: 'Возвращаем…', run: () => void act(`cases/${data.subscription_id}/reopen`, 'Подписка снова проверяется') };

  const dialog =
    asking === 'warn' ? (
      <WarnDialog data={data} onClose={() => setAsking(null)} onDone={() => void done('Сообщение отправлено')} />
    ) : asking === 'drop' ? (
      <ConfirmDialog
        title="Сбросить подключения?"
        text="Все устройства с этой подпиской отключатся. Доступ останется: приложения смогут подключиться снова."
        confirm="Сбросить"
        run={async () => {
          await api(`${ANTISHARE}/cases/${data.subscription_id}/drop`, { method: 'POST', body: {} });
          await done('Подключения сброшены');
        }}
        onClose={() => setAsking(null)}
      />
    ) : asking === 'dismiss' ? (
      <DismissDialog data={data} onClose={() => setAsking(null)} onDone={(text) => void done(text)} />
    ) : null;

  const props: ViewProps = { found, data, buttons, ask: setAsking, notice, hideNotice: () => setNotice(null), back, busy };
  return (
    <>
      {phone ? <CasePhone {...props} /> : <CaseDesk {...props} />}
      {dialog}
    </>
  );
}

type BackButton = { text: string; busy: string; run: () => void };

type ViewProps = {
  found: ReturnType<typeof useCase>;
  data: CaseDetails;
  buttons: Array<{ key: Asking; text: string }>;
  ask: (what: Asking) => void;
  notice: string | null;
  hideNotice: () => void;
  back: BackButton | null;
  busy: boolean;
};

function Back() {
  return (
    <Link to={ANTISHARE_PAGE} className="cc-back">
      <Icon name="chevron-left" size={16} stroke={2} />
      Анти-шаринг
    </Link>
  );
}

function PhoneTop() {
  return <PhoneHeader title="Анти-шаринг" back={{ to: ANTISHARE_PAGE, label: 'Анти-шаринг' }} center />;
}

function Subline({ data }: { data: CaseDetails }) {
  const name = personName(data.client, data.client_id);
  const contact = contactLine(data.client);
  const line = [contact === name ? null : contact, subscriptionLine(data)].filter(Boolean).join(', ');
  return (
    <>
      {line}.{' '}
      <Link to={`/admin/clients/${data.client_id}`} className="pr-inline-link">
        Открыть карточку
      </Link>
    </>
  );
}

function Decided({ data, back, busy, phone = false }: { data: CaseDetails; back: BackButton | null; busy: boolean; phone?: boolean }) {
  const held = heldUntil(data);
  if (data.decision === null && !held) {
    return null;
  }
  const { title, note } = held ? { title: 'Панель выключила подписку', note: heldText(held) } : decisionText(data);
  return (
    <div className={phone ? 'hp-card as-pnote as-pheld' : 'cc-note'}>
      <span className={phone ? undefined : 'cc-note-text wide'}>
        <strong>{title}</strong>
        {note ? `, ${note}` : ''}.
      </span>
      {back ? (
        <button type="button" className={phone ? 'hp-pill press' : 'b34 on-surface'} onClick={back.run} disabled={busy}>
          <span>{busy ? back.busy : back.text}</span>
        </button>
      ) : null}
    </div>
  );
}

function Range({ found, data }: { found: ViewProps['found']; data: CaseDetails }) {
  const { spot } = found;
  return (
    <div role="group" aria-label="За какое время" className="segs">
      {spot === null ? null : (
        <button type="button" aria-pressed={found.close} onClick={() => found.show(spot, true)}>
          Нарушение
        </button>
      )}
      {spansOf(data).map((choice) => (
        <button key={choice.hours} type="button" aria-pressed={!found.close && found.hours === choice.hours} onClick={() => found.show(choice.hours)}>
          {rangeLabel(choice.days)}
        </button>
      ))}
    </div>
  );
}

function Timeline({ found, data, phone = false }: { found: ViewProps['found']; data: CaseDetails; phone?: boolean }) {
  if (data.evidence.lanes.length === 0) {
    return <p className="muted as-none">За это время клиент не подключался или адреса уже удалены: они хранятся {days(data.keep_days)}.</p>;
  }
  return <AntishareLanes evidence={data.evidence} limit={limitOf(data)} close={found.close} phone={phone} />;
}

function Ips({ address }: { address: Address }) {
  const [open, setOpen] = useState(false);
  if (address.ips.length === 1) {
    return <span className="as-ip">{address.ips[0]}</span>;
  }
  return (
    <span className="as-ips">
      <button type="button" className="as-link" aria-expanded={open} onClick={() => setOpen(!open)}>
        {ipsText(address.ips)}
      </button>
      {open
        ? address.ips.map((ip) => (
            <span key={ip} className="as-ip">
              {ip}
            </span>
          ))
        : null}
    </span>
  );
}

function addressKey(address: Address): string {
  return `${address.mark}${address.ips[0] ?? ''}${address.name ?? ''}`;
}

function AddressRow({ address }: { address: Address }) {
  const note = unusedNote(address);
  return (
    <div role="row" className={address.counted ? 'pt-row as-addr' : 'pt-row as-addr as-off'}>
      <span role="cell" className="pr-cell">
        <Ips address={address} />
      </span>
      <span role="cell" className="pr-cell">
        <span>{networkName(address.name, address.kind)}</span>
        <span className="pr-sub">{networkNote(address)}</span>
      </span>
      <span role="cell" className="pr-cell">
        {address.nodes.join(', ')}
      </span>
      <span role="cell" className="pr-cell">
        <span>{addressWhen(address)}</span>
        {note ? <span className="pr-sub">{note}</span> : null}
      </span>
    </div>
  );
}

function split(addresses: Address[]): [Address[], Address[]] {
  return [addresses.filter((a) => a.counted), addresses.filter((a) => !a.counted)];
}

function Addresses({ data }: { data: CaseDetails }) {
  const [counted, rest] = split(data.evidence.addresses);
  const more = data.evidence.more_addresses;
  return (
    <section className="card pr-list" aria-labelledby="as-addr-h">
      <div className="pr-top">
        <h2 id="as-addr-h" className="section-title">
          Адреса
        </h2>
        <span className="pr-sub">Хранятся {days(data.keep_days)}</span>
      </div>
      {counted.length + rest.length === 0 ? <p className="muted pr-pad">За это время адресов нет</p> : null}
      {counted.length + rest.length ? (
        <div role="table" aria-label="Адреса клиента">
          <div role="row" className="sr-only">
            <span role="columnheader">Адрес</span>
            <span role="columnheader">Сеть</span>
            <span role="columnheader">Нода</span>
            <span role="columnheader">Когда</span>
          </div>
          {counted.map((address) => (
            <AddressRow key={addressKey(address)} address={address} />
          ))}
          {rest.length ? (
            <div role="row" className="as-sub">
              <span role="cell">Не в счёт</span>
            </div>
          ) : null}
          {rest.map((address) => (
            <AddressRow key={addressKey(address)} address={address} />
          ))}
        </div>
      ) : null}
      {more > 0 ? <p className="muted as-sub">И ещё {count(more, 'адрес', 'адреса', 'адресов')}</p> : null}
    </section>
  );
}

function Reasons({ data, phone = false }: { data: CaseDetails; phone?: boolean }) {
  const row = phone ? 'as-why phone' : 'as-why';
  if (data.reasons.length === 0) {
    return <p className={`${row} muted`}>Сейчас признаков нет</p>;
  }
  return (
    <>
      {data.reasons.map((reason) => (
        <div key={reason.kind} className={row}>
          <span>{pointsText(reason)}</span>
          <b>{reason.points}</b>
        </div>
      ))}
      {data.reasons.length > 1 ? <p className={`${row} muted`}>Признаки усиливают друг друга, но больше 100 не бывает</p> : null}
    </>
  );
}

function Devices({ devices, phone = false }: { devices: DeviceUse[]; phone?: boolean }) {
  return devices.map((device, index) => (
    <div key={`${device.name ?? ''}${device.owners[0]?.client_id ?? index}`} className={phone ? 'as-dev phone' : 'as-dev'}>
      <span className="pt-strong">{device.name ?? 'Устройство без названия'}</span>
      <span className="pr-sub">
        Совпали HWID {device.hwid ? <span className="pt-code-in">{device.hwid}</span> : null} и домашний IP
      </span>
      <ul>
        {device.owners.map((owner) => (
          <li key={owner.client_id}>
            <Link to={`/admin/clients/${owner.client_id}`} className="pr-inline-link">
              {personName(owner.client, owner.client_id)}
            </Link>
            {owner.active ? null : <span className="muted">, подписка закончилась</span>}
          </li>
        ))}
      </ul>
    </div>
  ));
}

function CaseDesk({ found, data, buttons, ask, notice, hideNotice, back, busy }: ViewProps) {
  const name = personName(data.client, data.client_id);
  const past = doneLine(data);
  return (
    <div className="cc">
      <Back />
      <header className="cc-head">
        <Avatar id={data.client_id} name={name} className="cc-ava" />
        <div className="cc-who">
          <h1 className="cc-name">{name}</h1>
          <span className="muted">
            <Subline data={data} />
          </span>
        </div>
        {buttons.length ? (
          <div className="cc-btns" style={{ gap: 8 }}>
            {buttons.map((button) => (
              <button key={button.key} type="button" className={button.key === 'warn' ? 'btn-main btn' : 'b44 hov'} onClick={() => ask(button.key)}>
                {button.text}
              </button>
            ))}
          </div>
        ) : null}
      </header>
      {notice ? (
        <div role="status" className="cc-note">
          <span className="cc-note-text wide">{notice}</span>
          <button type="button" className="b34 on-surface" onClick={hideNotice}>
            Скрыть
          </button>
        </div>
      ) : null}
      <Decided data={data} back={back} busy={busy} />
      {found.error ? (
        <p className="err" role="alert">
          {found.error}
        </p>
      ) : null}
      <section className="card as-case" aria-labelledby="as-case-h">
        <div className="as-case-top">
          <div>
            <h2 id="as-case-h">{mainReason(data)}</h2>
            <p>{caseLine(data)}</p>
            {past ? <p>{past}</p> : null}
          </div>
          <Range found={found} data={data} />
        </div>
        {data.networks_ready ? null : <p className="muted">Справочник сетей ещё загружается: страна и оператор появятся позже.</p>}
        <Timeline found={found} data={data} />
      </section>
      <div className="as-cols">
        <Addresses data={data} />
        <div className="cc-col as-side">
          <section className="card pr-list" aria-labelledby="as-why-h">
            <div className="pr-top">
              <h2 id="as-why-h" className="section-title">
                Балл {data.score}
              </h2>
            </div>
            <Reasons data={data} />
          </section>
          {data.devices.length ? (
            <section className="card pr-list" aria-labelledby="as-dev-h">
              <div className="pr-top">
                <h2 id="as-dev-h" className="section-title">
                  Те же устройства у других
                </h2>
              </div>
              <Devices devices={data.devices} />
            </section>
          ) : null}
        </div>
      </div>
    </div>
  );
}

function PhoneAddress({ address }: { address: Address }) {
  const note = unusedNote(address);
  return (
    <li className={address.counted ? 'as-paddr' : 'as-paddr as-off'}>
      <Ips address={address} />
      <span className="hp-note">
        {[networkName(address.name, address.kind), networkNote(address)].filter(Boolean).join('. ')}
      </span>
      <span className="hp-note muted">{[addressWhen(address), address.nodes.join(', '), note].filter(Boolean).join(' · ')}</span>
    </li>
  );
}

function PhoneGroup({ id, title, children }: { id: string; title: string; children: ReactNode }) {
  return (
    <section className="hp-group" aria-labelledby={id}>
      <h2 id={id} className="hp-h2">
        {title}
      </h2>
      {children}
    </section>
  );
}

function CasePhone({ found, data, buttons, ask, notice, hideNotice, back, busy }: ViewProps) {
  const name = personName(data.client, data.client_id);
  const past = doneLine(data);
  const [counted, rest] = split(data.evidence.addresses);
  const more = data.evidence.more_addresses;
  return (
    <div className="hp pt-phone">
      <PhoneTop />
      <div className="pc-who as-pwho">
        <Avatar id={data.client_id} name={name} className="pc-ava" />
        <span className="pc-who-text">
          <h1 className="pc-name">{name}</h1>
          <span className="pc-muted">
            <Subline data={data} />
          </span>
        </span>
      </div>
      {buttons.length ? (
        <div className="as-pacts">
          {buttons.map((button) => (
            <button key={button.key} type="button" className={button.key === 'warn' ? 'pc-main press' : 'pc-second press'} onClick={() => ask(button.key)}>
              {button.text}
            </button>
          ))}
        </div>
      ) : null}
      {notice ? (
        <div role="status" className="hp-card as-pnote">
          <span>{notice}</span>
          <button type="button" className="hp-pill press" onClick={hideNotice}>
            <span>Скрыть</span>
          </button>
        </div>
      ) : null}
      <Decided data={data} back={back} busy={busy} phone />
      {found.error ? (
        <p className="hp-quiet hp-card" role="alert">
          <span className="err">{found.error}</span>
        </p>
      ) : null}
      <section className="hp-card as-pcase" aria-labelledby="as-case-h">
        <h2 id="as-case-h">{mainReason(data)}</h2>
        <p>{caseLine(data)}</p>
        {past ? <p>{past}</p> : null}
        <Range found={found} data={data} />
        <Timeline found={found} data={data} phone />
      </section>
      <PhoneGroup id="as-why-h" title={`Балл ${data.score}`}>
        <div className="hp-card hp-list">
          <Reasons data={data} phone />
        </div>
      </PhoneGroup>
      {data.devices.length ? (
        <PhoneGroup id="as-dev-h" title="Те же устройства у других">
          <div className="hp-card hp-list">
            <Devices devices={data.devices} phone />
          </div>
        </PhoneGroup>
      ) : null}
      {counted.length ? (
        <PhoneGroup id="as-addr-h" title="Адреса">
          <ul className="hp-card hp-list np-ul">
            {counted.map((address) => (
              <PhoneAddress key={addressKey(address)} address={address} />
            ))}
          </ul>
        </PhoneGroup>
      ) : null}
      {rest.length ? (
        <PhoneGroup id="as-rest-h" title="Адреса не в счёт">
          <ul className="hp-card hp-list np-ul">
            {rest.map((address) => (
              <PhoneAddress key={addressKey(address)} address={address} />
            ))}
          </ul>
        </PhoneGroup>
      ) : null}
      {counted.length + rest.length ? (
        <p className="hp-quiet">
          {more > 0 ? `И ещё ${count(more, 'адрес', 'адреса', 'адресов')}. ` : ''}Адреса хранятся {days(data.keep_days)}.
        </p>
      ) : null}
    </div>
  );
}

function WarnDialog({ data, onClose, onDone }: { data: CaseDetails; onClose: () => void; onDone: () => void }) {
  const [text, setText] = useState(WARN_TEXT);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const field = useId();
  const reachable = !!data.client?.telegram_id;
  const send = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(`${ANTISHARE}/cases/${data.subscription_id}/warn`, { method: 'POST', body: { text: text.trim() } });
      onDone();
    } catch (err) {
      setError(failText(err, 'Не отправилось'));
      setBusy(false);
    }
  };
  return (
    <Dialog title="Предупредить клиента" busy={busy} onClose={onClose} wide>
      {reachable ? (
        <div className="field-row">
          <label htmlFor={field}>Сообщение придёт от бота</label>
          <textarea id={field} className="field" rows={7} maxLength={TEXT_MAX} value={text} onChange={(event) => setText(event.target.value)} disabled={busy} />
          <span className="cap">
            {groupDigits(text.trim().length)} из {groupDigits(TEXT_MAX)} символов. Подписка уйдёт в «Разобраны» и вернётся через сутки, если ничего не изменится.
          </span>
        </div>
      ) : (
        <p className="muted">У клиента нет Telegram: написать можно только тем, кто пришёл через бота.</p>
      )}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        {reachable ? (
          <button type="button" className="btn-main btn" onClick={() => void send()} disabled={busy || !text.trim()}>
            {busy ? 'Отправляем…' : 'Отправить'}
          </button>
        ) : null}
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          {reachable ? 'Отменить' : 'Понятно'}
        </button>
      </div>
    </Dialog>
  );
}

type Quiet = '7' | '30' | 'always';

const QUIET: Array<{ key: Quiet; title: string; note: string; done: string }> = [
  { key: '7', title: 'Не показывать 7 дней', note: 'Потом подписка вернётся, если признаки появятся снова', done: 'Подписка убрана из списка на 7 дней' },
  { key: '30', title: 'Не показывать 30 дней', note: 'То же самое, но на месяц', done: 'Подписка убрана из списка на 30 дней' },
  { key: 'always', title: 'Больше не проверять клиента', note: 'Ни одна подписка клиента не попадёт в список, пока вы не вернёте проверку', done: 'Клиент больше не проверяется' },
];

function DismissDialog({ data, onClose, onDone }: { data: CaseDetails; onClose: () => void; onDone: (text: string) => void }) {
  const [pick, setPick] = useState<Quiet>('7');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const group = useId();
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      if (pick === 'always') {
        await api(`${ANTISHARE}/skips`, { method: 'POST', body: { client_id: data.client_id } });
      } else {
        await api(`${ANTISHARE}/cases/${data.subscription_id}/dismiss`, { method: 'POST', body: { days: Number(pick) } });
      }
      onDone(QUIET.find((q) => q.key === pick)?.done ?? 'Готово');
    } catch (err) {
      setError(failText(err, 'Не получилось'));
      setBusy(false);
    }
  };
  return (
    <Dialog title="Это не нарушение" busy={busy} onClose={onClose}>
      {heldUntil(data) ? <p className="muted">Подписка сразу включится.</p> : null}
      <fieldset className="pt-modes" disabled={busy}>
        <legend className="sr-only">На сколько убрать из списка</legend>
        {QUIET.map((q) => (
          <label key={q.key} className="pt-mode">
            <input type="radio" name={group} checked={pick === q.key} onChange={() => setPick(q.key)} />
            <span>
              <span className="pt-mode-title">{q.title}</span>
              <span className="cap">{q.note}</span>
            </span>
          </label>
        ))}
      </fieldset>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions as-acts">
        <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy}>
          {busy ? 'Сохраняем…' : 'Убрать из списка'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}
