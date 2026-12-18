import { useId, useMemo, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { money, type Money } from '../../lib/format';
import { Dialog, parseMinor } from './dialogs';
import { fromMainPlan } from './fromMainModel';
import { newKey } from './RefundDialog';

type Props = {
  clientId: number;
  main: Money;
  referral: Money;
  onClose: () => void;
  onDone: () => void;
};

export function FromMainDialog({ clientId, main, referral, onClose, onDone }: Props) {
  const [amount, setAmount] = useState('');
  const [reason, setReason] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const key = useMemo(() => newKey(), []);
  const amountId = useId();
  const reasonId = useId();
  const minor = parseMinor(amount);
  const plan = fromMainPlan(main, referral, minor);
  const sign = main.currency === 'RUB' ? '₽' : '$';
  const ready = plan.ready && reason.trim() !== '' && !busy;

  const save = async () => {
    if (!ready || minor === null) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api(`/api/admin/clients/${clientId}/referrals/from-main`, {
        method: 'POST',
        body: { amount: { minor, currency: main.currency }, reason: reason.trim(), request_id: key },
      });
      onDone();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Перевод не прошёл, балансы не изменились');
      setBusy(false);
    }
  };

  return (
    <Dialog title="Перевод на реферальный баланс" busy={busy} onClose={onClose}>
      <p className="muted">Сумма спишется с основного баланса и придёт на реферальный, откуда её можно вывести.</p>
      <div className="field-row">
        <label htmlFor={amountId}>Сумма, {sign}</label>
        <span className="rfm-amount">
          <input
            id={amountId}
            className="field num"
            inputMode="decimal"
            value={amount}
            onChange={(event) => setAmount(event.target.value)}
            placeholder={sign === '₽' ? '800' : '8.00'}
            disabled={busy}
            aria-invalid={plan.tooMuch || undefined}
            aria-describedby={`${amountId}-cap`}
            autoFocus
          />
          {main.minor > 0 ? (
            <button type="button" className="btn-line hov" onClick={() => setAmount(String(main.minor / 100))} disabled={busy}>
              Всё
            </button>
          ) : null}
        </span>
        <span id={`${amountId}-cap`} className={plan.tooMuch ? 'cap err' : 'cap'}>
          {plan.limit}
        </span>
      </div>
      <div className="field-row">
        <label htmlFor={reasonId}>Причина</label>
        <input
          id={reasonId}
          className="field"
          value={reason}
          maxLength={300}
          onChange={(event) => setReason(event.target.value)}
          placeholder="Например: бонусы из старой панели"
          disabled={busy}
        />
        <span className="cap">Причину увидят администраторы в истории клиента и в журнале действий</span>
      </div>
      <table className="rfm-table">
        <caption className="sr-only">Балансы до и после перевода</caption>
        <thead>
          <tr>
            <th scope="col">Баланс</th>
            <th scope="col">Сейчас</th>
            <th scope="col">После</th>
          </tr>
        </thead>
        <tbody>
          {plan.rows.map((row) => (
            <tr key={row.label}>
              <th scope="row">{row.label}</th>
              <td className="num">{row.now}</td>
              <td className="num">{row.after}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <p className="cap">Это не пополнение: выручка и «Заработано» не меняются, бонусы пригласившему не начисляются.</p>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" onClick={() => void save()} disabled={!ready}>
          {busy ? 'Переводим…' : minor !== null && plan.ready ? `Перевести ${money({ minor, currency: main.currency })}` : 'Перевести'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}
