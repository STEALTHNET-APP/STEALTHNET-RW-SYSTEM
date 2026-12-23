import { useCallback, useEffect, useRef, useState } from 'react';
import { api, ApiError } from './api';
import { t } from './i18n';
import { joinFriends, type InvitedConsent, type InvitedFilter, type InvitedGlance, type InvitedPage } from './invited';

const BASE = '/api/client/m/referral/invited';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function useGlance(off = false) {
  const [glance, setGlance] = useState<InvitedGlance | null>(null);
  useEffect(() => {
    if (off) {
      return;
    }
    let alive = true;
    api<InvitedGlance>(BASE)
      .then((found) => {
        if (alive) {
          setGlance(found);
        }
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [off]);
  return glance;
}

export function useConsent(first: InvitedConsent) {
  const [consent, setConsent] = useState<InvitedConsent | null>(first);
  const [open, setOpen] = useState(first.name !== null);
  const [name, setName] = useState(first.name ?? '');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const send = async (next: string | null) => {
    setBusy(true);
    setError(null);
    try {
      const saved = await api<{ consent: InvitedConsent | null }>(`${BASE}/name`, { method: 'PUT', body: { name: next } });
      setConsent(saved.consent);
      setName(saved.consent?.name ?? '');
      setOpen(typeof saved.consent?.name === 'string');
    } catch (err) {
      setError(failText(err, t('Имя не сохранилось, попробуйте ещё раз')));
    } finally {
      setBusy(false);
    }
  };

  const toggle = () => {
    setError(null);
    if (!open) {
      setOpen(true);
    } else if (consent?.name) {
      void send(null);
    } else {
      setOpen(false);
      setName('');
    }
  };

  return { consent, open, name, setName, busy, error, toggle, save: () => void send(name) };
}

export function useInvited() {
  const [filter, setFilter] = useState<InvitedFilter>('all');
  const [page, setPage] = useState<InvitedPage | null>(null);
  const [closed, setClosed] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const turn = useRef(0);

  const load = useCallback(async (status: InvitedFilter, after: string | null) => {
    const mine = ++turn.current;
    setBusy(true);
    setError(null);
    const query = new URLSearchParams();
    if (status !== 'all') {
      query.set('status', status);
    }
    if (after) {
      query.set('after', after);
    }
    const tail = query.toString();
    try {
      const found = await api<InvitedPage>(`${BASE}/people${tail ? `?${tail}` : ''}`);
      if (mine === turn.current) {
        setPage((before) => (after && before ? { ...found, items: joinFriends(before.items, found.items) } : found));
      }
    } catch (err) {
      if (mine === turn.current) {
        if (err instanceof ApiError && (err.status === 403 || err.status === 404)) {
          setClosed(true);
        } else {
          setError(failText(err, t('Список не загрузился, попробуйте ещё раз')));
        }
      }
    } finally {
      if (mine === turn.current) {
        setBusy(false);
      }
    }
  }, []);

  useEffect(() => {
    void load(filter, null);
  }, [filter, load]);

  return {
    filter,
    setFilter,
    page,
    closed,
    error,
    busy,
    more: () => void load(filter, page?.next ?? null),
    again: () => void load(filter, null),
  };
}
