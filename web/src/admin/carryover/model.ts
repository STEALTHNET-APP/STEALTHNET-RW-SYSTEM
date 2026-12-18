import { ApiError } from '../../lib/api';

export const ROOT = '/api/admin/m/carryover';

export type Status = 'open' | 'approved' | 'rejected' | 'cancelled';

export type Filter = 'open' | 'decided' | 'all';

export const FILTERS: Array<[Filter, string]> = [
  ['open', 'Ждут решения'],
  ['decided', 'Решённые'],
  ['all', 'Все'],
];

export type Person = { id: number; name: string | null; username: string | null; email: string | null };

export type HeldSub = { id: number; tariff: string | null; expire_at: string | null; active: boolean };

export type Shot = { id: number; width: number | null; height: number | null; size: number };

export type AdminRequest = {
  id: number;
  client: Person;
  service: string;
  ends_on: string;
  message: string | null;
  status: Status;
  created_at: string;
  decided_at: string | null;
  decided_by: string | null;
  days: number | null;
  tariff: string | null;
  answer: string | null;
  files: Shot[];
  paid_before: boolean;
  subscriptions: HeldSub[];
};

export type GrantTariff = { id: number; name: string; ready: boolean };

export type Listing = { items: AdminRequest[]; counts: { open: number; approved: number; rejected: number }; tariffs: GrantTariff[]; default_tariff: number | null; max_days: number };

export const STATUS: Record<Status, { text: string; tone: string }> = {
  open: { text: 'Ждёт решения', tone: 'warn' },
  approved: { text: 'Одобрена', tone: 'ok' },
  rejected: { text: 'Отклонена', tone: 'bad' },
  cancelled: { text: 'Отозвана клиентом', tone: 'muted' },
};

export function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function personName(person: Person): string {
  return person.name || (person.username ? `@${person.username}` : '') || person.email || `Клиент №${person.id}`;
}

const DAY = 86_400_000;

export function daysUntil(endsOn: string, today: Date = new Date()): number {
  const [y, m, d] = endsOn.split('-').map(Number);
  const end = Date.UTC(y ?? 1970, (m ?? 1) - 1, d ?? 1);
  const start = Date.UTC(today.getFullYear(), today.getMonth(), today.getDate());
  return Math.round((end - start) / DAY);
}

export function suggestedDays(request: AdminRequest, maxDays: number, today: Date = new Date()): number {
  const left = Math.max(0, daysUntil(request.ends_on, today));
  return maxDays > 0 ? Math.min(left, maxDays) : left;
}

export function dayWord(n: number): string {
  const mod10 = n % 10;
  const mod100 = n % 100;
  if (mod10 === 1 && mod100 !== 11) {
    return 'день';
  }
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) {
    return 'дня';
  }
  return 'дней';
}

export function daysText(n: number): string {
  return `${n} ${dayWord(n)}`;
}

export function summaryText(counts: Listing['counts']): string {
  if (counts.open === 0) {
    return 'Новых заявок нет';
  }
  return counts.open === 1 ? 'Ждёт решения 1 заявка' : `Ждут решения: ${counts.open}`;
}

export function fileUrl(id: number): string {
  return `${ROOT}/files/${id}`;
}
