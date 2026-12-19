import { useId, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { autoRenewChange, autoRenewChoices, type AutoRenew } from './autoRenew';
import { Dialog } from './dialogs';
import type { AutoRenewPeriod } from './types';
import '../clients/bulkBalance.css';

type Props = {
  subscriptionId: number;
  autorenew: AutoRenew;
  periods: AutoRenewPeriod[];
  onClose: () => void;
  onDone: (autorenew: AutoRenew) => void;
};

export function AutoRenewDialog({ subscriptionId, autorenew, periods, onClose, onDone }: Props) {
  const choices = autoRenewChoices(autorenew, periods);
  const [enabled, setEnabled] = useState(autorenew.enabled);
  const [periodId, setPeriodId] = useState<number | null>(autorenew.period_id ?? choices[0]?.id ?? null);
  const [pinned, setPinned] = useState(autorenew.pinned ?? false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const enabledId = useId();
  const periodField = useId();
  const pinnedId = useId();
  const save = async () => {
    const body = autoRenewChange(autorenew, enabled, periodId, pinned);
    if (!body) {
      onClose();
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const done = await api<{ autorenew: AutoRenew }>(`/api/admin/subscriptions/${subscriptionId}/autorenew`, { method: 'PUT', body });
      onDone(done.autorenew);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Автопродление не изменилось');
      setBusy(false);
    }
  };
  return (
    <Dialog title="Автопродление" busy={busy} onClose={onClose}>
      <label className="bb-check" htmlFor={enabledId}>
        <input id={enabledId} type="checkbox" checked={enabled} onChange={(event) => setEnabled(event.target.checked)} disabled={busy} />
        <span>
          Продлевать автоматически
          <span className="cap">С баланса клиента или сохранённой картой, если на балансе не хватает</span>
        </span>
      </label>
      <div className="field-row">
        <label htmlFor={periodField}>Срок продления</label>
        <select id={periodField} className="field" value={periodId ?? ''} onChange={(event) => setPeriodId(Number(event.target.value))} disabled={busy || choices.length === 0}>
          {periodId === null ? (
            <option value="" disabled>
              {choices.length === 0 ? 'у тарифа нет сроков' : 'не выбран'}
            </option>
          ) : null}
          {choices.map((p) => (
            <option key={p.id} value={p.id}>
              {p.title}
              {p.offered ? '' : ' (снят с продажи)'}
            </option>
          ))}
        </select>
      </div>
      <label className="bb-check" htmlFor={pinnedId}>
        <input id={pinnedId} type="checkbox" checked={pinned && periodId !== null} onChange={(event) => setPinned(event.target.checked)} disabled={busy || periodId === null} />
        <span>
          Не менять срок при покупке
          <span className="cap">Если клиент сам купит другой срок этого тарифа, автопродление останется на выбранном. Переход на другой тариф снимет закрепление.</span>
        </span>
      </label>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}
