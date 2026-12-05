import { useEffect, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { groupDigits, money } from '../../lib/format';
import { Dialog } from '../client/dialogs';
import { PREVIEW_MAX, chunks, combine, confirmLabel, facts, lead, lost, merge, type DeleteOutcome, type DeletePreview } from './bulkDelete';

type Props = {
  ids: number[];
  onClose: () => void;
  onDone: (outcome: DeleteOutcome, total: number) => void;
};

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function BulkDeleteDialog({ ids, onClose, onDone }: Props) {
  const [targets] = useState(() => ids);
  const [preview, setPreview] = useState<DeletePreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const busy = progress !== null;

  useEffect(() => {
    let alive = true;
    Promise.all(
      chunks(targets, PREVIEW_MAX).map((part) => api<DeletePreview>('/api/admin/clients/bulk-delete/preview', { method: 'POST', body: { ids: part } })),
    )
      .then((parts) => {
        if (alive) {
          setPreview(combine(parts));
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
    if (!preview) {
      return;
    }
    const missing = new Set(preview.missing);
    const todo = targets.filter((id) => !missing.has(id));
    let outcome: DeleteOutcome = { deleted: [], failed: [] };
    setProgress({ done: 0, total: todo.length });
    for (const part of chunks(todo)) {
      try {
        const answer = await api<DeleteOutcome>('/api/admin/clients/bulk-delete', { method: 'POST', body: { ids: part } });
        outcome = merge(outcome, answer);
      } catch (err) {
        outcome = merge(outcome, lost(part, failText(err, 'связь с панелью прервалась, проверьте список')));
      }
      setProgress({ done: outcome.deleted.length + outcome.failed.length, total: todo.length });
    }
    onDone(outcome, todo.length);
  };

  const list = preview ? facts(preview, (value) => money(value)) : [];
  const count = preview?.found ?? 0;

  return (
    <Dialog title="Удалить отмеченных клиентов" busy={busy} onClose={onClose} wide>
      {!preview && !error ? <p className="muted">Считаем, что удалится…</p> : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {preview ? (
        <>
          <p className="cl-del-lead">{lead(preview)}</p>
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
          {count > 0 && list.length === 0 ? <p className="muted">Ни у кого из них нет подписки, денег на балансе и оплат.</p> : null}
          {count > 0 ? <p className="cap">Удалятся пользователи всех подписок в Remnawave, вход в кабинет, история, вращения рулетки, обращения с файлами, бонусы и личные промокоды, неоплаченные счета отменятся. В журнале действий сотрутся почта, Telegram ID и IP. Оплаты останутся в выручке и отчётах без данных людей. Кто вернётся, придёт как новый клиент и снова сможет взять пробный период.</p> : null}
        </>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-bad" onClick={() => void run()} disabled={busy || count === 0}>
          {progress ? `Удаляем… ${groupDigits(progress.done)} из ${groupDigits(progress.total)}` : confirmLabel(count || targets.length)}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}
