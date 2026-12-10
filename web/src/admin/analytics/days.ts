import type { Days, Step, Unit } from './model';

const MONTHS = ['Январь', 'Февраль', 'Март', 'Апрель', 'Май', 'Июнь', 'Июль', 'Август', 'Сентябрь', 'Октябрь', 'Ноябрь', 'Декабрь'];
const GEN = ['января', 'февраля', 'марта', 'апреля', 'мая', 'июня', 'июля', 'августа', 'сентября', 'октября', 'ноября', 'декабря'];
const SHORT = ['янв', 'фев', 'мар', 'апр', 'мая', 'июн', 'июл', 'авг', 'сен', 'окт', 'ноя', 'дек'];
const WEEK = ['вс', 'пн', 'вт', 'ср', 'чт', 'пт', 'сб'];

function parse(day: string): Date {
  const [y = 1970, m = 1, d = 1] = day.split('-').map(Number);
  return new Date(y, m - 1, d);
}

export function stepNames(step: Step): { head: string; average: string; averageLong: string } {
  if (step === 'month') {
    return { head: 'Месяц', average: 'В среднем', averageLong: 'В среднем за месяц' };
  }
  if (step === 'week') {
    return { head: 'Неделя', average: 'В среднем', averageLong: 'В среднем за неделю' };
  }
  return { head: 'День', average: 'В среднем', averageLong: 'В среднем за день' };
}

export function bucketLabel(from: string, to: string, step: Step, today: string): { main: string; week?: string } {
  const a = parse(from);
  const b = parse(to);
  const year = from.slice(0, 4) === today.slice(0, 4) ? '' : ` ${a.getFullYear()}`;
  if (step === 'day' || from === to) {
    return { main: `${a.getDate()} ${year ? `${SHORT[a.getMonth()]}${year}` : GEN[a.getMonth()]}`, week: WEEK[a.getDay()] };
  }
  if (step === 'month') {
    return { main: `${MONTHS[a.getMonth()]} ${a.getFullYear()}` };
  }
  const left = a.getMonth() === b.getMonth() ? `${a.getDate()}` : `${a.getDate()} ${SHORT[a.getMonth()]}`;
  return { main: `${left} – ${b.getDate()} ${SHORT[b.getMonth()]}${year}` };
}

const STEPS: Array<[Step, string]> = [
  ['day', 'По дням'],
  ['week', 'По неделям'],
  ['month', 'По месяцам'],
];

export const MAX_ROWS = 400;

export function stepsFor(from: string, to: string): Array<[Step, string]> {
  const days = Math.round((Date.parse(to) - Date.parse(from)) / 86_400_000) + 1;
  return STEPS.filter(([s]) => (s === 'day' ? days <= MAX_ROWS : s === 'week' ? days >= 8 && days <= MAX_ROWS * 7 : days >= 32));
}

export function daysRows(days: Days, step: Step, plain: (value: number | null, unit: Unit) => string): string[][] {
  const names = stepNames(step);
  const line = (title: string, cells: Array<number | null>) => [title, ...days.columns.map((col, i) => plain(cells[i] ?? null, col.unit))];
  return [
    [names.head, ...days.columns.map((col) => col.title)],
    line('Итого', days.total),
    ...(days.average ? [line(names.averageLong, days.average)] : []),
    ...days.rows.map((r) => line(step === 'day' || r.from === r.to ? r.from : `${r.from} – ${r.to}`, r.cells)),
  ];
}
