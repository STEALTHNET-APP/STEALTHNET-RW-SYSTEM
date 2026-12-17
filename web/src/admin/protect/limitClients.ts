import { count, dateTime } from '../../lib/format';
import { personName, type Person } from '../home/model';
import type { Period, Restriction } from './model';

export type RuleClient = { id: number; client: Person | null };

export type SkipHold = { kind: 'rule' | 'quota'; id: number; until: string };

export type SkippedClient = RuleClient & { holds: SkipHold[] };

export const HOLD_HOURS_MAX = 720;
export const HOLD_HOURS_DEFAULT = 72;

const NAMES_SHOWN = 3;

const PERIOD_HOURS: Record<Period, number> = { day: 24, week: 168 };

export function clientNames(clients: RuleClient[]): string {
  const shown = clients.slice(0, NAMES_SHOWN).map((c) => personName(c.client, c.id));
  const rest = clients.length - shown.length;
  return rest > 0 ? `${shown.join(', ')} и ещё ${rest}` : shown.join(', ');
}

export function hoursOf(value: string): number | null {
  const hours = Number(value.trim());
  return value.trim() && Number.isInteger(hours) && hours >= 1 && hours <= HOLD_HOURS_MAX ? hours : null;
}

export function hoursText(hours: number): string {
  return hours % 24 === 0 ? count(hours / 24, 'сутки', 'суток', 'суток') : count(hours, 'час', 'часа', 'часов');
}

export function holdNotes(restriction: Restriction, period: Period, hours: number | null): string[] {
  if (restriction === 'none') {
    return [];
  }
  const notes: string[] = [];
  if (hours !== null && hours < PERIOD_HOURS[period]) {
    notes.push(
      period === 'week'
        ? 'За неделю правило срабатывает один раз. Если доступ вернётся раньше понедельника, до конца недели этот клиент качает без ограничений.'
        : 'За сутки правило срабатывает один раз. Если доступ вернётся раньше полуночи, до конца суток этот клиент качает без ограничений.',
    );
  }
  if (hours !== null && hours > PERIOD_HOURS.day && restriction === 'squad') {
    notes.push('Если клиент и в другом скваде превысит порог в новом периоде, срок начнётся заново.');
  }
  if (restriction === 'disable') {
    notes.push('Пока подписка выключена, клиент не может её оплатить, а автопродление не срабатывает.');
  }
  return notes;
}

export function skipText(ids: number[]): string | null {
  const unique = [...new Set(ids)].sort((a, b) => a - b);
  return unique.length ? unique.join(', ') : null;
}

export function holdText(hold: SkipHold): string {
  const until = dateTime(hold.until).toLowerCase();
  return hold.kind === 'quota' ? `Сквад снят квотой до ${until}` : `Доступ уже ограничен до ${until}`;
}
