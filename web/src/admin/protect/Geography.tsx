import { useEffect, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { Flag } from '../../lib/Flag';
import { count, groupDigits } from '../../lib/format';
import { usePhone } from '../../lib/media';
import { PhoneHeader } from '../phone';
import { NoAccess } from '../promo/Promo';
import { useSession } from '../session';
import { AntishareOff } from './Antishare';
import { ClientsTabs } from './ClientsTabs';
import { GeographyMap } from './GeographyMap';
import {
  bridgeLikely,
  COUNTRIES_SHORT,
  GEOGRAPHY_LEAD,
  headText,
  hostedText,
  HOSTS_SHORT,
  lostText,
  operatorNote,
  operatorsIn,
  OPERATORS_SHORT,
  periods,
  placeName,
  settled,
  shareText,
  type Geography as Found,
  type Period,
} from './geoModel';
import { failText, isOff } from './model';
import { PROTECT_CLOSED, seesProtect } from './sections';
import { ANTISHARE } from './shareModel';
import '../promo/promo.css';
import '../referral/referral.css';
import '../home/phone.css';
import './protect.css';
import './antishare.css';
import './geography.css';

const NOT_READY = 'Справочник сетей ещё загружается: пока не видно, из каких стран и через каких операторов подключаются клиенты.';

function useGeography() {
  const [period, setPeriod] = useState<Period>('week');
  const [shown, setShown] = useState<{ period: Period; found: Found } | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  const [off, setOff] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    api<Found>(`${ANTISHARE}/geography?period=${period}`)
      .then((found) => {
        if (current) {
          setShown({ period, found });
          setPicked((code) => (found.countries.some((country) => country.code === code) ? code : null));
          setOff(false);
          setError(null);
        }
      })
      .catch((err: unknown) => {
        if (current) {
          setOff(isOff(err));
          setError(failText(err, 'География не загрузилась'));
        }
      });
    return () => {
      current = false;
    };
  }, [period]);

  const pick = (code: string) => setPicked((old) => (old === code ? null : code));

  return { period, setPeriod, shown, picked, pick, off, error };
}

type Data = ReturnType<typeof useGeography>;

export function Geography() {
  const { can } = useSession();
  return seesProtect(can) ? <GeographyView /> : <NoAccess title="География" text={PROTECT_CLOSED} />;
}

function GeographyView() {
  const phone = usePhone();
  const data = useGeography();
  return phone ? <GeographyPhone data={data} /> : <GeographyDesk data={data} />;
}

function Periods({ data, found, className }: { data: Data; found: Found; className?: string }) {
  const choices = periods(found.keep_days);
  const current = settled(data.period, found.keep_days);
  return choices.length > 1 ? (
    <div role="group" aria-label="За какое время" className={className ? `segs ${className}` : 'segs'}>
      {choices.map((choice) => (
        <button key={choice.key} type="button" aria-pressed={current === choice.key} onClick={() => data.setPeriod(choice.key)}>
          {choice.label}
        </button>
      ))}
    </div>
  ) : null;
}

function Long<T>({ items, short, more, row }: { items: T[]; short: number; more: (hidden: number) => string; row: (item: T) => ReactNode }) {
  const [open, setOpen] = useState(false);
  const hidden = items.length - short;
  return (
    <>
      <ul className={open ? 'geo-list open' : 'geo-list'}>{(open ? items : items.slice(0, short)).map(row)}</ul>
      {hidden > 0 ? (
        <button type="button" className="geo-more" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? 'Свернуть' : more(hidden)}
        </button>
      ) : null}
    </>
  );
}

function Countries({ data, found }: { data: Data; found: Found }) {
  return (
    <div className="geo-side">
      <Long
        items={found.countries}
        short={COUNTRIES_SHORT}
        more={(hidden) => `Ещё ${count(hidden, 'страна', 'страны', 'стран')}`}
        row={(country) => (
          <li key={country.code}>
            <button type="button" className="geo-row" aria-pressed={data.picked === country.code} onClick={() => data.pick(country.code)}>
              <Flag code={country.code} />
              <span className="geo-name">{placeName(country.code)}</span>
              <b>{groupDigits(country.clients)}</b>
              <span className="geo-share">{shareText(country.clients, found.clients)}</span>
            </button>
          </li>
        )}
      />
      {found.lost > 0 && found.ready ? <p className="pr-sub geo-lost">{lostText(found.lost)}</p> : null}
    </div>
  );
}

function Bar({ clients, of }: { clients: number; of: number }) {
  return (
    <span className="geo-bar" aria-hidden="true">
      <span style={{ width: `${Math.max(1, (clients / Math.max(1, of)) * 100)}%` }} />
    </span>
  );
}

function Operators({ data, found }: { data: Data; found: Found }) {
  const { picked } = data;
  const operators = operatorsIn(found, picked);
  const home = picked ?? found.countries[0]?.code ?? null;
  const whole = picked ? (found.countries.find((country) => country.code === picked)?.clients ?? 0) : found.clients;
  const longest = operators[0]?.clients ?? 0;
  return (
    <>
      <p className="pr-sub geo-sub">
        {picked ? 'Доли среди клиентов этой страны. ' : 'Клиент бывает у двух операторов сразу: дома и с телефона'}
        {picked ? (
          <button type="button" className="as-link" onClick={() => data.pick(picked)}>
            Показать все страны
          </button>
        ) : null}
      </p>
      {operators.length ? (
        <Long
          key={picked ?? ''}
          items={operators}
          short={OPERATORS_SHORT}
          more={(hidden) => `Ещё ${count(hidden, 'оператор', 'оператора', 'операторов')}`}
          row={(operator) => {
            const note = operatorNote(operator, home);
            return (
              <li key={`${operator.country ?? ''} ${operator.name}`} className="geo-op">
                <span className="geo-name">
                  {operator.name}
                  {note ? <span className="geo-note">{note}</span> : null}
                </span>
                <b>{groupDigits(operator.clients)}</b>
                <span className="geo-share">{shareText(operator.clients, whole)}</span>
                <Bar clients={operator.clients} of={longest} />
              </li>
            );
          }}
        />
      ) : (
        <p className="muted">Операторы не определились</p>
      )}
    </>
  );
}

function Hosts({ found }: { found: Found }) {
  const longest = Math.max(found.operators[0]?.clients ?? 0, found.hosts[0]?.clients ?? 0);
  return (
    <>
      <p className="pr-sub geo-sub">{hostedText(found.hosted)}</p>
      <Long
        items={found.hosts}
        short={HOSTS_SHORT}
        more={(hidden) => `Ещё ${hidden}`}
        row={(host) => (
          <li key={host.name} className="geo-op">
            <span className="geo-name">{host.name}</span>
            <b>{groupDigits(host.clients)}</b>
            <span className="geo-share">{shareText(host.clients, found.clients)}</span>
            <Bar clients={host.clients} of={longest} />
          </li>
        )}
      />
      {bridgeLikely(found) ? (
        <p className="pr-sub geo-lost">
          Если это ваш мост, впишите его адрес в{' '}
          <Link to="/admin/modules/antishare" className="pr-inline-link">
            «Свои адреса»
          </Link>
        </p>
      ) : null}
    </>
  );
}

const OPERATORS = 'Операторы';
const HOSTS = 'Хостинги и чужие VPN';

function operatorsTitle(picked: string | null): string {
  return picked ? `${OPERATORS}: ${placeName(picked)}` : OPERATORS;
}

function GeographyDesk({ data }: { data: Data }) {
  const { shown, picked } = data;
  const found = shown?.found;
  return (
    <div className="pr-page">
      <h1 className="page-title tight">Клиенты</h1>
      <ClientsTabs />
      {data.off ? (
        <AntishareOff />
      ) : (
        <>
          <p className="rf-lead as-lead">{GEOGRAPHY_LEAD}</p>
          {data.error ? (
            <p className="rf-lead" role="alert">
              <span className="err rf-err">{data.error}</span>
            </p>
          ) : null}
          {found && !found.ready ? (
            <p className="as-trouble" role="status">
              {found.problem ?? NOT_READY}
            </p>
          ) : null}
          {shown && found ? (
            <section className="card" aria-labelledby="geo-h">
              <div className="pr-top">
                <span className="pr-cell">
                  <h2 id="geo-h" className="section-title">
                    Страны
                  </h2>
                  <span className="pr-sub" aria-live="polite">
                    {headText(found, shown.period)}
                  </span>
                </span>
                <Periods data={data} found={found} />
              </div>
              {found.countries.length ? (
                <div className="geo-cols">
                  <GeographyMap countries={found.countries} clients={found.clients} picked={picked} onPick={data.pick} />
                  <Countries data={data} found={found} />
                </div>
              ) : null}
            </section>
          ) : data.error ? null : (
            <section className="card card-pad">
              <p className="muted">Загружаем…</p>
            </section>
          )}
          {found && (found.operators.length > 0 || found.hosts.length > 0) ? (
            <div className={found.operators.length && found.hosts.length ? 'geo-two' : 'geo-one'}>
              {found.operators.length ? (
                <section className="card geo-pad" aria-labelledby="geo-op-h">
                  <h2 id="geo-op-h" className="section-title">
                    {operatorsTitle(picked)}
                  </h2>
                  <Operators data={data} found={found} />
                </section>
              ) : null}
              {found.hosts.length ? (
                <section className="card geo-pad" aria-labelledby="geo-host-h">
                  <h2 id="geo-host-h" className="section-title">
                    {HOSTS}
                  </h2>
                  <Hosts found={found} />
                </section>
              ) : null}
            </div>
          ) : null}
        </>
      )}
    </div>
  );
}

function GeographyPhone({ data }: { data: Data }) {
  const { shown, picked } = data;
  const found = shown?.found;
  return (
    <div className="hp pt-phone">
      <PhoneHeader title="География" back={{ to: '/admin/clients', label: 'Все клиенты' }} center />
      {data.off ? (
        <AntishareOff phone />
      ) : (
        <>
          <p className="as-plead">{GEOGRAPHY_LEAD}</p>
          {data.error ? (
            <p className="hp-quiet hp-card" role="alert">
              <span className="err">{data.error}</span>
            </p>
          ) : null}
          {found && !found.ready ? (
            <p className="hp-quiet hp-card as-ptrouble" role="status">
              {found.problem ?? NOT_READY}
            </p>
          ) : null}
          {shown && found ? (
            <section className="hp-group" aria-labelledby="geo-ph">
              <h2 id="geo-ph" className="hp-h2">
                Страны
              </h2>
              <div className="hp-card geo-pcard">
                <Periods data={data} found={found} className="geo-psegs" />
                <p className="geo-phead" aria-live="polite">
                  {headText(found, shown.period)}
                </p>
                {found.countries.length ? (
                  <>
                    <GeographyMap countries={found.countries} clients={found.clients} picked={picked} onPick={data.pick} />
                    <Countries data={data} found={found} />
                  </>
                ) : null}
              </div>
            </section>
          ) : data.error ? null : (
            <p className="hp-quiet hp-card">Загружаем…</p>
          )}
          {found?.operators.length ? (
            <section className="hp-group" aria-labelledby="geo-op-ph">
              <h2 id="geo-op-ph" className="hp-h2">
                {operatorsTitle(picked)}
              </h2>
              <div className="hp-card geo-pcard">
                <Operators data={data} found={found} />
              </div>
            </section>
          ) : null}
          {found?.hosts.length ? (
            <section className="hp-group" aria-labelledby="geo-host-ph">
              <h2 id="geo-host-ph" className="hp-h2">
                {HOSTS}
              </h2>
              <div className="hp-card geo-pcard">
                <Hosts found={found} />
              </div>
            </section>
          ) : null}
        </>
      )}
    </div>
  );
}
