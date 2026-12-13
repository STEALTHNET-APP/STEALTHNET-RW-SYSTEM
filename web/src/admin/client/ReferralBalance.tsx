import { useId, useMemo, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { money, type Money } from '../../lib/format';
import { Dialog, parseMinor } from './dialogs';
import { newKey } from './RefundDialog';

type Mode = 'add' | 'take';

type Props = {
  clientId: number;
  balance: Money;
  free: Money;
  botNote: string | null;
  onClose: () => void;
  onDone: () => void;
};

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function ReferralBalanceDialog({ clientId, balance, free, botNote, onClose, onDone }: Props) {
  const [mode, setMode] = useState<Mode>('add');
  const [amount, setAmount] = useState('');
  const [reason, setReason] = useState('');
  const [notify, setNotify] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const key = useMemo(() => newKey(), []);
  const amountId = useId();
  const reasonId = useId();
  const notifyId = useId();
  const minor = parseMinor(amount);
  const sign = balance.currency === 'RUB' ? '₽' : '$';
  const tooMuch = mode === 'take' && minor !== null && minor > free.minor;
  const ready = minor !== null && !tooMuch && reason.trim() !== '' && !busy;
  const sum = minor !== null ? ` ${money({ minor, currency: balance.currency })}` : '';
  const limit = mode === 'take' ? (free.minor > 0 ? `Можно списать до ${money(free)}` : 'Списывать нечего: свободных денег на реферальном балансе нет') : null;

  const save = async () => {
    if (!ready || minor === null) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api(`/api/admin/clients/${clientId}/referrals/balance`, {
        method: 'POST',
        body: {
          delta: { minor: mode === 'add' ? minor : -minor, currency: balance.currency },
          reason: reason.trim(),
          request_id: key,
          notify: mode === 'add' && notify && !botNote,
        },
      });
      onDone();
    } catch (err) {
      setError(failText(err, 'Реферальный баланс не изменился'));
      setBusy(false);
    }
  };

  return (
    <Dialog title="Реферальный баланс" busy={busy} onClose={onClose}>
      <p className="muted">Сейчас на реферальном балансе {money(balance)}</p>
      <div role="group" aria-label="Что сделать" className="segs" style={{ alignSelf: 'flex-start' }}>
        <button type="button" aria-pressed={mode === 'add'} onClick={() => setMode('add')} disabled={busy}>
          Начислить
        </button>
        <button type="button" aria-pressed={mode === 'take'} onClick={() => setMode('take')} disabled={busy}>
          Списать
        </button>
      </div>
      <div className="field-row">
        <label htmlFor={amountId}>Сумма, {sign}</label>
        <input
          id={amountId}
          className="field num"
          inputMode="decimal"
          value={amount}
          onChange={(event) => setAmount(event.target.value)}
          placeholder={sign === '₽' ? '500' : '5.00'}
          disabled={busy}
          aria-invalid={tooMuch || undefined}
          autoFocus
        />
        {limit ? <span className={tooMuch ? 'cap err' : 'cap'}>{limit}</span> : null}
      </div>
      <div className="field-row">
        <label htmlFor={reasonId}>Причина</label>
        <input
          id={reasonId}
          className="field"
          value={reason}
          maxLength={300}
          onChange={(event) => setReason(event.target.value)}
          placeholder={mode === 'add' ? 'Например: бонус за обзор на канале' : 'Например: ошибочное начисление 12 ноября'}
          disabled={busy}
        />
        <span className="cap">Причину увидят администраторы в истории клиента и в журнале действий</span>
      </div>
      {mode === 'add' && !botNote ? (
        <label className="rfb-check" htmlFor={notifyId}>
          <input id={notifyId} type="checkbox" checked={notify} onChange={(event) => setNotify(event.target.checked)} disabled={busy} />
          <span>
            Написать клиенту в бот
            <span className="cap">Клиент увидит сумму, причину — нет</span>
          </span>
        </label>
      ) : null}
      {mode === 'add' && botNote ? <p className="cap">{botNote}</p> : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" onClick={() => void save()} disabled={!ready}>
          {busy ? 'Сохраняем…' : mode === 'add' ? `Начислить${sum}` : `Списать${sum}`}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}
