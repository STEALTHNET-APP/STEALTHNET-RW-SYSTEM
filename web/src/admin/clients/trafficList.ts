import { NBSP, ago, dateLong, groupDigits, plural, traffic } from '../../lib/format';

export type TrafficPeriod = 'today' | '7' | '30' | 'all';

export type TrafficSort = 'period' | 'limit' | 'total';

export type TrafficRow = {
  client: { id: number; name: string | null; telegram_id: string | null; telegram_username: string | null; email: string | null };
  tariff_name: string | null;
  subscriptions: number;
  period_bytes: number;
  total_bytes: number;
  total_partial: boolean;
  used_bytes: number | null;
  limit_bytes: number | null;
  read_at: string | null;
};

export type TrafficPage = {
  period: TrafficPeriod;
  items: TrafficRow[];
  clients: number;
  bytes: number;
  top_bytes: number;
  since: string | null;
  fresh_at: string | null;
  live: number;
  waiting: number;
  next: number | null;
};

export const PERIODS: Array<[TrafficPeriod, string]> = [
  ['today', 'Сегодня'],
  ['7', '7 дней'],
  ['30', '30 дней'],
  ['all', 'За всё время'],
];

export const PERIOD_WORD: Record<TrafficPeriod, string> = {
  today: 'За сегодня',
  '7': 'За 7 дней',
  '30': 'За 30 дней',
  all: 'За всё время',
};

const SORTS: TrafficSort[] = ['period', 'limit', 'total'];
const LAG_MINUTES = 60;

export function periodOf(params: URLSearchParams): TrafficPeriod | null {
  return PERIODS.find(([key]) => key === params.get('period'))?.[0] ?? null;
}

export function sortOf(params: URLSearchParams): { sort: TrafficSort; up: boolean } {
  const raw = params.get('sort') ?? '';
  const name = raw.replace(/^-/, '') as TrafficSort;
  return SORTS.includes(name) ? { sort: name, up: !raw.startsWith('-') } : { sort: 'period', up: false };
}

export function nextSort(now: { sort: TrafficSort; up: boolean }, column: TrafficSort): string | null {
  const up = now.sort === column && !now.up;
  return column === 'period' && !up ? null : `${up ? '' : '-'}${column}`;
}

export function listPath(params: URLSearchParams, after: number | null, limit: number): string {
  const query = new URLSearchParams();
  for (const key of ['period', 'sort', 'q']) {
    const value = params.get(key)?.trim();
    if (value) {
      query.set(key, value);
    }
  }
  query.set('limit', String(limit));
  if (after) {
    query.set('after', String(after));
  }
  return `/api/admin/traffic?${query}`;
}

export function summary(page: TrafficPage): string {
  const n = page.clients;
  return `${PERIOD_WORD[page.period]} ${groupDigits(n)}${NBSP}${plural(n, 'клиент израсходовал', 'клиента израсходовали', 'клиентов израсходовали')} ${traffic(page.bytes)}`;
}

export function readAgo(iso: string | null): string {
  const text = ago(iso);
  return text.charAt(0).toLowerCase() + text.slice(1);
}

export function stale(iso: string | null, now = Date.now()): boolean {
  return iso !== null && now - new Date(iso).getTime() > LAG_MINUTES * 60_000;
}

function covered(page: TrafficPage, now: number): boolean {
  const days = page.period === 'today' ? 1 : Number(page.period);
  return page.since !== null && now - new Date(page.since).getTime() >= days * 86_400_000;
}

export function notes(page: TrafficPage, now = Date.now()): string[] {
  const out: string[] = [];
  if (page.period === 'all') {
    out.push('Расход по данным Remnawave за всю жизнь подписок клиента.');
  } else if (!page.since) {
    out.push('Расход по дням панель начнёт считать после первой сверки с Remnawave.');
  } else if (!covered(page, now)) {
    out.push(`По дням панель считает с ${dateLong(page.since)}, более раннего расхода в этих числах нет.`);
  }
  if (page.waiting > 0) {
    out.push(`Ещё не сверено подписок: ${groupDigits(page.waiting)} из ${groupDigits(page.live)}.`);
  }
  if (page.period !== 'all' && stale(page.fresh_at, now)) {
    out.push(`У части подписок последняя сверка с Remnawave была ${readAgo(page.fresh_at)} или раньше, поэтому самый свежий расход может быть неполным.`);
  }
  if (page.top_bytes > 0) {
    out.push('Полоса — доля от самого большого расхода в списке.');
  }
  return out;
}

export function limitText(row: TrafficRow): string {
  if (row.subscriptions === 0) {
    return 'нет подписки';
  }
  if (!row.limit_bytes) {
    return 'без лимита';
  }
  return `${Math.round(((row.used_bytes ?? 0) / row.limit_bytes) * 100)}${NBSP}% из ${traffic(row.limit_bytes)}`;
}

export function totalText(row: TrafficRow): string {
  return row.total_partial ? `от ${traffic(row.total_bytes)}` : traffic(row.total_bytes);
}

export function tariffText(row: TrafficRow): string {
  const name = row.tariff_name ?? 'Без тарифа';
  return row.subscriptions > 1 ? `${name} и ещё ${row.subscriptions - 1}` : name;
}

export function barWidth(row: TrafficRow, top: number): number {
  return top > 0 ? Math.max(0.5, Math.min(100, (row.period_bytes / top) * 100)) : 0;
}

export function appended(shown: TrafficRow[], fresh: TrafficRow[]): TrafficRow[] {
  const known = new Set(shown.map((row) => row.client.id));
  return [...shown, ...fresh.filter((row) => !known.has(row.client.id))];
}
