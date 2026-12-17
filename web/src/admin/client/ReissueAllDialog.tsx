import { useEffect, useId, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { Dialog } from './dialogs';
import { lines, merged, runLabel, summary, targets, type LinkOutcome, type LinkRow } from './reissueAll';
import '../clients/bulkBalance.css';

export const LINKS_SILENT = 'У клиента нет ни работающего бота, ни почты: отправить ссылки некуда. Их можно скопировать отсюда.';

type Props = { clientId: number; silent: string | null; onClose: () => void; onChanged: () => void };

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function ReissueAllDialog({ clientId, silent, onClose, onChanged }: Props) {
  const [rows, setRows] = useState<LinkRow[] | null>(null);
  const [outcome, setOutcome] = useState<LinkOutcome[]>([]);
  const [notify, setNotify] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState<number | null>(null);
  const notifyId = useId();
  const path = `/api/admin/clients/${clientId}/reissue-links`;

  useEffect(() => {
    let alive = true;
    api<LinkRow[]>(path)
      .then((next) => {
        if (alive) {
          setRows(next);
        }
      })
      .catch((err) => {
        if (alive) {
          setError(failText(err, 'Список подписок не загрузился'));
        }
      });
    return () => {
      alive = false;
    };
  }, [path]);

  const left = rows ? targets(rows, outcome) : [];
  const started = outcome.length > 0;

  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      const next = await api<LinkOutcome[]>(path, { method: 'POST', body: { subscriptions: left, notify: notify && !silent } });
      setOutcome((before) => merged(before, next));
      onChanged();
    } catch (err) {
      setError(failText(err, 'Связь прервалась. Нажмите ещё раз: уже сменившиеся ссылки второй раз не сменятся'));
    } finally {
      setBusy(false);
    }
  };

  const copy = async (id: number, url: string) => {
    try {
      await navigator.clipboard.writeText(url);
      setCopied(id);
      window.setTimeout(() => setCopied(null), 1600);
    } catch {
      setError('Браузер не дал скопировать: откройте подписку в карточке и выделите ссылку');
    }
  };

  return (
    <Dialog title="Новые ссылки на все подписки" busy={busy} onClose={onClose} wide>
      {started ? (
        <p className="bb-lead" role="status">
          {summary(outcome, left.length)}
        </p>
      ) : (
        <p className="bb-lead">Старые ссылки перестанут работать, а с ними все устройства клиента. Новые ссылки появятся в кабинете и в боте.</p>
      )}
      {!rows && !error ? <p className="muted">Проверяем подписки в Remnawave…</p> : null}
      {rows ? (
        <ul className="bb-list" aria-label="Подписки клиента">
          {lines(rows, outcome).map((line) => (
            <li key={line.id} className="bb-row ra-row">
              <span className="bb-who">{line.title}</span>
              <span className={line.tone === 'plain' ? 'bb-what' : `bb-what ${line.tone}`}>
                {line.text}
                {line.url ? (
                  <button type="button" className="b34 hov" onClick={() => void copy(line.id, line.url ?? '')} aria-label={`Скопировать ссылку: ${line.title}`}>
                    {copied === line.id ? 'Скопировано' : 'Скопировать'}
                  </button>
                ) : null}
              </span>
            </li>
          ))}
        </ul>
      ) : null}
      {left.length > 0 ? (
        silent ? (
          <p className="cap">{silent}</p>
        ) : (
          <label className="bb-check" htmlFor={notifyId}>
            <input id={notifyId} type="checkbox" checked={notify} onChange={(event) => setNotify(event.target.checked)} disabled={busy} />
            <span>
              Отправить новые ссылки клиенту
              <span className="cap">По одному сообщению на каждую подписку</span>
            </span>
          </label>
        )
      ) : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        {left.length > 0 || !started ? (
          <button type="button" className="btn-main btn" onClick={() => void run()} disabled={busy || left.length === 0}>
            {busy ? 'Выпускаем…' : runLabel(left.length, started)}
          </button>
        ) : null}
        <button type="button" className={started && left.length === 0 ? 'btn-main btn' : 'btn-line hov'} onClick={onClose} disabled={busy}>
          {started ? 'Готово' : 'Отменить'}
        </button>
      </div>
    </Dialog>
  );
}
