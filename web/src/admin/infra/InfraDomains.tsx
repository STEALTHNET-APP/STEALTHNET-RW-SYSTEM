import { useCallback, useEffect, useState, type FormEvent } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { usePhone } from '../../lib/media';
import { shortList } from '../../lib/shortList';
import { useSession } from '../session';
import { failText } from './hosts';
import { InfraHead } from './InfraHead';
import {
  addressText,
  certificates,
  certificateText,
  leftText,
  needsCare,
  placesText,
  registrations,
  registrationText,
  roundText,
  summaryText,
  tone,
  untilText,
  type DomainRegistration,
  type DomainsStatus,
  type DomainTarget,
} from './domains';
import '../form.css';
import './infra.css';
import './domains.css';

const BASE = '/api/admin/m/domains';

export function InfraDomains() {
  const { me } = useSession();
  if (!(me.modules ?? []).includes('domains')) {
    return (
      <div className="inf">
        <InfraHead current="domains" />
        <section className="inf-card">
          <p className="inf-empty dm-off">
            Модуль «Домены и сертификаты» выключен.{' '}
            <Link className="link" to="/admin/modules/domains">
              Включить в «Модулях»
            </Link>
          </p>
        </section>
      </div>
    );
  }
  return <DomainsPage />;
}

function DomainsPage() {
  const [data, setData] = useState<DomainsStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [address, setAddress] = useState('');
  const [addError, setAddError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setData(await api<DomainsStatus>(`${BASE}/status`));
      setError(null);
    } catch (err) {
      setError(failText(err, 'Список доменов не загрузился'));
    }
  }, []);

  const pending = data ? data.round.running || data.round.waiting : false;

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    const timer = window.setInterval(() => void load(), pending ? 5_000 : 60_000);
    return () => window.clearInterval(timer);
  }, [load, pending]);

  const send = async (key: string, path: string, body: object, done: string) => {
    setBusy(key);
    setNote(null);
    try {
      setData(await api<DomainsStatus>(`${BASE}${path}`, { method: 'POST', body }));
      setNote(done);
    } catch (err) {
      setNote(failText(err, 'Не получилось сохранить'));
    } finally {
      setBusy(null);
    }
  };

  const check = async () => {
    setBusy('check');
    setNote(null);
    try {
      await api(`${BASE}/check`, { method: 'POST', body: {} });
      await load();
    } catch (err) {
      setNote(failText(err, 'Проверка не запустилась'));
    } finally {
      setBusy(null);
    }
  };

  const add = async (event: FormEvent) => {
    event.preventDefault();
    const raw = address.trim();
    if (!raw) {
      setAddError('Впишите домен, например example.com');
      return;
    }
    setBusy('add');
    setAddError(null);
    setNote(null);
    try {
      setData(await api<DomainsStatus>(`${BASE}/domains`, { method: 'POST', body: { address: raw } }));
      setAddress('');
      setNote('Домен добавлен, проверка начнётся в течение минуты');
    } catch (err) {
      setAddError(failText(err, 'Домен не добавился'));
    } finally {
      setBusy(null);
    }
  };

  const drop = (target: DomainTarget) =>
    target.manual
      ? void send(`drop:${target.name}:${target.port}`, '/domains/remove', { name: target.name, port: target.port }, `${addressText(target)} убран из проверки`)
      : void send(`drop:${target.name}:${target.port}`, '/hidden', { name: target.name }, `${target.shown} скрыт: панель не проверяет его и не присылает о нём уведомлений`);

  const hide = (item: DomainRegistration) =>
    void send(
      `hide:${item.domain}`,
      '/hidden',
      { name: item.domain },
      `${item.shown} скрыт вместе со всеми адресами на нём: панель не проверяет их и не присылает о них уведомлений`,
    );

  const now = data ? Date.parse(data.now) : Date.now();

  return (
    <div className="inf">
      <InfraHead
        current="domains"
        action={
          <button type="button" className="btn-main btn" onClick={() => void check()} disabled={!data || pending || busy !== null}>
            {pending ? 'Проверяем…' : 'Проверить сейчас'}
          </button>
        }
      />
      <p className="muted">
        Раз в сутки панель сама проверяет TLS-сертификаты и сроки регистрации доменов: панели и сайта, подписки, Remnawave и её хостов. Если
        срок подходит к концу, в{' '}
        <Link className="link" to="/admin/settings/alerts">
          группу уведомлений
        </Link>{' '}
        придёт сообщение{data ? ` за ${data.soon} и за ${data.urgent} ${data.urgent === 1 ? 'день' : 'дня'}` : ''}.
      </p>

      <div className="inf-col" style={{ gap: 10 }}>
        <p className="inf-summary" aria-live="polite">
          {summaryText(data, error)}
        </p>
        {data ? <p className="cap muted">{roundText(data.round)}</p> : null}
        {data?.round.problem ? (
          <p className="cap dm-warn" role="status">
            Список собран не полностью: {data.round.problem}
          </p>
        ) : null}
        {note ? (
          <p role="status" className="cap" style={{ color: 'var(--ink-2)' }}>
            {note}
          </p>
        ) : null}
        {error && data ? (
          <p className="err" role="alert">
            {error}
          </p>
        ) : null}
      </div>

      {data && data.targets.length > 0 ? <Lists data={data} now={now} busy={busy} onDrop={drop} onHide={hide} /> : null}

      {data && data.targets.length === 0 ? (
        <section className="inf-card">
          <p className="inf-empty">Доменов пока нет: укажите адрес панели в настройках или подключите Remnawave. Свой домен можно добавить ниже.</p>
        </section>
      ) : null}

      {data ? (
        <section className="inf-card" aria-labelledby="dm-own-h">
          <div className="dm-pad">
            <div className="inf-col" style={{ gap: 2 }}>
              <h2 id="dm-own-h" className="inf-h2">
                Добавить домен
              </h2>
              <span className="muted">Если домена нет в списке, например лендинг на другом сервере. Порт, если не 443, — через двоеточие.</span>
            </div>
            <form className="dm-add" onSubmit={(e) => void add(e)} noValidate>
              <label htmlFor="dm-address" className="sr-only">
                Домен
              </label>
              <input
                id="dm-address"
                className="field mono"
                value={address}
                maxLength={260}
                autoCapitalize="off"
                autoCorrect="off"
                spellCheck={false}
                placeholder="shop.example.com:8443"
                onChange={(e) => {
                  setAddress(e.target.value);
                  setAddError(null);
                }}
                aria-invalid={addError ? true : undefined}
                aria-describedby={addError ? 'dm-address-err' : undefined}
                disabled={busy === 'add'}
              />
              <button type="submit" className="btn-line hov" disabled={busy !== null}>
                Добавить
              </button>
            </form>
            {addError ? (
              <p id="dm-address-err" className="err" role="alert">
                {addError}
              </p>
            ) : null}
          </div>
          {data.hidden.length ? (
            <div className="dm-pad dm-hidden">
              <div className="inf-col" style={{ gap: 2 }}>
                <h2 className="inf-h2">Скрытые</h2>
                <span className="muted">Панель не проверяет эти домены и их поддомены и не присылает о них уведомлений</span>
              </div>
              <ul>
                {data.hidden.map((item) => (
                  <li key={item.name}>
                    <span className="dm-name">{item.shown}</span>
                    <button
                      type="button"
                      className="b36 hov"
                      onClick={() => void send(`show:${item.name}`, '/hidden/remove', { name: item.name }, `${item.shown} снова проверяется`)}
                      disabled={busy !== null}
                      aria-label={`Вернуть ${item.shown} в проверку`}
                    >
                      Вернуть
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          ) : null}
        </section>
      ) : null}
    </div>
  );
}

type ListProps = {
  data: DomainsStatus;
  now: number;
  busy: string | null;
  onDrop: (target: DomainTarget) => void;
  onHide: (item: DomainRegistration) => void;
};

function Head({ columns }: { columns: [string, string, string, string] }) {
  return (
    <div role="row" className="dm-row head">
      {columns.map((label) => (
        <span key={label} role="columnheader">
          {label}
        </span>
      ))}
      <span role="columnheader">
        <span className="sr-only">Действия</span>
      </span>
    </div>
  );
}

function CertRow({ target, now, busy, onDrop }: { target: DomainTarget; now: number; busy: string | null; onDrop: (target: DomainTarget) => void }) {
  const key = `drop:${target.name}:${target.port}`;
  return (
    <div role="row" className="dm-row">
      <span role="cell" className="inf-col dm-cell-name">
        <strong className="dm-name">{addressText(target)}</strong>
        {target.address ? <span className="inf-sub mono dm-break">адрес {target.address}</span> : null}
      </span>
      <span role="cell" className="dm-place hs-ink2">
        {placesText(target)}
      </span>
      <span role="cell" className="inf-col dm-until">
        <span>{untilText(target.not_after)}</span>
        {target.not_after ? <span className="inf-sub">{leftText(target.not_after, now)}</span> : null}
      </span>
      <span role="cell" className="inf-col dm-cell-state">
        <span className={`dm-state ${tone(target.state)}`}>{certificateText(target, now)}</span>
        {target.problem ? <span className="inf-sub dm-break">{target.problem}</span> : target.issuer ? <span className="inf-sub">{target.issuer}</span> : null}
      </span>
      <span role="cell" className="hs-act dm-act">
        <button
          type="button"
          className="b36 hov"
          onClick={() => onDrop(target)}
          disabled={busy !== null}
          aria-label={target.manual ? `Убрать ${addressText(target)} из проверки` : `Скрыть ${target.shown}`}
        >
          {busy === key ? '…' : target.manual ? 'Убрать' : 'Скрыть'}
        </button>
      </span>
    </div>
  );
}

function Lists({ data, now, busy, onDrop, onHide }: ListProps) {
  const phone = usePhone();
  const [whole, setWhole] = useState(false);
  const all = certificates(data);
  const certs = phone && !whole ? shortList(all, (c) => needsCare(c.state)) : all;
  const regs = registrations(data);
  return (
    <>
      {certs.length ? (
        <section className="inf-card" aria-labelledby="dm-certs-h">
          <div className="hs-bar">
            <h2 id="dm-certs-h" className="inf-h2">
              Сертификаты
            </h2>
            <span className="muted">Сначала те, что требуют внимания</span>
          </div>
          <div className="inf-scroll">
            <div role="table" aria-labelledby="dm-certs-h" className="dm-table">
              <Head columns={['Адрес', 'Где используется', 'Действует до', 'Состояние']} />
              {certs.map((target) => (
                <CertRow key={`${target.name}:${target.port}:${target.address ?? ''}`} target={target} now={now} busy={busy} onDrop={onDrop} />
              ))}
            </div>
          </div>
          {certs.length < all.length ? (
            <button type="button" className="bl-add fin-addrow" onClick={() => setWhole(true)}>
              Показать все, ещё {all.length - certs.length}
            </button>
          ) : null}
        </section>
      ) : null}
      {regs.length ? (
        <section className="inf-card" aria-labelledby="dm-regs-h">
          <div className="hs-bar">
            <h2 id="dm-regs-h" className="inf-h2">
              Регистрация доменов
            </h2>
            <span className="muted">Срок оплаты у регистратора</span>
          </div>
          <div className="inf-scroll">
            <div role="table" aria-labelledby="dm-regs-h" className="dm-table">
              <Head columns={['Домен', 'Регистратор', 'Оплачен до', 'Состояние']} />
              {regs.map((item) => (
                <RegRow key={item.domain} item={item} now={now} busy={busy} onHide={onHide} />
              ))}
            </div>
          </div>
        </section>
      ) : null}
    </>
  );
}

function RegRow({ item, now, busy, onHide }: { item: DomainRegistration; now: number; busy: string | null; onHide: (item: DomainRegistration) => void }) {
  return (
    <div role="row" className="dm-row">
      <span role="cell" className="dm-cell-name">
        <strong className="dm-name">{item.shown}</strong>
      </span>
      <span role="cell" className="inf-col dm-place">
        <span className="hs-ink2">{item.registrar ?? '—'}</span>
        {item.source ? <span className="inf-sub">{item.source === 'whois' ? 'по WHOIS' : 'по RDAP'}</span> : null}
      </span>
      <span role="cell" className="inf-col dm-until">
        <span>{untilText(item.expires_at)}</span>
        {item.expires_at ? <span className="inf-sub">{leftText(item.expires_at, now)}</span> : null}
      </span>
      <span role="cell" className="inf-col dm-cell-state">
        <span className={`dm-state ${tone(item.state)}`}>{registrationText(item, now)}</span>
        {item.problem ? <span className="inf-sub dm-break">{item.problem}</span> : null}
      </span>
      <span role="cell" className="hs-act dm-act">
        <button
          type="button"
          className="b36 hov"
          onClick={() => onHide(item)}
          disabled={busy !== null}
          aria-label={`Скрыть домен ${item.shown} вместе со всеми адресами на нём`}
        >
          {busy === `hide:${item.domain}` ? '…' : 'Скрыть'}
        </button>
      </span>
    </div>
  );
}
