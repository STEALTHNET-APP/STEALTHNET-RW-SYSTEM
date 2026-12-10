export type RulePromo = { percent: number; days: number; repeat_days: number };

export type Lang = 'ru' | 'en';

type Words = { promo: string; discount: string; until: string };

const PLACE = /\{(promo|discount|until)\}/g;

export const PLACES = ['{promo}', '{discount}', '{until}'];

export function lastDay(days: number, lang: Lang = 'ru', now = new Date()): string {
  const end = new Date(now.getFullYear(), now.getMonth(), now.getDate() + days);
  return new Intl.DateTimeFormat(lang === 'en' ? 'en-US' : 'ru-RU', { day: 'numeric', month: 'long' }).format(end);
}

function example(promo: RulePromo, lang: Lang, now: Date): Words {
  const day = lastDay(promo.days, lang, now);
  return {
    promo: lang === 'en' ? 'SALE-EXAMPLE' : 'SALE-ПРИМЕР',
    discount: `${promo.percent}%`,
    until: lang === 'en' ? `until ${day}` : `до ${day}`,
  };
}

function plain(text: string, words: Words): string {
  return text.replace(PLACE, (_, name: string) => words[name as keyof Words]);
}

function line(words: Words, lang: Lang): string {
  return lang === 'en'
    ? `Your promo code: <code>${words.promo}</code> — ${words.discount} off, valid ${words.until}.`
    : `Ваш промокод: <code>${words.promo}</code> — скидка ${words.discount}, действует ${words.until}.`;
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
