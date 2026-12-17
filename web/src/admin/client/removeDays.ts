const DAY_MS = 86_400_000;
const SOON_MS = 60_000;

export type Removal = { until: string; ends: boolean };

export function removedUntil(until: string | null, days: number, now: number): Removal | null {
  const end = until ? Date.parse(until) : Number.NaN;
  if (!Number.isFinite(end) || end <= now || days <= 0) {
    return null;
  }
  const next = end - days * DAY_MS;
  const soon = now + SOON_MS;
  return next <= soon ? { until: new Date(Math.min(end, soon)).toISOString(), ends: true } : { until: new Date(next).toISOString(), ends: false };
}
