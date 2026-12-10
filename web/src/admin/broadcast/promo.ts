import type { Money } from '../../lib/format';
import type { Currency } from '../../lib/types';

export type RulePromo = { percent: number; days: number; repeat_days: number; amount?: Money | null };

export type Lang = 'ru' | 'en';

type Words = { promo: string; discount: string; until: string };

const PLACE = /\{(promo|discount|until)\}/g;

export const PLACES = ['{promo}', '{discount}', '{until}'];

const NBSP = ' ';

const LINES: Record<Lang, string> = {
  ru: 'Ваш промокод: {promo} — скидка {discount}, действует {until}.',
  en: 'Your promo code: {promo} — {discount} off, valid {until}.',
};

export function lastDay(days: number, lang: Lang = 'ru', now = new Date()): string {
  const end = new Date(now.getFullYear(), now.getMonth(), now.getDate() + days);
  return new Intl.DateTimeFormat(lang === 'en' ? 'en-US' : 'ru-RU', { day: 'numeric', month: 'long' }).format(end);
}

export function sumText({ minor, currency }: Money, lang: Lang = 'ru'): string {
  const whole = String(Math.floor(minor / 100)).replace(/\B(?=(\d{3})+(?!\d))/g, lang === 'en' ? ',' : NBSP);
  if (currency === 'RUB') {
    return lang === 'en' ? `₽${whole}` : `${whole}${NBSP}₽`;
  }
  return minor % 100 ? `$${whole}.${String(minor % 100).padStart(2, '0')}` : `$${whole}`;
}

export function discountText(promo: RulePromo, lang: Lang = 'ru'): string {
  return promo.amount ? sumText(promo.amount, lang) : `${promo.percent}%`;
}

export function readSum(raw: string, currency: Currency, max: number): Money | null {
  const clean = raw.replace(/\s/g, '').replace(',', '.');
  const found = (currency === 'RUB' ? /^(\d{1,9})$/ : /^(\d{1,9})(?:\.(\d{1,2}))?$/).exec(clean);
  if (!found) {
    return null;
  }
  const minor = Number(found[1]) * 100 + Number((found[2] ?? '').padEnd(2, '0'));
  return minor >= 1 && minor <= max * 100 ? { minor, currency } : null;
}

export function sumInput({ minor }: Money): string {
  const cents = minor % 100;
  return `${Math.floor(minor / 100)}${cents ? `.${String(cents).padStart(2, '0')}` : ''}`;
}

export function firstSum(saved: Money | null | undefined, currency: Currency): string {
  if (saved) {
    return saved.currency === currency ? sumInput(saved) : '';
  }
  return currency === 'RUB' ? '100' : '1';
}

export function promoBody(promo: RulePromo | null): RulePromo | null {
  if (!promo) {
    return null;
  }
  const { percent, days, repeat_days, amount } = promo;
  const base: RulePromo = { percent, days, repeat_days };
  if (amount) {
    base.amount = { minor: amount.minor, currency: amount.currency };
  }
  return base;
}

export function hasCode(text: string): boolean {
  return text.replace(/<[^<>]*>/g, '').includes('{promo}');
}

export function codeFor(text: string, start: number, end: number): string {
  const head = /(?:^|\s|[«„“"'([]|<[a-z][^<>]*>)$/i.test(text.slice(0, start)) ? '' : ' ';
  const tail = /^(?:$|\s|[.,:;!?»”"')\]]|<\/)/.test(text.slice(end)) ? '' : ' ';
  return `${head}{promo}${tail}`;
}

export function withLine(text: string, lang: Lang): string {
  if (hasCode(text)) {
    return text;
  }
  const body = text.trimEnd();
  return body ? `${body}\n\n${LINES[lang]}` : LINES[lang];
}

export function withoutLine(text: string, lang: Lang): string {
  const own = LINES[lang];
  let out = text;
  let from = out.indexOf(own);
  while (from >= 0) {
    const before = out.slice(0, from);
    const after = out.slice(from + own.length);
    if (/(^|\s)$/.test(before) && /^(\s|$)/.test(after)) {
      const head = before.trimEnd();
      const tail = after.trimStart();
      out = head && tail ? head + before.slice(head.length) + tail : head + tail;
      from = out.indexOf(own);
    } else {
      from = out.indexOf(own, from + own.length);
    }
  }
  return out;
}

function example(promo: RulePromo, lang: Lang, now: Date): Words {
  const day = lastDay(promo.days, lang, now);
  return {
    promo: lang === 'en' ? 'SALE-EXAMPLE' : 'SALE-ПРИМЕР',
    discount: discountText(promo, lang),
    until: lang === 'en' ? `until ${day}` : `до ${day}`,
  };
}

function plain(text: string, words: Words): string {
  return text.replace(PLACE, (_, name: string) => words[name as keyof Words]);
}

function line(words: Words, lang: Lang): string {
  return plain(LINES[lang], { ...words, promo: `<code>${words.promo}</code>` });
}

export function subjectSample(subject: string, promo: RulePromo, lang: Lang, now = new Date()): string {
  return plain(subject, example(promo, lang, now));
}

export function textSample(text: string, promo: RulePromo, lang: Lang, now = new Date()): string {
  if (!text.trim()) {
    return text;
  }
  const words = example(promo, lang, now);
  let depth = 0;
  let placed = false;
  const filled = text.trim().replace(/<[^<>]*>|\{(promo|discount|until)\}/g, (found, name: string | undefined) => {
    if (name === undefined) {
      const tag = /^<(\/?)(?:code|pre)\b/i.exec(found);
      if (tag) {
        depth = tag[1] ? Math.max(0, depth - 1) : depth + 1;
      }
      return plain(found, words);
    }
    if (name !== 'promo') {
      return words[name as keyof Words];
    }
    placed = true;
    return depth > 0 ? words.promo : `<code>${words.promo}</code>`;
  });
  return placed ? filled : `${filled}\n\n${line(words, lang)}`;
}

export function strayPlace(...texts: string[]): string | null {
  return PLACES.find((place) => texts.some((text) => text.includes(place))) ?? null;
}
