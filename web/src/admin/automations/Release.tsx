import { useCallback, useEffect, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { Dialog } from '../client/dialogs';
import { useSession } from '../session';
import { BASE, measuresText, releaseText, waitingText, type Released, type Totals } from './rules';
import { failText } from './shared';

function upper(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export function AutomationsRelease({ version }: { version: number }) {
  const { can } = useSession();
  const [totals, setTotals] = useState<Totals | null>(null);
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<{ text: string; bad: boolean } | null>(null);

  const load = useCallback(async () => {
    try {
      setTotals(await api<Totals>(`${BASE}/release`));
    } catch (err) {
      setTotals(null);
      if (!(err instanceof ApiError && err.status === 403)) {
        setNote({ text: failText(err, 'Не получилось узнать, сколько мер действует'), bad: true });
      }
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load, version]);

  const release = async () => {
    setBusy(true);
    setNote(null);
    try {
      const result = await api<Released>(`${BASE}/release`, { method: 'POST' });
      setNote({ text: releaseText(result), bad: result.failed > 0 });
      await load();
    } catch (err) {
      setNote({ text: failText(err, 'Снять меры не получилось'), bad: true });
    } finally {
      setBusy(false);
      setAsking(false);
    }
  };

  if (!totals && !note) {
    return null;
  }
  const active = totals !== null && (totals.measures > 0 || totals.waiting > 0);
  if (!active && !note) {
    return null;
  }
  return (
    <section className="card md-form" aria-labelledby="au-rel-h">
      <h2 id="au-rel-h" className="section-title">
        Меры автоматизаций
      </h2>
      {totals ? (
        <p className="ai-line">
          {totals.measures > 0 ? upper(measuresText(totals.measures)) : 'Действующих мер нет'}
          {totals.waiting > 0 ? `, ${waitingText(totals.waiting)}` : ''}. Снять меры можно и при выключенном модуле.
        </p>
      ) : null}
      {active && can('clients_write') ? (
        <span>
          <button type="button" className="btn-line hov" onClick={() => setAsking(true)} disabled={busy}>
            Снять все меры
          </button>
        </span>
      ) : null}
      {asking ? (
        <Dialog title="Снять все меры автоматизаций" busy={busy} onClose={() => setAsking(false)}>
          <p>Выключенные правилами подписки включатся, прежние сквады вернутся, ждущие шаги правил отменятся.</p>
          <p className="muted">Правила останутся как есть и могут сработать снова — выключите их, если нужно.</p>
          <div className="dialog-actions">
            <button type="button" className="btn-bad" onClick={() => void release()} disabled={busy}>
              {busy ? 'Снимаем…' : 'Снять все меры'}
            </button>
            <button type="button" className="btn-line hov" onClick={() => setAsking(false)} disabled={busy}>
              Оставить
            </button>
          </div>
        </Dialog>
      ) : null}
      {note ? (
        <p role="status" className={note.bad ? 'err' : 'muted'}>
          {note.text}
        </p>
      ) : null}
    </section>
  );
}
