import { count, plural } from '../../lib/format';
import type { Person } from '../home/model';
import type { Forecast } from './shareTime';

export type Step = 'warn' | 'drop' | 'suspend';

export const STEPS: Step[] = ['warn', 'drop', 'suspend'];

export type Rules = {
  score: number;
  warn: boolean;
  drop: boolean;
  suspend: boolean;
  hours: number;
  pause_hours: number;
  spare_paying: boolean;
  hourly: number;
};

export type Measures = Rules & {
  halted_at: string | null;
  waiting: number;
  suspended: number;
  month: Forecast[];
  since: string | null;
};

export type Target = { subscription_id: number; client_id: number; client: Person | null; score: number; paying: boolean };

export type MeasuresPreview = {
  confirm: boolean;
  now: number;
  now_paying: number;
  month: number;
  month_paying: number;
  clients: Target[];
};

export const SCORES = { min: 50, max: 95, step: 5 };

export const RANGES = {
  pause_hours: { min: 1, max: 168, label: 'Перерыв между мерами' },
  hours: { min: 1, max: 720, label: 'На сколько выключать' },
  hourly: { min: 1, max: 500, label: 'Новых нарушителей в час' },
};

export type Field = keyof typeof RANGES;

export function rulesOf(measures: Rules): Rules {
  const { score, warn, drop, suspend, hours, pause_hours, spare_paying, hourly } = measures;
  return { score, warn, drop, suspend, hours, pause_hours, spare_paying, hourly };
}

export function anyOn(rules: Rules): boolean {
  return STEPS.some((step) => rules[step]);
}

export function hoursText(hours: number): string {
  if (hours === 24) {
    return 'сутки';
  }
  return hours % 24 === 0 ? count(hours / 24, 'день', 'дня', 'дней') : count(hours, 'час', 'часа', 'часов');
}

export function leadText(rules: Rules): string {
  if (!anyOn(rules)) {
    return 'Пока ничего: панель только показывает подозрения';
  }
  return `Для подписок, у которых ${count(rules.score, 'балл', 'балла', 'баллов')} и больше`;
}

export function stepTitle(step: Step, rules: Rules): string {
  if (step === 'warn') {
    return 'Предупредить клиента';
  }
  return step === 'drop' ? 'Сбросить подключения' : `Выключить подписку на ${hoursText(rules.hours)}`;
}

const AFTER: Record<Step, string> = { warn: 'предупреждения', drop: 'сброса', suspend: 'выключения' };

export function stepNote(step: Step, rules: Rules): string {
  if (step === 'warn') {
    return 'Сообщение в бот или на почту';
  }
  const before = STEPS.slice(0, STEPS.indexOf(step))
    .reverse()
    .find((earlier) => rules[earlier]);
  const when = before ? `Если через ${hoursText(rules.pause_hours)} после ${AFTER[before]} повторится` : 'Сразу, без предупреждения';
  return step === 'drop' ? when : `${when}. Потом доступ вернётся сам`;
}

export function askTitle(step: Step | 'paying' | 'form'): string {
  switch (step) {
    case 'warn':
      return 'Предупреждать клиентов?';
    case 'drop':
      return 'Сбрасывать подключения?';
    case 'suspend':
      return 'Выключать подписки?';
    case 'paying':
      return 'Применять меры и к платящим?';
    default:
      return 'Сохранить?';
  }
}

function paying(total: number, paid: number): string {
  if (total === 1) {
    return paid === 0 ? ' на пробном периоде' : ', который платит';
  }
  if (paid === 0) {
    return ', платящих среди них нет';
  }
  return paid === total ? ', все платят' : `, из них ${plural(paid, 'платит', 'платят', 'платят')} ${paid}`;
}

export function nowText(preview: MeasuresPreview): string {
  return preview.now === 0
    ? 'Прямо сейчас никого не заденет.'
    : `Прямо сейчас заденет ${count(preview.now, 'клиента', 'клиентов', 'клиентов')}${paying(preview.now, preview.now_paying)}`;
}

export function monthText(preview: MeasuresPreview): string {
  return preview.month === 0
    ? 'За 30 дней таких клиентов не было.'
    : `За 30 дней мера коснулась бы ${count(preview.month, 'клиента', 'клиентов', 'клиентов')}${paying(preview.month, preview.month_paying)}.`;
}

export function people(preview: MeasuresPreview, shown: number): { list: Target[]; more: number } {
  const seen = new Set<number>();
  const list = preview.clients.filter((target) => !seen.has(target.client_id) && seen.add(target.client_id)).slice(0, shown);
  return { list, more: Math.max(0, preview.now - list.length) };
}

export function offText(measures: Measures): string | null {
  return measures.suspended === 0
    ? null
    : `Сейчас ${measures.suspended === 1 ? 'выключена' : 'выключено'} ${count(measures.suspended, 'подписка', 'подписки', 'подписок')}: доступ вернётся в течение пары минут.`;
}

export function resumeText(waiting: number): string {
  return waiting === 0 ? 'Сейчас они никого не коснутся.' : `При следующей проверке они коснутся ${count(waiting, 'клиента', 'клиентов', 'клиентов')}.`;
}

export function scoreText(list: Forecast[], score: number): string {
  const found = list.find((item) => item.threshold === score);
  if (!found || found.clients === 0) {
    return 'За 30 дней столько баллов никто не набрал';
  }
  return `За 30 дней столько баллов ${found.clients === 1 ? 'набрал' : 'набрали'} ${count(found.clients, 'клиент', 'клиента', 'клиентов')}${paying(found.clients, found.paying)}`;
}

export function numberOf(text: string): number | null {
  const clean = text.trim();
  return /^\d{1,4}$/.test(clean) ? Number(clean) : null;
}

export function fieldProblem(field: Field, value: number | null): string | null {
  const { min, max, label } = RANGES[field];
  return value === null || value < min || value > max ? `«${label}»: целое число от ${min} до ${max}` : null;
}
