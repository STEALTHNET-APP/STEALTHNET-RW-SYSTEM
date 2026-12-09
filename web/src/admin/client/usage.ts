export type UsageNode = { name: string; country_code: string; total_bytes: number; days: number[] };

export type Usage = { from: string; days: number[]; nodes: UsageNode[] };

export type UsageRow = { name: string; bytes: number; share: number };

const REST_SHARE = 0.01;

export function usageTotal(usage: Usage, day: number | null): number {
  return day === null ? usage.days.reduce((sum, bytes) => sum + bytes, 0) : (usage.days[day] ?? 0);
}

export function hasUsage(usage: Usage | null | undefined): usage is Usage {
  return !!usage && usageTotal(usage, null) > 0;
}

export function usageRows(usage: Usage, day: number | null): UsageRow[] {
  const total = usageTotal(usage, day);
  const rows = usage.nodes
    .map((node) => ({ name: node.name, bytes: day === null ? node.total_bytes : (node.days[day] ?? 0) }))
    .filter((row) => row.bytes > 0)
    .sort((a, b) => b.bytes - a.bytes || a.name.localeCompare(b.name));
  const rest = total - rows.reduce((sum, row) => sum + row.bytes, 0);
  if (rows.length > 0 && rest > total * REST_SHARE) {
    rows.push({ name: 'Другие ноды', bytes: rest });
  }
  return rows.map((row) => ({ ...row, share: total > 0 ? Math.min(100, (row.bytes / total) * 100) : 0 }));
}

export function usageDay(usage: Usage, index: number): string {
  const [year, month, day] = usage.from.split('-').map(Number);
  return new Date(year ?? 1970, (month ?? 1) - 1, (day ?? 1) + index, 12).toISOString();
}

export function barHeight(bytes: number, max: number): number {
  return bytes > 0 && max > 0 ? Math.max(3, Math.round((bytes / max) * 100)) : 0;
}
