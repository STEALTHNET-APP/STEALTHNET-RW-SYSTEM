import { useEffect, useRef, useState } from 'react';
import { api } from '../lib/api';
import { followPays, type PayAnswer, type PayWatch } from './payWatch';

export function usePayWatch(settle: (subscriptionId: number | null) => Promise<void>): [PayWatch[], (id: string, paid: boolean) => void] {
  const [watches, setWatches] = useState<PayWatch[]>([]);
  const latest = useRef(settle);
  const [pays] = useState(() =>
    followPays(
      {
        ask: (id) => api<PayAnswer>(`/api/client/payments/${id}`),
        settle: (subscriptionId) => latest.current(subscriptionId),
        page: document,
      },
      setWatches,
    ),
  );

  useEffect(() => {
    latest.current = settle;
  });

  useEffect(() => pays.close, [pays]);

  return [watches, pays.follow];
}
