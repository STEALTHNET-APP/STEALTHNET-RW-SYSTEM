import { useEffect, useId, useMemo, useState } from 'react';
import { api } from '../../lib/api';
import { Dialog } from '../client/dialogs';
import { amountText } from '../client/history';
import { newKey } from '../client/RefundDialog';
import { cancelDone, failText, giftText, ROOT, waysOf, who, type AdminGift, type CancelResult, type RefundOptions, type Target } from './model';

type Props = { gift: AdminGift; onClose: () => void; onDone: (text: string) => void; onStale: () => void };

const EXPLAIN: Record<Target, string> = {
  provider: 'Деньги вернутся туда, откуда клиент платил. Если платёжная система подтверждает возврат не сразу, код погаснет после подтверждения, а до него активировать подарок нельзя.',
  balance: 'Сумма сразу появится на балансе клиента.',
  outside: 'Панель только отметит возврат: деньги вы уже вернули в кабинете платёжной системы или вручную.',
};

export function CancelDialog({ gift, onClose, onDone, onStale }: Props) {
  const payment = gift.cancel?.payment_id ?? null;
  const [options, setOptions] = useState<RefundOptions | null>(null);
  const [target, setTarget] = useState<Target>('balance');
  const [reason, setReason] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const key = useMemo(newKey, []);
  const reasonId = useId();

  useEffect(() => {
    if (payment === null) {
      return;
    }
    let alive = true;
    api<RefundOptions>(`/api/admin/payments/${payment}/refund`)
      .then((data) => {
        if (alive) {
          setOptions(data);
          setTarget(waysOf(data)[0]?.[0] ?? 'balance');
        }
      })
      .catch((err) => alive && setError(failText(err, 'Данные платежа не загрузились')));
    return () => {
      alive = false;
    };
  }, [payment]);

  const ways = options ? waysOf(options) : [];
  const blocked = options ? (options.note ?? (ways.length ? null : 'Вернуть деньги за этот подарок из панели нельзя')) : null;
  const ready = payment === null || (options !== null && !blocked);
  const amount = options ? amountText(options.remaining) : '';

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      const body: Record<string, unknown> = { key };
      if (payment !== null) {
        body.method = target === 'balance' ? 'balance' : 'provider';
        body.outside = target === 'outside';
      }
      if (reason.trim()) {
        body.reason = reason.trim();
      }
      const result = await api<CancelResult>(`${ROOT}/gifts/${gift.id}/cancel`, { method: 'POST', body });
      onDone(cancelDone(gift.code, result, target, options?.provider_title ?? ''));
    } catch (err) {
      setError(failText(err, 'Подарок не отменился'));
      setBusy(false);
      onStale();
    }
  };

  return (
    <Dialog title="Отменить подарочный код" busy={busy} onClose={onClose} wide>
      <p className="muted">
        <span className="mono">{gift.code}</span>, {giftText(gift)}
        {who(gift.giver) ? `. Подарил ${who(gift.giver)}` : ''}
      </p>
      {payment === null ? <p>Оплаты за этот подарок в панели нет, поэтому код просто перестанет работать. Деньги никому не вернутся.</p> : null}
      {payment !== null && !options && !error ? <p className="muted">Загружаем платёж…</p> : null}
      {blocked ? <p>{blocked}</p> : null}
      {options && !blocked ? (
        <div className="field-row">
          <span style={{ fontWeight: 600 }}>Куда вернуть {amount}</span>
          <div role="group" aria-label="Куда вернуть" className="segs" style={{ alignSelf: 'flex-start' }}>
            {ways.map(([value, label]) => (
              <button key={value} type="button" aria-pressed={target === value} onClick={() => setTarget(value)} disabled={busy}>
                {label}
              </button>
            ))}
          </div>
          <span className="cap">{EXPLAIN[target]}</span>
        </div>
      ) : null}
      {options && !blocked ? (
        <div className="field-row">
          <label htmlFor={reasonId}>Причина</label>
          <input id={reasonId} className="field" maxLength={300} value={reason} onChange={(event) => setReason(event.target.value)} disabled={busy} />
          <span className="cap">Увидят администраторы в истории клиента</span>
        </div>
      ) : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        {ready ? (
          <button type="button" className="btn-bad" onClick={() => void submit()} disabled={busy}>
            {busy ? 'Отменяем…' : payment === null ? 'Отменить код' : target === 'outside' ? 'Отменить код и отметить возврат' : `Отменить код и вернуть ${amount}`}
          </button>
        ) : null}
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          {ready ? 'Не отменять' : 'Понятно'}
        </button>
      </div>
    </Dialog>
  );
}
