import type { Money } from '../../lib/format';
import type { Currency } from '../../lib/types';

export type RulePromo = { percent: number; days: number; repeat_days: number; amount?: Money | null; personal?: { once: boolean } | null };

export type Offer = 'promo' | 'personal';

export type Shape = Pick<RulePromo, 'days' | 'personal'>;

export type Lang = 'ru' | 'en';

type Words = { promo: string; discount: string; until: string };

const PLACE = /\{(promo|discount|until)\}/g;

export const PLACES = ['{promo}', '{discount}', '{until}'];

const NBSP = ' ';

const CODE: Shape = { days: 7 };

const CODE_BLOCKS: Record<Lang, [string, string, string]> = {
  ru: [
    'Ваш промокод: {promo} — скидка {discount}, действует {until}.',
    'Ваш промокод: {promo}\nВведите его при оплате, он действует {until}.',
    'Промокод {promo} действует {until}.',
  ],
  en: [
    'Your promo code: {promo} — {discount} off, valid {until}.',
    "Your promo code: {promo}\nEnter it at checkout, it's valid {until}.",
    'Promo code {promo} is valid {until}.',
  ],
};

function ownLine({ personal, days }: Shape, lang: Lang): string {
  if (lang === 'en') {
    const uses = personal?.once ? 'on one subscription payment' : 'on every subscription payment';
    return `You have a personal discount of {discount} ${uses}${days ? ', valid {until}' : ''}. It applies automatically.`;
  }
  const uses = personal?.once ? 'на одну оплату подписки' : 'на все оплаты подписки';
  return `У вас личная скидка {discount} ${uses}${days ? ', действует {until}' : ''}. Она применится сама.`;
}

function ownShort({ personal, days }: Shape, lang: Lang): string {
  if (lang === 'en') {
    const uses = personal?.once ? 'The discount applies automatically at checkout, one time.' : 'The discount applies automatically to every payment.';
    return days ? `${uses} It's valid {until}.` : uses;
  }
  const uses = personal?.once ? 'Скидка применится сама при оплате, один раз.' : 'Скидка применяется сама при каждой оплате.';
  return days ? `${uses} Действует {until}.` : uses;
}

function blocksOf(shape: Shape, lang: Lang): [string, string, string] {
  const short = ownShort(shape, lang);
  return shape.personal ? [ownLine(shape, lang), short, short] : CODE_BLOCKS[lang];
}

export function placeOf(shape: Shape): string {
  return shape.personal ? '{discount}' : '{promo}';
}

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
  const { percent, days, repeat_days, amount, personal } = promo;
  const base: RulePromo = { percent, days, repeat_days };
  if (personal) {
    base.personal = { once: personal.once };
  } else if (amount) {
    base.amount = { minor: amount.minor, currency: amount.currency };
  }
  return base;
}

export function hasPlace(text: string, place: string): boolean {
  return text.replace(/<[^<>]*>/g, '').includes(place);
}

export function hasCode(text: string): boolean {
  return hasPlace(text, '{promo}');
}

export function codeFor(text: string, start: number, end: number, place = '{promo}'): string {
  const head = /(?:^|\s|[«„“"'([]|<[a-z][^<>]*>)$/i.test(text.slice(0, start)) ? '' : ' ';
  const tail = /^(?:$|\s|[.,:;!?»”"')\]]|<\/)/.test(text.slice(end)) ? '' : ' ';
  return `${head}${place}${tail}`;
}

export function withLine(text: string, lang: Lang, shape: Shape = CODE): string {
  if (hasPlace(text, placeOf(shape))) {
    return text;
  }
  const body = text.trimEnd();
  const [own] = blocksOf(shape, lang);
  return body ? `${body}\n\n${own}` : own;
}

function without(text: string, own: string): string {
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

export function withoutLine(text: string, lang: Lang, shape: Shape = CODE): string {
  const blocks = blocksOf(shape, lang);
  return (shape.personal ? blocks : blocks.slice(0, 1)).reduce(without, text);
}

export function swapLine(text: string, lang: Lang, from: Shape | null, to: Shape | null): string {
  if (!to) {
    return from ? withoutLine(text, lang, from) : text;
  }
  if (!from) {
    return withLine(text, lang, to);
  }
  const next = blocksOf(to, lang);
  const swapped = blocksOf(from, lang).reduce((out, block, i) => out.replaceAll(block, () => next[i] ?? next[0]), text);
  return Boolean(from.personal) === Boolean(to.personal) ? swapped : withLine(swapped, lang, to);
}

function example(promo: RulePromo, lang: Lang, now: Date): Words {
  const day = lastDay(promo.days, lang, now);
  return {
    promo: promo.personal ? '' : lang === 'en' ? 'SALE-EXAMPLE' : 'SALE-ПРИМЕР',
    discount: discountText(promo, lang),
    until: promo.days === 0 ? '' : lang === 'en' ? `until ${day}` : `до ${day}`,
  };
}

function plain(text: string, words: Words): string {
  return text.replace(PLACE, (_, name: string) => words[name as keyof Words]);
}

function line(words: Words, promo: RulePromo, lang: Lang): string {
  return plain(blocksOf(promo, lang)[0], { ...words, promo: `<code>${words.promo}</code>` });
}

export function subjectSample(subject: string, promo: RulePromo, lang: Lang, now = new Date()): string {
  return plain(subject, example(promo, lang, now));
}

export function textSample(text: string, promo: RulePromo, lang: Lang, now = new Date()): string {
  if (!text.trim()) {
    return text;
  }
  const words = example(promo, lang, now);
  const main = promo.personal ? 'discount' : 'promo';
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
    placed ||= name === main;
    if (name !== 'promo' || promo.personal) {
      return words[name as keyof Words];
    }
    return depth > 0 ? words.promo : `<code>${words.promo}</code>`;
  });
  return placed ? filled : `${filled}\n\n${line(words, promo, lang)}`;
}

export function strayPlace(...texts: string[]): string | null {
  return PLACES.find((place) => texts.some((text) => text.includes(place))) ?? null;
}

export function placeProblem(shape: Shape | null, ...texts: string[]): string | null {
  const has = (place: string) => texts.some((text) => text.includes(place));
  if (!shape) {
    const place = strayPlace(...texts);
    return place ? `На место ${place} встают данные скидки: выберите промокод или личную скидку либо уберите ${place}` : null;
  }
  if (!shape.personal) {
    return null;
  }
  if (has('{promo}')) {
    return 'У личной скидки нет промокода, она применяется сама: уберите {promo}';
  }
  return shape.days === 0 && has('{until}') ? 'Скидка без срока: уберите {until} или укажите срок' : null;
}

export type Sample = { promo: RulePromo | null; tariff: boolean; locale: Lang };

export const TARIFF = '{tariff}';

const EXAMPLE: Record<Lang, string> = { ru: '🚀 Стандарт', en: '🚀 Standard' };

export function hasTariff(...texts: string[]): boolean {
  return texts.some((text) => text.includes(TARIFF));
}

export function tariffSubject(subject: string, lang: Lang): string {
  return subject.replaceAll(TARIFF, EXAMPLE[lang]);
}

export function tariffText(text: string, lang: Lang): string {
  return text.replace(/<[^<>]*>|\{tariff\}/g, (found) => (found === TARIFF ? EXAMPLE[lang] : found.replaceAll(TARIFF, encodeURIComponent(EXAMPLE[lang]))));
}

export function tariffProblem(named: boolean, ...texts: string[]): string | null {
  return named || !hasTariff(...texts) ? null : 'У этого события нет подписки, и вместо {tariff} вставить нечего: уберите {tariff} или выберите другое событие';
}

export function subjectFor(subject: string, { promo, tariff, locale }: Sample): string {
  const offered = promo ? subjectSample(subject, promo, locale) : subject;
  return tariff ? tariffSubject(offered, locale) : offered;
}

export function textFor(text: string, { promo, tariff, locale }: Sample): string {
  const offered = promo ? textSample(text, promo, locale) : text;
  return tariff ? tariffText(offered, locale) : offered;
}
