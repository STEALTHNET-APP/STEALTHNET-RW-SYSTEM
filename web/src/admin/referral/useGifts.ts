import { useCallback, useEffect, useState } from 'react';
import { api } from '../../lib/api';
import type { SquadBrief } from '../promolinks/model';
import { failText } from './model';
import type { Reward, RewardFilter, Terms } from './giftModel';

const ROOT = '/api/admin/m/referral';

type Page<T> = { items: T[]; next: number | null };

export function useTerms(allowed: boolean, onSaved: () => void) {
  const [terms, setTerms] = useState<Terms | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [squads, setSquads] = useState<SquadBrief[] | null>(null);

  useEffect(() => {
    if (!allowed) {
      return;
    }
    let alive = true;
    api<Terms>(`${ROOT}/model`)
      .then((found) => {
        if (alive) {
          setTerms(found);
          setError(null);
        }
      })
      .catch((err: unknown) => {
        if (alive) {
          setError(failText(err, 'Условия не загрузились'));
        }
      });
    return () => {
      alive = false;
    };
  }, [allowed]);

  const loadSquads = useCallback(() => {
    api<SquadBrief[]>('/api/admin/tariffs/squads')
      .then(setSquads)
      .catch(() => setSquads([]));
  }, []);

  const save = async (body: Record<string, unknown>): Promise<Terms> => {
    const saved = await api<Terms>(`${ROOT}/model`, { method: 'PUT', body });
    setTerms(saved);
    onSaved();
    return saved;
  };

  return { terms, error, squads, loadSquads, save };
}

export type TermsState = ReturnType<typeof useTerms>;

export function useRewards(on: boolean, onRetried: () => void) {
  const [filter, setFilter] = useState<RewardFilter>('all');
  const [items, setItems] = useState<Reward[] | null>(null);
  const [next, setNext] = useState<number | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<number | null>(null);

  useEffect(() => {
    if (!on) {
      return;
    }
    let alive = true;
    setItems(null);
    api<Page<Reward>>(`${ROOT}/rewards?status=${filter}&limit=20`)
      .then((page) => {
        if (alive) {
          setItems(page.items);
          setNext(page.next);
          setError(null);
        }
      })
      .catch((err: unknown) => {
        if (alive) {
          setItems([]);
          setNext(null);
          setError(failText(err, 'Подарки не загрузились'));
        }
      });
    return () => {
      alive = false;
    };
  }, [on, filter]);

  const more = async () => {
    if (next === null) {
      return;
    }
    setLoading(true);
    try {
      const page = await api<Page<Reward>>(`${ROOT}/rewards?status=${filter}&limit=20&after=${next}`);
      setItems((list) => [...(list ?? []), ...page.items]);
      setNext(page.next);
    } catch (err) {
      setError(failText(err, 'Подарки не загрузились'));
    } finally {
      setLoading(false);
    }
  };

  const retry = async (reward: Reward) => {
    setBusy(reward.id);
    setError(null);
    try {
      const saved = await api<Reward>(`${ROOT}/rewards/${reward.id}/retry`, { method: 'POST', body: {} });
      setItems((list) => list?.map((r) => (r.id === reward.id ? { ...r, ...saved, referrer: r.referrer, referral: r.referral } : r)) ?? list);
      onRetried();
    } catch (err) {
      setError(failText(err, 'Подарок не выдан'));
    } finally {
      setBusy(null);
    }
  };

  return { filter, setFilter, items, next, loading, error, busy, more, retry };
}

export type RewardsState = ReturnType<typeof useRewards>;
