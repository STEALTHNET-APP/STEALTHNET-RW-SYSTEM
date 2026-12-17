import type { Lang } from '../../lib/i18n';
import { parseTg, tgLength, tgPlain } from '../../lib/tgMarkup';

export type Words = { ru: string; en?: string | null };
export type Question = { on: boolean; question: Words; answer: Words };
export type Faq = { on: boolean; items: Question[] };
export type FaqLimits = { items: number; question: number; answer: number };
export type FaqView = Faq & { limits: FaqLimits; english: boolean; landing: Question[] };

export const FAQ_API = '/api/admin/settings/faq';
export const ANSWER_RAW_MAX = 8000;

export function blankQuestion(): Question {
  return { on: true, question: { ru: '' }, answer: { ru: '' } };
}

export function setWords(words: Words, lang: Lang, value: string): Words {
  return lang === 'en' ? { ...words, en: value } : { ...words, ru: value };
}

function cleanWords(words: Words): Words {
  const en = words.en?.trim();
  return en ? { ru: words.ru, en: words.en } : { ru: words.ru };
}

export function canonical(faq: Faq): Faq {
  return { on: faq.on, items: faq.items.map((item) => ({ on: item.on, question: cleanWords(item.question), answer: cleanWords(item.answer) })) };
}

export function sameFaq(a: Faq, b: Faq): boolean {
  return JSON.stringify(canonical(a)) === JSON.stringify(canonical(b));
}

export function fromView(view: FaqView): Faq {
  return canonical(view);
}

function lineProblem(text: string, max: number): string | null {
  const length = Array.from(text.trim()).length;
  return length > max ? `вопрос длиннее ${max} знаков` : null;
}

function answerProblem(html: string, max: number): string | null {
  if (parseTg(html).problem) {
    return 'в разметке ответа ошибка';
  }
  return tgLength(html) > max || html.trim().length > ANSWER_RAW_MAX ? 'ответ слишком длинный' : null;
}

export function questionProblem(item: Question, limits: FaqLimits): string | null {
  if (!item.question.ru.trim()) {
    return item.question.en?.trim() ? 'напишите вопрос и на русском' : 'напишите вопрос';
  }
  if (!tgPlain(item.answer.ru).trim()) {
    return item.answer.en?.trim() ? 'напишите ответ и на русском' : 'напишите ответ';
  }
  const own = lineProblem(item.question.ru, limits.question) ?? answerProblem(item.answer.ru, limits.answer);
  if (own) {
    return own;
  }
  const english = lineProblem(item.question.en ?? '', limits.question) ?? answerProblem(item.answer.en ?? '', limits.answer);
  return english ? `английский: ${english}` : null;
}

export function untranslated(item: Question): boolean {
  return !item.question.en?.trim() || !tgPlain(item.answer.en ?? '').trim();
}
