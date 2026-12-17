import { useEffect, useState } from 'react';
import { useSearchParams } from 'react-router';
import { api, ApiError } from '../lib/api';
import { payState, stageOf, type PayState } from '../lib/payWatch';
import { usePayWatch } from '../lib/usePayWatch';
import { useCabinet } from './CabinetApp';
import { useCancelPayment, type CancelPayment } from './CancelPayment';
import { finished, type PaymentProgress } from './payments';

export type PayWait = {
  bill: PaymentProgress | null;
  state: PayState | null;
  checking: boolean;
  leave: (id: string) => void;
  paid: (id: string) => void;
  drop: () => void;
  cancel: CancelPayment;
};

function stored(key: string): string | null {
  try {
    return window.sessionStorage.getItem(key);
  } catch {
    return null;
  }
}

function keep(key: string, id: string): boolean {
  try {
    window.sessionStorage.setItem(key, id);
    return true;
  } catch {
    return false;
  }
}

function forget(key: string): void {
  try {
    window.sessionStorage.removeItem(key);
  } catch {
    return;
  }
}

export function usePayWait(key: string, issued: (subscriptionId: number | null) => Promise<void>): PayWait {
  const { reload } = useCabinet();
  const [params, setParams] = useSearchParams();
  const asked = params.get('payment');
  const [bill, setBill] = useState<PaymentProgress | null>(null);
  const [checking, setChecking] = useState(() => !!(asked ?? stored(key)));
  const [watches, follow, unfollow] = usePayWatch(async (subscriptionId) => {
    await issued(subscriptionId);
    await reload();
  });
  const state = bill && payState(bill, stageOf(watches, [bill.payment_id]));

  useEffect(() => {
    const id = asked ?? stored(key);
    if (!id) {
      return;
    }
    let alive = true;
    api<PaymentProgress>(`/api/client/payments/${id}`).then(
      (first) => {
        if (!alive) {
          return;
        }
        setBill(first);
        setChecking(false);
        if (!finished(first) || first.order_status === 'fulfilled') {
          follow(id, first.status === 'paid');
        }
      },
      (err) => {
        if (err instanceof ApiError && err.status === 404) {
          forget(key);
        }
        if (alive) {
          setChecking(false);
        }
      },
    );
    return () => {
      alive = false;
    };
  }, [asked, key, follow]);

  const over = state === 'ready' || state === 'failed' || state === 'review';
  useEffect(() => {
    if (over) {
      forget(key);
    }
  }, [over, key]);

  const late = state === 'late';
  useEffect(() => {
    if (late) {
      void reload();
    }
  }, [late, reload]);

  const drop = () => {
    if (bill) {
      unfollow(bill.payment_id);
    }
    forget(key);
    setBill(null);
    setParams({});
  };
  const cancel = useCancelPayment(drop);

  return {
    bill,
    state,
    checking,
    leave: (id) => {
      if (!keep(key, id)) {
        setParams({ payment: id });
      }
    },
    paid: (id) => {
      keep(key, id);
      setBill({ payment_id: id, status: 'paid', order_status: 'paid', subscription_id: null, pay_url: null });
      follow(id, true);
      void reload();
    },
    drop,
    cancel,
  };
}
