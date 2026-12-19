export type GrantPeriodOption = { id: number; days: number; active: boolean; traffic_limit_bytes?: number | null };

export function trafficOptions(periods: GrantPeriodOption[]) {
  const unique = new Map<number, GrantPeriodOption>();
  for (const period of periods) {
    const limit = period.traffic_limit_bytes ?? 0;
    if (!unique.has(limit)) {
      unique.set(limit, period);
    }
  }
  return unique.size === 1 && unique.has(0) ? [] : [...unique.values()];
}

export function customTraffic(options: GrantPeriodOption[], choice: number | 'custom' | undefined, input: string) {
  if (!options.length) {
    return undefined;
  }
  if (choice === 'custom') {
    const gb = Number(input);
    return /^\d+$/.test(input.trim()) && gb >= 1 && gb <= 1_000_000 ? { gigabytes: gb } : null;
  }
  return options.some((p) => p.id === choice) ? { period_id: choice } : null;
}
