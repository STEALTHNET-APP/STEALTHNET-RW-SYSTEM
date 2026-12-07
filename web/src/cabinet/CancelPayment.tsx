import { useState } from 'react';
import { api, ApiError } from '../lib/api';
import { t } from '../lib/i18n';

export type CancelPayment = { cancel: (id: string) => Promise<void>; busy: boolean; error: string | null };

export function useCancelPayment(done: (id: string) => void): CancelPayment {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const cancel = async (id: string) => {
    if (busy) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api(`/api/client/payments/${id}/cancel`, { method: 'POST' });
      done(id);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : t('Счёт не отменился. Попробуйте ещё раз.'));
    } finally {
      setBusy(false);
    }
  };
  return { cancel, busy, error };
}

export function CancelPaymentButton({ id, state }: { id: string; state: CancelPayment }) {
  return (
    <button type="button" className="cb-second" onClick={() => void state.cancel(id)} disabled={state.busy}>
      {state.busy ? t('Отменяем…') : t('Отменить оплату')}
    </button>
  );
}

export function CancelPaymentError({ state }: { state: CancelPayment }) {
  return state.error ? (
    <p className="cb-error" role="alert">
      {state.error}
    </p>
  ) : null;
}
