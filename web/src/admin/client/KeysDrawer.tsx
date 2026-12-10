import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { qrFits, QrCode } from './QrCode';
import { keyGroups, keysText, keyTotal, type ConnectionKeys, type KeyRow } from './keys';
import './keys.css';

const ALL = 'all';

type RowProps = { row: KeyRow; copied: boolean; open: boolean; onCopy: () => void; onQr: () => void };

function Row({ row, copied, open, onCopy, onQr }: RowProps) {
  const qrId = useId();
  return (
    <li className="ck-row">
      <span className="ck-name">{row.name}</span>
      <div className="ck-line">
        <span className="ck-key mono">{row.key}</span>
        <button type="button" className="b34 hov" aria-label={`Скопировать ключ ${row.name}`} onClick={onCopy}>
          {copied ? 'Скопировано' : 'Скопировать'}
        </button>
        <button type="button" className="b34 hov" aria-label={`QR-код ключа ${row.name}`} aria-expanded={open} aria-controls={open ? qrId : undefined} onClick={onQr}>
          QR-код
        </button>
      </div>
      {open ? (
        <div id={qrId} className="ck-qr">
          {qrFits(row.key) ? <QrCode url={row.key} label={`QR-код ключа ${row.name}`} /> : <p className="muted">Ключ слишком длинный для QR-кода, скопируйте его</p>}
        </div>
      ) : null}
    </li>
  );
}

export function KeysDrawer({ subId, onClose }: { subId: number; onClose: () => void }) {
  const [keys, setKeys] = useState<ConnectionKeys | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [query, setQuery] = useState('');
  const [copied, setCopied] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [qr, setQr] = useState<string | null>(null);
  const close = useRef<HTMLButtonElement>(null);
  const titleId = useId();

  useEffect(() => {
    let alive = true;
    setKeys(null);
    setError(null);
    api<ConnectionKeys>(`/api/admin/subscriptions/${subId}/connection-keys`)
      .then((found) => {
        if (alive) {
          setKeys(found);
        }
      })
      .catch((err: unknown) => {
        if (alive) {
          setError(err instanceof ApiError ? err.message : 'Ключи не загрузились');
        }
      });
    return () => {
      alive = false;
    };
  }, [subId, attempt]);

  useEffect(() => {
    const before = document.activeElement;
    close.current?.focus();
    return () => {
      if (before instanceof HTMLElement) {
        before.focus();
      }
    };
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        onClose();
      }
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, [onClose]);

  const groups = useMemo(() => (keys ? keyGroups(keys, query) : []), [keys, query]);
  const none = keys !== null && keyTotal(keyGroups(keys, '')) === 0;

  useEffect(() => {
    if (copied === null) {
      return;
    }
    const timer = window.setTimeout(() => setCopied(null), 1600);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const copy = async (id: string, text: string) => {
    setFailed(false);
    try {
      await navigator.clipboard.writeText(text);
      setCopied(id);
    } catch {
      setFailed(true);
    }
  };

  return (
    <div className="ck-back" role="presentation" onClick={onClose}>
      <aside className="ck" role="dialog" aria-modal="true" aria-labelledby={titleId} onClick={(event) => event.stopPropagation()}>
        <div className="ck-head">
          <h2 id={titleId} className="cc-h2">
            Ключи подключения
          </h2>
          <button ref={close} type="button" className="ck-x hov" aria-label="Закрыть" onClick={onClose}>
            <Icon name="close" size={20} stroke={2} />
          </button>
        </div>
        {keys && !none ? (
          <div className="ck-tools">
            <input
              type="search"
              className="field"
              placeholder="Найти по названию"
              aria-label="Найти ключ по названию"
              value={query}
              maxLength={100}
              onChange={(event) => setQuery(event.target.value)}
            />
            <button type="button" className="b40 hov" disabled={groups.length === 0} onClick={() => void copy(ALL, keysText(groups))}>
              {copied === ALL ? 'Скопировано' : query.trim() ? 'Скопировать найденные' : 'Скопировать все'}
            </button>
          </div>
        ) : null}
        {failed ? (
          <p role="alert" className="err ck-say">
            Браузер не дал скопировать: выделите ключ вручную
          </p>
        ) : null}
        <div className="ck-list">
          {error ? (
            <div className="ck-say" role="alert">
              <p>{error}</p>
              <button type="button" className="b36 hov" onClick={() => setAttempt((n) => n + 1)}>
                Повторить
              </button>
            </div>
          ) : null}
          {!keys && !error ? <p className="ck-say muted">Загружаем ключи…</p> : null}
          {none ? <p className="ck-say muted">У подписки нет ключей: в её сквадах нет хостов</p> : null}
          {keys && !none && groups.length === 0 ? <p className="ck-say muted">Ничего не нашлось</p> : null}
          {groups.map((group) => (
            <section key={group.id} aria-label={group.title}>
              <h3 className="ck-group">
                {group.title} <span className="cc-count">{group.rows.length}</span>
              </h3>
              <ul className="ck-rows">
                {group.rows.map((row) => (
                  <Row
                    key={row.id}
                    row={row}
                    copied={copied === row.id}
                    open={qr === row.id}
                    onCopy={() => void copy(row.id, row.key)}
                    onQr={() => setQr(qr === row.id ? null : row.id)}
                  />
                ))}
              </ul>
            </section>
          ))}
        </div>
      </aside>
    </div>
  );
}
