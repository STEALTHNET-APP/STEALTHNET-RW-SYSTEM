import { useCallback, useState } from 'react';
import { api, ApiError } from './api';
import { t } from './i18n';
import type { SiteDocument } from './types';

export type ConsentAsk = { version: string; documents: SiteDocument[] };

export type Accepting = { busy: boolean; error: string | null; accept: () => void };

const CHANGED = 'consent.changed';

export function useAccept(ask: ConsentAsk, reload: () => Promise<void>): Accepting {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const send = useCallback(async () => {
    setBusy(true);
    setError(null);
    try {
      await api('/api/client/consent', { method: 'POST', body: { version: ask.version } });
      await reload();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : t('Сервер не ответил'));
      if (err instanceof ApiError && err.code === CHANGED) {
        await reload().catch(() => undefined);
      }
    } finally {
      setBusy(false);
    }
  }, [ask.version, reload]);

  return { busy, error, accept: () => void send() };
}
