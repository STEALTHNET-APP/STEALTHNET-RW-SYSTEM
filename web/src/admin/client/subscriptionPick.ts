type Live = { id: number };

export function subscriptionTabs<T extends Live>(live: readonly T[]): T[] {
  return [...live].sort((a, b) => a.id - b.id);
}

export function shownSubscription<T extends Live>(live: readonly T[], picked: number | null): T | null {
  return live.find((s) => s.id === picked) ?? live[0] ?? null;
}

export function keepPicked(picked: number | null, live: readonly Live[]): number | null {
  return picked !== null && live.some((s) => s.id === picked) ? picked : (live[0]?.id ?? null);
}

export function newSubscriptionId(known: readonly number[], live: readonly Live[]): number | null {
  const seen = new Set(known);
  const fresh = live.filter((s) => !seen.has(s.id)).map((s) => s.id);
  return fresh.length > 0 ? Math.max(...fresh) : null;
}

export function askedSubscription(params: URLSearchParams): number | null {
  const id = Number(params.get('sub'));
  return Number.isSafeInteger(id) && id > 0 ? id : null;
}
