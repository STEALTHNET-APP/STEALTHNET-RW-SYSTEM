export type ClientView = { id: number; name: string; query: string; created_at: string; updated_at: string };

export type ExportFormat = 'csv' | 'json';

export const VIEW_NAME_MAX = 60;

export function viewQuery(params: URLSearchParams): string {
  const pairs: Array<[string, string]> = [];
  for (const [key, value] of params) {
    if (value.trim() !== '') {
      pairs.push([key, value.trim()]);
    }
  }
  pairs.sort(([a, x], [b, y]) => (a === b ? (x < y ? -1 : x > y ? 1 : 0) : a < b ? -1 : 1));
  return new URLSearchParams(pairs).toString();
}

export function activeView(views: ClientView[], params: URLSearchParams): ClientView | null {
  const now = viewQuery(params);
  return views.find((view) => viewQuery(new URLSearchParams(view.query)) === now) ?? null;
}

export function changedView(base: ClientView | null, params: URLSearchParams): boolean {
  return base !== null && viewQuery(new URLSearchParams(base.query)) !== viewQuery(params);
}

export function cleanViewName(raw: string): string {
  return raw.split(/\s+/).filter(Boolean).join(' ').slice(0, VIEW_NAME_MAX);
}

export function exportPath(format: ExportFormat, search: URLSearchParams): string {
  const next = new URLSearchParams(search);
  for (const key of ['limit', 'after', 'after_key', 'format']) {
    next.delete(key);
  }
  next.set('format', format);
  return `/api/admin/clients/export?${next.toString()}`;
}

export function exportFileName(format: ExportFormat, now: Date): string {
  const pad = (n: number) => String(n).padStart(2, '0');
  return `clients-${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}.${format}`;
}
