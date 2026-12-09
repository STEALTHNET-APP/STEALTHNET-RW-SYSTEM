import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent as ReactMouseEvent } from 'react';
import { Link, useNavigate } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { Avatar } from '../Avatar';
import { displayName, STATUS_WORD, type ClientRow } from '../clients/types';
import { clientQuery, matchTargets, type Target } from './model';
import './palette.css';

type Option =
  | { id: string; kind: 'target'; target: Target; to: string }
  | { id: string; kind: 'client'; row: ClientRow; to: string }
  | { id: string; kind: 'all'; query: string; to: string };

type Hits = { query: string; rows: ClientRow[] } | { query: string; failed: string };

type Props = {
  targets: Target[];
  canClients: boolean;
  onClose: () => void;
};

const LIMIT = 5;

function handleOf(row: ClientRow): string {
  if (row.telegram_username) {
    return `@${row.telegram_username}`;
  }
  return row.email ?? (row.telegram_id ? `Telegram ${row.telegram_id}` : '');
}

export function Palette({ targets, canClients, onClose }: Props) {
  const navigate = useNavigate();
  const phone = usePhone();
  const listId = useId();
  const inputRef = useRef<HTMLInputElement>(null);
  const leaving = useRef(false);
  const [query, setQuery] = useState('');
  const [hits, setHits] = useState<Hits | null>(null);
  const [active, setActive] = useState(0);
  const wanted = clientQuery(query, canClients);
  const sections = useMemo(() => matchTargets(targets, query), [targets, query]);

  useEffect(() => {
    const before = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    inputRef.current?.focus();
    return () => {
      if (!leaving.current && before && before.isConnected) {
        before.focus({ preventScroll: true });
      }
    };
  }, []);

  useEffect(() => {
    if (!wanted) {
      setHits(null);
      return;
    }
    const controller = new AbortController();
    const timer = window.setTimeout(() => {
      api<{ items: ClientRow[] }>(`/api/admin/clients?limit=${LIMIT}&q=${encodeURIComponent(wanted)}`, { signal: controller.signal })
        .then((page) => setHits({ query: wanted, rows: page.items }))
        .catch((err: unknown) => {
          if (!controller.signal.aborted) {
            setHits({ query: wanted, failed: err instanceof ApiError ? err.message : 'Поиск клиентов не сработал' });
          }
        });
    }, 250);
    return () => {
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [wanted]);

  const current = hits && hits.query === wanted ? hits : null;
  const rows = useMemo(() => (current && 'rows' in current ? current.rows : []), [current]);
  const options = useMemo<Option[]>(() => {
    const out: Option[] = sections.map((target) => ({ id: `t-${target.key}`, kind: 'target', target, to: target.to }));
    for (const row of rows) {
      out.push({ id: `c-${row.client.id}`, kind: 'client', row, to: `/admin/clients/${row.client.id}` });
    }
    if (wanted) {
      out.push({ id: 'all', kind: 'all', query: wanted, to: `/admin/clients?q=${encodeURIComponent(wanted)}` });
    }
    return out;
  }, [sections, rows, wanted]);

  useEffect(() => {
    setActive(0);
  }, [query]);

  const picked = Math.min(active, Math.max(options.length - 1, 0));
  const activeId = options[picked] ? `${listId}-${options[picked].id}` : undefined;

  useEffect(() => {
    if (activeId) {
      document.getElementById(activeId)?.scrollIntoView({ block: 'nearest' });
    }
  }, [activeId]);

  const open = (option: Option, fresh: boolean) => {
    if (fresh) {
      window.open(option.to, '_blank', 'noopener');
      return;
    }
    leaving.current = true;
    onClose();
    navigate(option.to);
  };

  const onKey = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing) {
      return;
    }
    if (event.key === 'Escape') {
      event.preventDefault();
      onClose();
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      if (options.length) {
        const step = event.key === 'ArrowDown' ? 1 : -1;
        setActive((picked + step + options.length) % options.length);
      }
    } else if (event.key === 'Enter') {
      event.preventDefault();
      const option = options[picked];
      if (option) {
        open(option, event.metaKey || event.ctrlKey);
      }
    } else if (event.key === 'Tab') {
      event.preventDefault();
    }
  };

  const searching = wanted !== null && current === null;
  const failed = current && 'failed' in current ? current.failed : null;
  const all = options[options.length - 1]?.kind === 'all' ? options.length - 1 : -1;

  const optionProps = (option: Option, index: number) => ({
    id: `${listId}-${option.id}`,
    role: 'option',
    'aria-selected': index === picked,
    tabIndex: -1,
    className: index === picked ? 'pal-opt on' : 'pal-opt',
    onMouseMove: () => setActive(index),
    onClick: (event: ReactMouseEvent) => {
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.button !== 0) {
        return;
      }
      event.preventDefault();
      open(option, false);
    },
  });

  return (
    <div className="pal-back" role="presentation" onMouseDown={onClose}>
      <div
        className="pal"
        role="dialog"
        aria-modal="true"
        aria-label="Поиск по админке"
        onMouseDown={(event) => {
          event.stopPropagation();
          if (event.target !== inputRef.current) {
            event.preventDefault();
          }
        }}
      >
        <div className="pal-field">
          <Icon name="search" size={19} stroke={1.9} />
          <input
            ref={inputRef}
            type="text"
            role="combobox"
            aria-expanded="true"
            aria-controls={listId}
            aria-activedescendant={activeId}
            aria-autocomplete="list"
            aria-label={canClients ? 'Раздел, клиент, Telegram ID, почта или UUID' : 'Название раздела'}
            placeholder={canClients ? 'Раздел, клиент, Telegram ID, почта или UUID' : 'Название раздела'}
            value={query}
            maxLength={200}
            spellCheck={false}
            autoComplete="off"
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={onKey}
          />
          <button type="button" className={phone ? 'pal-esc word' : 'pal-esc hov'} aria-label="Закрыть поиск" onClick={onClose}>
            {phone ? 'Отмена' : 'Esc'}
          </button>
        </div>
        <div className="pal-list" id={listId} role="listbox" aria-label="Найдено">
          {sections.length > 0 ? (
            <div role="group" aria-label="Разделы" className="pal-group">
              <div className="pal-cap" aria-hidden="true">
                Разделы
              </div>
              {sections.map((target, index) => {
                const option = options[index]!;
                return (
                  <Link key={option.id} to={target.to} {...optionProps(option, index)}>
                    <span className="pal-ico">
                      <Icon name={target.icon} size={18} />
                    </span>
                    <span className="pal-name">{target.label}</span>
                    {target.where ? <span className="pal-where">{target.where}</span> : null}
                  </Link>
                );
              })}
            </div>
          ) : null}
          {wanted ? (
            <div role="group" aria-label="Клиенты" className="pal-group">
              <div className="pal-cap" aria-hidden="true">
                Клиенты
              </div>
              {searching ? <div className="pal-note">Ищем…</div> : null}
              {failed ? (
                <div className="pal-note bad" role="alert">
                  {failed}
                </div>
              ) : null}
              {current && !failed && rows.length === 0 ? <div className="pal-note">Клиентов с таким запросом нет</div> : null}
              {rows.map((row, offset) => {
                const index = sections.length + offset;
                const option = options[index]!;
                const name = displayName(row);
                const [word, color] = STATUS_WORD[row.status];
                const handle = handleOf(row);
                return (
                  <Link key={option.id} to={option.to} {...optionProps(option, index)}>
                    <Avatar id={row.client.id} name={name} className="pal-av" />
                    <span className="pal-two">
                      <span className="pal-name">{name}</span>
                      <span className="pal-sub">
                        №{row.client.id}
                        {handle ? ` · ${handle}` : ''}
                      </span>
                    </span>
                    <span className="pal-state" style={{ color }}>
                      {word}
                    </span>
                  </Link>
                );
              })}
              {all >= 0 ? (
                <Link key="all" to={options[all]!.to} {...optionProps(options[all]!, all)}>
                  <span className="pal-ico">
                    <Icon name="users" size={18} />
                  </span>
                  <span className="pal-name">Все клиенты по запросу «{wanted}»</span>
                </Link>
              ) : null}
            </div>
          ) : null}
          {!wanted && sections.length === 0 ? <div className="pal-note">Ничего не нашли</div> : null}
        </div>
        <div className="pal-foot" aria-hidden="true">
          <span>
            <kbd>↑</kbd>
            <kbd>↓</kbd> выбрать
          </span>
          <span>
            <kbd>Enter</kbd> открыть
          </span>
          <span>
            <kbd>Esc</kbd> закрыть
          </span>
        </div>
      </div>
    </div>
  );
}
