import { useEffect, useState } from 'react';
import { api } from '../../lib/api';
import { displayName, type ClientRow } from '../clients/types';
import { failText } from './model';

export type Picked = { id: number; name: string };

function contactOf(row: ClientRow): string {
  if (row.telegram_username) {
    return `@${row.telegram_username}`;
  }
  return row.telegram_id ? `Telegram ${row.telegram_id}` : (row.email ?? `№${row.client.id}`);
}

type Props = { id: string; label?: string; taken?: number[]; takenText?: string; focus?: boolean; onPick: (client: Picked) => void; disabled: boolean };

export function ClientSearch({ id, label = 'Клиент', taken = [], takenText = 'уже в списке', focus = true, onPick, disabled }: Props) {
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
        {label}
      </label>
      <input
        id={id}
        className="field"
        type="search"
        autoFocus={focus}
        value={query}
        onChange={(event) => setQuery(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === 'Enter') {
            event.preventDefault();
          }
        }}
        placeholder="Имя, @username, Telegram ID или почта"
        maxLength={200}
        autoComplete="off"
        data-lpignore="true"
        disabled={disabled}
      />
      <div role="status">
        {error ? <span className="err">{error}</span> : null}
        {found && found.length === 0 ? <span className="cap">Никого не нашли</span> : null}
      </div>
      {found && found.length > 0 ? (
        <div className="pt-found">
          {found.map((row) => {
            const listed = taken.includes(row.client.id);
            return (
              <button
                key={row.client.id}
                type="button"
                className="hov"
                onClick={() => {
                  onPick({ id: row.client.id, name: displayName(row) });
                  setQuery('');
                }}
                disabled={disabled || listed}
              >
                <span>{displayName(row)}</span>
                <span className="muted">{listed ? takenText : contactOf(row)}</span>
              </button>
            );
          })}
        </div>
      ) : null}
    </div>
  );
}
