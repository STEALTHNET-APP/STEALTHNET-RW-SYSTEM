import { useEffect, useId, useState } from 'react';
import { api } from '../../lib/api';
import { Avatar } from '../Avatar';
import { Dialog } from '../client/dialogs';
import type { ClientRow } from '../clients/types';
import { personName, type Person } from '../home/model';
import { contactLine, failText, parsePercent, savePercent, type ClientStats, type Referrer } from './model';

import '../promo/promo.css';
import './referral.css';

type Chosen = { id: number; person: Person; percent: number | null };

type Props = {
  general: number;
  client?: { id: number; percent: number | null };
  onClose: () => void;
  onSaved: (id: number, percent: number | null, referrer: Referrer | null) => void;
};

function personOf(row: ClientRow): Person {
  return { client_id: row.client.id, name: row.name, telegram_username: row.telegram_username, telegram_id: row.telegram_id, email: row.email };
}

export function PercentDialog({ general, client, onClose, onSaved }: Props) {
  const [query, setQuery] = useState('');
  const [found, setFound] = useState<Person[] | null>(null);
  const [chosen, setChosen] = useState<Chosen | null>(null);
  const [raw, setRaw] = useState(client?.percent === undefined || client.percent === null ? '' : String(client.percent));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const searchId = useId();
  const percentId = useId();
  const id = client?.id ?? chosen?.id ?? null;
  const own = client ? client.percent : (chosen?.percent ?? null);
  const searching = !client && !chosen;
  const value = parsePercent(raw);

  useEffect(() => {
    const needle = query.trim();
    if (!searching || !needle) {
      setFound(null);
      return;
    }
    let alive = true;
    const timer = window.setTimeout(() => {
      api<{ items: ClientRow[] }>(`/api/admin/clients?limit=6&q=${encodeURIComponent(needle)}`)
        .then((page) => {
          if (alive) {
            setFound(page.items.map(personOf));
            setError(null);
          }
        })
        .catch((err: unknown) => {
          if (alive) {
            setFound(null);
            setError(failText(err, 'Поиск не сработал, попробуйте ещё раз'));
          }
        });
    }, 250);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [query, searching]);

  const choose = async (person: Person) => {
    setBusy(true);
    setError(null);
    try {
      const stats = await api<ClientStats>(`/api/admin/m/referral/clients/${person.client_id}`);
      setChosen({ id: person.client_id, person, percent: stats.personal_percent });
      setRaw(stats.personal_percent === null ? '' : String(stats.personal_percent));
    } catch (err) {
      setError(failText(err, 'Клиент не открылся, попробуйте ещё раз'));
    } finally {
      setBusy(false);
    }
  };

  const save = async (percent: number | null) => {
    if (id === null) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const saved = await savePercent(id, percent);
      onSaved(id, saved.personal_percent, saved.referrer ?? null);
    } catch (err) {
      setError(failText(err, 'Процент не сохранился'));
      setBusy(false);
    }
  };

  return (
    <Dialog title={client ? 'Реферальный процент' : 'Добавить участника'} busy={busy} onClose={onClose}>
      {searching ? (
        <div className="field-row">
          <label htmlFor={searchId}>Клиент</label>
          <input
            id={searchId}
            className="field"
            value={query}
            maxLength={200}
            placeholder="Имя, @ник, почта или номер"
            onChange={(event) => setQuery(event.target.value)}
            disabled={busy}
            autoFocus
          />
          <span className="cap">Приглашённых у клиента может ещё не быть: процент начнёт действовать с первой оплаты друга</span>
          {found && found.length === 0 ? (
            <span className="cap" role="status">
              Никого не нашли
            </span>
          ) : null}
          {found && found.length > 0 ? (
            <div className="rf-found">
              {found.map((person) => {
                const name = personName(person, person.client_id);
                return (
                  <button key={person.client_id} type="button" className="rf-opt hov" disabled={busy} onClick={() => void choose(person)}>
                    <Avatar id={person.client_id} name={name} className="rf-ava" />
                    <span className="pr-cell">
                      <span className="rf-name">{name}</span>
                      <span className="pr-sub">{contactLine(person) ?? `№ ${person.client_id}`}</span>
                    </span>
                  </button>
                );
              })}
            </div>
          ) : null}
        </div>
      ) : (
        <form
          className="rf-pform"
          onSubmit={(event) => {
            event.preventDefault();
            if (typeof value === 'number') {
              void save(value);
            }
          }}
        >
          {chosen ? (
            <div className="rf-chosen">
              <Avatar id={chosen.id} name={personName(chosen.person, chosen.id)} className="rf-ava" />
              <span className="pr-cell">
                <span className="rf-name">{personName(chosen.person, chosen.id)}</span>
                <span className="pr-sub">{contactLine(chosen.person) ?? `№ ${chosen.id}`}</span>
              </span>
              <button type="button" className="rf-copy hov" disabled={busy} onClick={() => setChosen(null)}>
                Другой клиент
              </button>
            </div>
          ) : null}
          <div className="field-row">
            <label htmlFor={percentId}>Личный процент</label>
            <span className="pf-unit rf-percent">
              <input
                id={percentId}
                className="field num"
                inputMode="numeric"
                value={raw}
                maxLength={4}
                placeholder={String(general)}
                onChange={(event) => setRaw(event.target.value)}
                aria-invalid={value === 'bad' || undefined}
                disabled={busy}
                autoFocus
              />
              <span className="muted">%</span>
            </span>
            <span className={value === 'bad' ? 'cap err' : 'cap'}>
              {value === 'bad'
                ? 'Целое число от 0 до 100'
                : `С оплат тех, кого пригласит этот клиент, вместо общих ${general}%. Действует на новые оплаты, второй и третий уровень не меняются`}
            </span>
          </div>
          <div className="dialog-actions">
            <button type="submit" className="btn-main btn" disabled={busy || typeof value !== 'number'}>
              {busy ? 'Сохраняем…' : 'Сохранить'}
            </button>
            {own !== null ? (
              <button type="button" className="btn-line hov" disabled={busy} onClick={() => void save(null)}>
                Вернуть общий, {general}%
              </button>
            ) : null}
            <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
              Отменить
            </button>
          </div>
        </form>
      )}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {searching ? (
        <div className="dialog-actions">
          <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
            Отменить
          </button>
        </div>
      ) : null}
    </Dialog>
  );
}
