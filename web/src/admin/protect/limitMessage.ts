import { traffic } from '../../lib/format';
import { parseTg, problemText } from '../../lib/tgMarkup';
import type { Period, Restriction } from './model';

export type Lang = 'ru' | 'en';

export type MessageVar = { name: string; hint: string };

export type CommonText = { title: string; ru: string; en: string; vars: MessageVar[] };

export type CommonTexts = { warning: CommonText; restricted: CommonText };

export type MessageDraft = { own: boolean; ru: string; en: string };

export type MessageRules = { vars: MessageVar[]; max: number };

export type MessageLook = { period: Period; gb: number; offset: number; now: Date; hold?: number | null };

const GIB = 1024 ** 3;
const SAMPLE_OVER = 1.12;
const SAMPLE_GB = 100;
const SAMPLE_CLIENT = { id: '42', user: '@morozov_a' };

export const SAMPLE_PLAN: Record<Lang, { tariff: string; sub_index: string }> = {
  ru: { tariff: '🚀 Стандарт', sub_index: '1' },
  en: { tariff: '🚀 Standard', sub_index: '1' },
};

export function commonOf(texts: CommonTexts, restriction: Restriction): CommonText {
  return restriction === 'none' ? texts.warning : texts.restricted;
}

export function windowEnd(period: Period, offset: number, now: Date): Date {
  const local = new Date(now.getTime() + offset * 60_000);
  const days = period === 'day' ? 1 : 7 - ((local.getUTCDay() + 6) % 7);
  return new Date(Date.UTC(local.getUTCFullYear(), local.getUTCMonth(), local.getUTCDate() + days));
}

function size(gb: number, lang: Lang): string {
  const text = traffic(gb * GIB);
  return lang === 'en' ? text.replace('ТБ', 'TB').replace('ГБ', 'GB').replace(',', '.') : text;
}

export function holdEnd(look: MessageLook): Date {
  return look.hold ? new Date(look.now.getTime() + look.hold * 3_600_000 + look.offset * 60_000) : windowEnd(look.period, look.offset, look.now);
}

function untilText(at: Date, lang: Lang): string {
  const two = (value: number) => String(value).padStart(2, '0');
  const time = `${two(at.getUTCHours())}:${two(at.getUTCMinutes())}`;
  if (lang === 'en') {
    return `${at.toLocaleDateString('en-GB', { day: 'numeric', month: 'long', timeZone: 'UTC' })}, ${time}`;
  }
  return `${two(at.getUTCDate())}.${two(at.getUTCMonth() + 1)} в ${time}`;
}

export function sampleValues(look: MessageLook, lang: Lang): Record<string, string> {
  const gb = Number.isFinite(look.gb) && look.gb > 0 ? look.gb : SAMPLE_GB;
  const week = look.period === 'week';
  const words: Record<Lang, [string, string]> = {
    ru: week ? ['На этой неделе', 'в неделю'] : ['Сегодня', 'в сутки'],
    en: week ? ['This week', 'per week'] : ['Today', 'per day'],
  };
  const [when, per] = words[lang];
  return {
    ...SAMPLE_CLIENT,
    ...SAMPLE_PLAN[lang],
    when,
    per,
    used: size(gb * SAMPLE_OVER, lang),
    limit: size(gb, lang),
    until: untilText(holdEnd(look), lang),
  };
}

export function fillText(template: string, values: Record<string, string>): string {
  return template.trim().replace(/\{([a-z0-9_]{1,32})\}/g, (whole, name: string) => values[name] ?? whole);
}

export function messageProblem(value: string, { vars, max }: MessageRules): string | null {
  const text = value.trim();
  if (messageLength(text) > max) {
    return `длиннее ${max} знаков`;
  }
  for (const [raw, name] of text.matchAll(/\{([a-z0-9_]{1,32})\}/g)) {
    if (!vars.some((v) => v.name === name)) {
      return `подстановки ${raw} здесь нет, можно: ${vars.map((v) => `{${v.name}}`).join(', ')}`;
    }
  }
  const { problem } = parseTg(text);
  return problem ? problemText(problem) : null;
}

export function sampleText(template: string, vars: MessageVar[], look: MessageLook, lang: Lang): string {
  const values = sampleValues(look, lang);
  return fillText(template, Object.fromEntries(vars.map((v) => [v.name, values[v.name] ?? `{${v.name}}`])));
}

export function messageLength(value: string): number {
  return [...value.trim()].length;
}

export function draftProblem(draft: MessageDraft, rules: MessageRules | null): { lang: Lang; text: string } | null {
  if (!draft.own) {
    return null;
  }
  if (!draft.ru.trim()) {
    return { lang: 'ru', text: 'Напишите сообщение клиенту или выберите «Общий текст»' };
  }
  if (!rules) {
    return null;
  }
  const ru = messageProblem(draft.ru, rules);
  if (ru) {
    return { lang: 'ru', text: `Сообщение клиенту: ${ru}` };
  }
  const en = messageProblem(draft.en, rules);
  return en ? { lang: 'en', text: `Сообщение клиенту на английском: ${en}` } : null;
}

export function startOwn(draft: MessageDraft, common: CommonText | null): MessageDraft {
  return { ...draft, own: true, ru: draft.ru.trim() ? draft.ru : (common?.ru ?? '') };
}

export function followCommon(draft: MessageDraft, before: CommonText, after: CommonText): MessageDraft {
  return draft.ru.trim() === before.ru.trim() ? { ...draft, ru: after.ru } : draft;
}
