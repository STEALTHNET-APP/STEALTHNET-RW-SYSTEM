import { useEffect, useId, useState } from 'react';
import { api } from '../../lib/api';
import { count, money } from '../../lib/format';
import { Avatar } from '../Avatar';
import { Dialog } from '../client/dialogs';
import type { DiscountsView } from '../client/discountModel';
import type { ClientRow } from '../clients/types';
import { personName, type Person } from '../home/model';
import {
  DAYS_MAX,
  daysWord,
  draftOf,
  FRIEND_PERCENT_MAX,
  friendOf,
  friendProblem,
  invitedNote,
  PAYMENTS_MAX,
  paymentsWord,
  sameFriend,
  sample,
  whole,
  type FriendDraft,
} from './friendModel';
import { contactLine, failText, parsePercent, type ClientStats, type ConditionsSaved } from './model';

import '../promo/promo.css';
import './referral.css';

type Props = {
  client?: { id: number; person?: Person | null };
  onClose: () => void;
  onSaved: (id: number, saved: ConditionsSaved) => void;
};

type Loaded = { id: number; person: Person | null; stats: ClientStats };

function personOf(row: ClientRow): Person {
  return { client_id: row.client.id, name: row.name, telegram_username: row.telegram_username, telegram_id: row.telegram_id, email: row.email };
}

function SegButton({ on, busy, onPick, children }: { on: boolean; busy: boolean; onPick: () => void; children: string }) {
  return (
    <button type="button" aria-pressed={on} onClick={onPick} disabled={busy}>
      {children}
    </button>
  );
}

function Unit({ id, label, value, unit, bad, busy, onChange }: { id?: string; label?: string; value: string; unit: string; bad: boolean; busy: boolean; onChange: (next: string) => void }) {
  return (
    <span className="pf-unit rf-percent">
      <input
        id={id}
        className="field num"
        inputMode="numeric"
        value={value}
        maxLength={4}
        aria-label={label}
        aria-invalid={bad || undefined}
        onChange={(event) => onChange(event.target.value.replace(/\D/g, ''))}
        disabled={busy}
      />
      <span className="muted">{unit}</span>
    </span>
  );
}

function ConditionsForm({ loaded, known, onClose, onSaved, onOther }: { loaded: Loaded; known: boolean; onClose: () => void; onSaved: Props['onSaved']; onOther: () => void }) {
  const { id, person, stats } = loaded;
  const general = stats.general_percent;
  const [raw, setRaw] = useState(stats.personal_percent === null ? '' : String(stats.personal_percent));
  const [draft, setDraft] = useState<FriendDraft>(() => draftOf(stats.friend, stats));
  const [apply, setApply] = useState(false);
  const [contracts, setContracts] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ids = useId();
  const patch = (change: Partial<FriendDraft>) => setDraft((d) => ({ ...d, ...change }));
  const percent = parsePercent(raw);
  const problem = friendProblem(draft, stats, stats.friend);
  const friend = friendOf(draft, stats, stats.friend);
  const own = typeof percent === 'number' ? percent : general;
  const name = person ? personName(person, id) : null;
  const changed = percent !== stats.personal_percent || apply || !sameFriend(friend, stats.friend);

  useEffect(() => {
    let alive = true;
    api<DiscountsView>(`/api/admin/clients/${id}/discounts`)
      .then((view) => alive && setContracts(view.contracts))
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [id]);

  const save = async () => {
    if (busy || percent === 'bad' || problem) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const saved = await api<ConditionsSaved>(`/api/admin/m/referral/clients/${id}/terms`, {
        method: 'PUT',
        body: { ...(general === null ? {} : { percent: { personal: percent } }), friend, apply_invited: apply },
      });
      onSaved(id, saved);
    } catch (err) {
      setError(failText(err, 'Условия не сохранились, попробуйте ещё раз'));
      setBusy(false);
    }
  };

  const example = sample(friend?.percent ?? null, own);
  const sum = (minor: number) => money({ minor, currency: stats.earned.currency });

  return (
    <form
      className="rf-pform"
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      {person && name ? (
        <div className="rf-chosen">
          <Avatar id={id} name={name} className="rf-ava" />
          <span className="pr-cell">
            <span className="rf-name">{name}</span>
            <span className="pr-sub">{[contactLine(person) ?? `№ ${id}`, stats.invited ? count(stats.invited, 'друг', 'друга', 'друзей') : null].filter(Boolean).join(', ')}</span>
          </span>
          {known ? null : (
            <button type="button" className="rf-copy hov" disabled={busy} onClick={onOther}>
              Другой клиент
            </button>
          )}
        </div>
      ) : null}
      {general === null ? null : (
        <div className="field-row">
          <label htmlFor={`${ids}-p`}>Личный процент</label>
          <span className="pf-unit rf-percent">
            <input
              id={`${ids}-p`}
              className="field num"
              inputMode="numeric"
              value={raw}
              maxLength={4}
              placeholder={String(general)}
              onChange={(event) => setRaw(event.target.value)}
              aria-invalid={percent === 'bad' || undefined}
              disabled={busy}
              autoFocus
            />
            <span className="muted">%</span>
          </span>
          <span className={percent === 'bad' ? 'cap err' : 'cap'}>
            {percent === 'bad'
              ? 'Целое число от 0 до 100 или пусто'
              : percent === null
                ? `С оплат приглашённых. Пусто: действует общий, ${general}%`
                : `С оплат приглашённых, вместо общих ${general}%. Действует на новые оплаты`}
          </span>
        </div>
      )}
      <div className={general === null ? 'rf-friend-head' : 'rf-friend-head line'}>
        <b id={`${ids}-f`}>Скидка приглашённым</b>
        <div role="group" aria-labelledby={`${ids}-f`} className="segs">
          <SegButton on={!draft.on} busy={busy} onPick={() => patch({ on: false })}>
            Нет
          </SegButton>
          <SegButton on={draft.on} busy={busy} onPick={() => patch({ on: true })}>
            Есть
          </SegButton>
        </div>
      </div>
      {draft.on ? (
        <>
          <div className="field-row">
            <label htmlFor={`${ids}-s`}>Размер</label>
            <Unit id={`${ids}-s`} value={draft.percent} unit="%" bad={draft.percent !== '' && whole(draft.percent, FRIEND_PERCENT_MAX) === null} busy={busy} onChange={(next) => patch({ percent: next })} />
            <span className="cap">От 1 до {FRIEND_PERCENT_MAX}. С акцией, промокодом и другой личной скидкой не складывается: действует большая.</span>
          </div>
          <div className="field-row">
            <span className="rf-label">На какие оплаты</span>
            <div role="group" aria-label="На какие оплаты" className="segs rf-segs">
              <SegButton on={draft.scope === 'first'} busy={busy} onPick={() => patch({ scope: 'first' })}>
                Первая
              </SegButton>
              <SegButton on={draft.scope === 'some'} busy={busy} onPick={() => patch({ scope: 'some' })}>
                Первые несколько
              </SegButton>
              <SegButton on={draft.scope === 'all'} busy={busy} onPick={() => patch({ scope: 'all' })}>
                Все
              </SegButton>
            </div>
            {draft.scope === 'some' ? (
              <Unit label="Сколько первых оплат" value={draft.payments} unit={paymentsWord(draft.payments)} bad={whole(draft.payments, PAYMENTS_MAX) === null} busy={busy} onChange={(next) => patch({ payments: next })} />
            ) : null}
          </div>
          <div className="field-row">
            <span className="rf-label">Сколько действует</span>
            <div role="group" aria-label="Сколько действует" className="segs rf-segs">
              <SegButton on={draft.term === 'none'} busy={busy} onPick={() => patch({ term: 'none' })}>
                Бессрочно
              </SegButton>
              <SegButton on={draft.term === 'days'} busy={busy} onPick={() => patch({ term: 'days' })}>
                Дни
              </SegButton>
              <SegButton on={draft.term === 'date'} busy={busy} onPick={() => patch({ term: 'date' })}>
                До даты
              </SegButton>
            </div>
            {draft.term === 'days' ? (
              <Unit label="Сколько дней" value={draft.days} unit={daysWord(draft.days)} bad={whole(draft.days, DAYS_MAX) === null} busy={busy} onChange={(next) => patch({ days: next })} />
            ) : null}
            {draft.term === 'date' ? (
              <input type="date" aria-label="Последний день скидки" className="field rf-date" value={draft.date} onChange={(event) => patch({ date: event.target.value })} disabled={busy} />
            ) : null}
          </div>
        </>
      ) : null}
      {stats.invited > 0 && (draft.on || stats.friend) ? (
        <label className="rf-check">
          <input type="checkbox" checked={apply} onChange={(event) => setApply(event.target.checked)} disabled={busy} />
          <span>
            {draft.on ? 'Применить и к уже приглашённым' : 'Убрать и у уже приглашённых'}
            <span className="cap">{invitedNote(draft, stats.invited)}</span>
          </span>
        </label>
      ) : null}
      {friend ? (
        <p className="rf-example">
          Друг платит за тариф {sum(example.full)}: со скидкой {sum(example.discounted)}
          {own ? `, участнику ${own}% от ${sum(example.discounted)}, это ${sum(example.reward)}.` : '.'}
        </p>
      ) : null}
      {draft.on && contracts.length ? <p className="cap">{`Пока скидка действует, другу не предлагается автосписание через ${contracts.join(' и ')}: там сумма фиксированная.`}</p> : null}
      {problem && draft.percent !== '' ? <p className="err">{problem}</p> : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="submit" className="btn-main btn" disabled={busy || percent === 'bad' || problem !== null || !changed}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </form>
  );
}

export function ConditionsDialog({ client, onClose, onSaved }: Props) {
  const [query, setQuery] = useState('');
  const [found, setFound] = useState<Person[] | null>(null);
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const searchId = useId();
  const searching = !client && !loaded;
  const clientId = client?.id ?? null;
  const person = client?.person ?? null;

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

  const open = async (id: number, who: Person | null) => {
    setBusy(true);
    setError(null);
    try {
      setLoaded({ id, person: who, stats: await api<ClientStats>(`/api/admin/m/referral/clients/${id}`) });
    } catch (err) {
      setError(failText(err, 'Условия не открылись, попробуйте ещё раз'));
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    if (clientId !== null) {
      void open(clientId, person);
    }
  }, [clientId]);

  return (
    <Dialog title={searching ? 'Добавить участника' : 'Условия участника'} busy={busy} onClose={onClose} wide>
      {loaded ? (
        <ConditionsForm key={loaded.id} loaded={loaded} known={client !== undefined} onClose={onClose} onSaved={onSaved} onOther={() => setLoaded(null)} />
      ) : searching ? (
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
          <span className="cap">Приглашённых у клиента может ещё не быть: условия начнут действовать с первого друга</span>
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
                  <button key={person.client_id} type="button" className="rf-opt hov" disabled={busy} onClick={() => void open(person.client_id, person)}>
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
      ) : error ? null : (
        <p className="muted">Загружаем…</p>
      )}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {loaded ? null : (
        <div className="dialog-actions">
          <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
            Отменить
          </button>
        </div>
      )}
    </Dialog>
  );
}
