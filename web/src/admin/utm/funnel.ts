import type { Money } from '../../lib/format';
import type { LinkRow, Stat } from './model';

export const EARLY_DAYS = 30;

export type StepKey = 'arrived' | 'trials' | 'connected' | 'paid';

export type Step = { key: StepKey; title: string; value: number; share: number | null };

type Counts = Pick<Stat, 'registrations' | 'trials' | 'connected' | 'paid'>;

export function funnel(s: Counts, trials: boolean): Step[] {
  const base = s.registrations;
  const share = (v: number) => (base > 0 ? (v / base) * 100 : null);
  const steps: Step[] = [{ key: 'arrived', title: 'Пришли', value: base, share: null }];
  if (trials) {
    steps.push({ key: 'trials', title: 'Попробовали', value: s.trials, share: share(s.trials) });
  }
  steps.push({ key: 'connected', title: 'Подключились', value: s.connected, share: share(s.connected) });
  steps.push({ key: 'paid', title: 'Оплатили', value: s.paid, share: share(s.paid) });
  return steps;
}

export function ageDays(since: string | null | undefined, now: number): number | null {
  if (!since) {
    return null;
  }
  const at = Date.parse(since);
  if (Number.isNaN(at)) {
    return null;
  }
  return Math.max(0, Math.floor((now - at) / 86_400_000));
}

export function early(days: number | null): boolean {
  return days !== null && days < EARLY_DAYS;
}

function plural(n: number, one: string, few: string, many: string): string {
  const n10 = n % 10;
  const n100 = n % 100;
  if (n10 === 1 && n100 !== 11) {
    return one;
  }
  if (n10 >= 2 && n10 <= 4 && (n100 < 12 || n100 > 14)) {
    return few;
  }
  return many;
}

export function ageText(days: number): string {
  return `${days} ${plural(days, 'день', 'дня', 'дней')}`;
}

export function costOf(row: { link: Pick<LinkRow['link'], 'budget'>; spent?: LinkRow['spent'] }): Money | undefined {
  return row.spent && row.spent.count > 0 ? row.spent.amount : row.link.budget;
}

export type Payback = {
  spent: number;
  perArrived: number | null;
  perPaid: number | null;
  returned: number;
  share: number;
};

export function payback(spent: number, s: { registrations: number; paid: number; revenue_all?: number }): Payback {
  const returned = Math.max(0, s.revenue_all ?? 0);
  return {
    spent,
    perArrived: s.registrations > 0 ? Math.round(spent / s.registrations) : null,
    perPaid: s.paid > 0 ? Math.round(spent / s.paid) : null,
    returned,
    share: spent > 0 ? (returned / spent) * 100 : 0,
  };
}

export function paybackText(p: Payback, money: (minor: number) => string): string {
  if (p.returned >= p.spent) {
    const over = p.returned - p.spent;
    return over > 0 ? `Окупилась: вернулось ${money(p.returned)}, на ${money(over)} больше, чем потрачено.` : `Окупилась: вернулось ровно ${money(p.spent)}.`;
  }
  if (p.returned === 0) {
    return `Выручки пока нет: до окупаемости ${money(p.spent)}.`;
  }
  return `Вернулось ${money(p.returned)} из ${money(p.spent)}, до окупаемости ${money(p.spent - p.returned)}.`;
}
