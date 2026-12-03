import type { Grace } from '../admin/clients/types';

type Graced = { status: string; grace?: Grace | null };

export function graceOf(view: Graced | null | undefined, now: number = Date.now()): Grace | null {
  const grace = view?.grace ?? null;
  if (!grace || view?.status === 'expired' || view?.status === 'blocked') {
    return null;
  }
  return Date.parse(grace.until) > now ? grace : null;
}

export function paidUntil(view: Graced | null | undefined, expire: string | null, now: number = Date.now()): string | null {
  return graceOf(view, now)?.ended_at ?? expire;
}
