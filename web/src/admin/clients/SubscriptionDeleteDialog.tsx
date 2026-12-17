import { useEffect, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { groupDigits } from '../../lib/format';
import { Dialog } from '../client/dialogs';
import {
  SUB_PREVIEW_MAX,
  deleteAll,
  deleteLabel,
  previewFacts,
  previewLead,
  previewSum,
  type SubOutcome,
  type SubPreview,
} from './subscriptionList';

type Props = {
  ids: number[];
  onClose: () => void;
  onDone: (outcome: SubOutcome) => void;
};

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

async function countAll(ids: number[]): Promise<SubPreview | null> {
  const parts: SubPreview[] = [];
  for (let at = 0; at < ids.length; at += SUB_PREVIEW_MAX) {
    parts.push(await api<SubPreview>('/api/admin/subscriptions/bulk-delete/preview', { method: 'POST', body: { ids: ids.slice(at, at + SUB_PREVIEW_MAX) } }));
  }
  return previewSum(parts);
}

export function SubscriptionDeleteDialog({ ids, onClose, onDone }: Props) {
  const [targets] = useState(() => ids);
  const [preview, setPreview] = useState<SubPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<number | null>(null);
  const busy = done !== null;

  useEffect(() => {
    let alive = true;
    countAll(targets)
      .then((value) => {
        if (alive) {
          setPreview(value);
        }
      })
      .catch((err) => {
        if (alive) {
          setError(failText(err, 'Не получилось посчитать, что удалится'));
        }
      });
    return () => {
      alive = false;
    };
  }, [targets]);

  const run = async () => {
    setDone(0);
    const outcome = await deleteAll(
      targets,
      (part) => api<SubOutcome>('/api/admin/subscriptions/bulk-delete', { method: 'POST', body: { ids: part } }),
      (err) => failText(err, 'связь с панелью прервалась, обновите список'),
      setDone,
    );
    onDone(outcome);
  };

  const list = preview ? previewFacts(preview) : [];
  const count = preview?.found ?? 0;

  return (
    <Dialog title="Удалить отмеченные подписки" busy={busy} onClose={onClose} wide>
      {!preview && !error ? <p className="muted">Считаем, что удалится…</p> : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {preview ? <p className="cl-del-lead">{previewLead(preview)}</p> : null}
      {count > 0 && list.length > 0 ? (
        <dl className="cl-del-facts">
          {list.map((fact) => (
            <div key={fact.key} className="cl-del-fact">
              <dt>{fact.label}</dt>
              <dd className={fact.warn ? 'warn' : undefined}>{groupDigits(fact.value)}</dd>
              <span className="cl-del-note">{fact.note}</span>
            </div>
          ))}
        </dl>
      ) : null}
      {count > 0 ? (
        <p className="cap">Ссылки и устройства этих подписок перестанут работать. Клиенты, их оплаты и история останутся. Сообщение клиентам не отправится.</p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-bad" onClick={() => void run()} disabled={busy || count === 0}>
          {busy ? `Удаляем… ${groupDigits(done)} из ${groupDigits(targets.length)}` : deleteLabel(count || targets.length)}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}
