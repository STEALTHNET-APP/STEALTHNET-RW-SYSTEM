export const BASE = '/api/admin/m/leaving';
export const ROOT = '/admin/m/leaving';
export const WHY = `${ROOT}/why`;

export type Texts = { ru: string; en: string };

export type Then = 'thanks' | 'renew' | 'support' | 'words';

export type AnswerOption = { key: string; title: Texts; reply: Texts; then: Then };

export type Form = { question: Texts; options: AnswerOption[]; thanks: Texts; days: number; trials: boolean };

export type EarlierRun = {
  state: 'running' | 'done' | 'stopped';
  total: number;
  queued: number;
  sent: number;
  blocked: number;
  failed: number;
  waiting: number;
  error: string | null;
  wait: string | null;
  last_at: string | null;
  started_at: string;
  finished_at: string | null;
};

export type Limits = {
  days: number;
  options_min: number;
  options_max: number;
  title: number;
  reply: number;
  again_days: number;
  earlier_days: number[];
};

export type State = { form: Form; english: boolean; broadcasts: boolean; earlier: EarlierRun | null; limits: Limits };

export type AnswerCount = { key: string; title: string; count: number };

export type Slice = { tariff_id?: number; tariff?: string; month?: string; asked: number; answered: number; answers: Record<string, number> };

export type Report = { asked: number; answered: number; answers: AnswerCount[]; tariffs: Slice[]; months: Slice[] };

export type Person = { client_id: number; name: string; tariff: string | null; answer: string; title: string; words: string | null; at: string };

export type People = { total: number; page: number; more: boolean; items: Person[] };

export type Lang = 'ru' | 'en';

export const THEN: Array<{ key: Then; title: string }> = [
  { key: 'thanks', title: 'Только текст' },
  { key: 'renew', title: 'Кнопка «Продлить»' },
  { key: 'support', title: 'Кнопка «В поддержку»' },
  { key: 'words', title: 'Попросить написать' },
];

export const PERIODS: Array<{ key: string; title: string }> = [
  { key: '30', title: 'За 30 дней' },
  { key: '90', title: 'За 90 дней' },
  { key: '365', title: 'За год' },
  { key: '', title: 'За всё время' },
];

const MONTHS = ['Январь', 'Февраль', 'Март', 'Апрель', 'Май', 'Июнь', 'Июль', 'Август', 'Сентябрь', 'Октябрь', 'Ноябрь', 'Декабрь'];

export function monthText(day: string): string {
  const [year, month] = day.split('-');
  return `${MONTHS[Number(month) - 1] ?? month} ${year}`;
}

export function percent(part: number, whole: number): number {
  return whole > 0 ? Math.round((part / whole) * 100) : 0;
}

export function newKey(taken: string[]): string {
  let number = 1;
  while (taken.includes(`own${number}`)) {
    number += 1;
  }
  return `own${number}`;
}

export function moved<T>(list: T[], from: number, to: number): T[] {
  if (to < 0 || to >= list.length) {
    return list;
  }
  const next = [...list];
  const [item] = next.splice(from, 1);
  next.splice(to, 0, item as T);
  return next;
}

export function sliceRows(slices: Slice[], answer: string): Array<{ label: string; hits: number; answered: number }> {
  return slices
    .filter((slice) => slice.answered > 0)
    .map((slice) => ({
      label: slice.month ? monthText(slice.month) : (slice.tariff ?? ''),
      hits: slice.answers[answer] ?? 0,
      answered: slice.answered,
    }));
}

export function totalOf(rows: Array<{ hits: number; answered: number }>): { hits: number; answered: number } {
  return rows.reduce((sum, row) => ({ hits: sum.hits + row.hits, answered: sum.answered + row.answered }), { hits: 0, answered: 0 });
}

export function formProblem(form: Form, limits: Limits): string | null {
  if (!Number.isInteger(form.days) || form.days < 1 || form.days > limits.days) {
    return `Когда спрашивать: число дней от 1 до ${limits.days}`;
  }
  if (!form.question.ru.trim()) {
    return 'Напишите вопрос';
  }
  const titles = new Set<string>();
  for (const [index, option] of form.options.entries()) {
    const title = option.title.ru.trim().toLowerCase();
    if (!title) {
      return `Вариант ${index + 1}: напишите надпись`;
    }
    if (titles.has(title)) {
      return 'Надписи вариантов повторяются';
    }
    titles.add(title);
    if (!option.reply.ru.trim()) {
      return `Вариант ${index + 1}: напишите, что ответит бот`;
    }
  }
  if (!form.thanks.ru.trim()) {
    return 'Напишите слова благодарности';
  }
  return null;
}

export function progress(run: EarlierRun | null): { passed: number; total: number } | null {
  if (!run || (run.state !== 'running' && run.waiting === 0)) {
    return null;
  }
  const passed = run.sent + run.blocked + run.failed;
  const known = passed + run.waiting;
  return { passed, total: run.state === 'running' ? Math.max(run.total, known) : known };
}

export function writeLink(answer: string, title: string): string {
  return `/admin/m/broadcast/new?${new URLSearchParams({ leaving: answer, reason: title }).toString()}`;
}
