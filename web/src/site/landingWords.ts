export type Lang = 'ru' | 'en';
export type Phrase = { ru?: string | null; en?: string | null };
export type Words = string | Phrase | null | undefined;
export type Known = (ru: string) => string | null;
export type Pair = { ru: string | null; en: string | null };
export type Gap = 'standard' | 'translation' | 'russian' | 'hidden';

type Loose = Record<string, unknown>;
type Field = [name: string, standard: boolean];

const FIELDS: Record<string, Field[]> = {
  hero: [
    ['title', true],
    ['lead', true],
    ['note', true],
  ],
  features: [
    ['title', true],
    ['menu', true],
  ],
  steps: [
    ['title', true],
    ['menu', false],
  ],
  faq: [
    ['title', true],
    ['menu', true],
  ],
  plans: [
    ['title', true],
    ['menu', true],
    ['text', false],
    ['featured_label', false],
  ],
  servers: [
    ['menu', false],
    ['servers_title', true],
    ['servers_note', true],
    ['apps_title', true],
    ['apps_note', true],
  ],
  cta: [
    ['title', true],
    ['text', true],
  ],
  footer: [['text', false]],
};

const LINKS: Record<string, string> = { hero: 'buttons', cta: 'buttons', footer: 'links' };
const ITEMS = new Set(['features', 'steps', 'faq']);
const ITEM_TEXTS = ['title', 'text'];

export function phraseOf(value: Words): Pair {
  if (typeof value === 'string') {
    return { ru: value, en: null };
  }
  if (value && typeof value === 'object') {
    return { ru: typeof value.ru === 'string' ? value.ru : null, en: typeof value.en === 'string' ? value.en : null };
  }
  return { ru: null, en: null };
}

export function wordsOf(pair: Pair): Words {
  if (pair.en === null) {
    return pair.ru;
  }
  return pair.ru === null ? { en: pair.en } : { ru: pair.ru, en: pair.en };
}

export function withWords(value: Words, lang: Lang, next: string | null): Words {
  return wordsOf({ ...phraseOf(value), [lang]: next });
}

export function sameWords(a: Words, b: Words): boolean {
  const left = phraseOf(a);
  const right = phraseOf(b);
  return left.ru === right.ru && left.en === right.en;
}

export function englishGap(ru: string | null, standard: boolean, known: Known): { from: Gap; text: string | null } {
  if (ru === null) {
    return { from: 'standard', text: null };
  }
  if (ru === '') {
    return { from: 'hidden', text: '' };
  }
  const translated = known(ru);
  if (translated !== null) {
    return { from: 'translation', text: translated };
  }
  return standard ? { from: 'standard', text: null } : { from: 'russian', text: ru };
}

export function wordsIn(value: Words, lang: Lang, standard: boolean, known: Known): string | null {
  const { ru, en } = phraseOf(value);
  if (lang === 'ru') {
    return ru;
  }
  return en ?? englishGap(ru, standard, known).text;
}

export function untranslated(value: Words, known: Known): boolean {
  const { ru, en } = phraseOf(value);
  return en === null && ru !== null && ru !== '' && known(ru) === null;
}

function record(value: unknown): Loose | null {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as Loose) : null;
}

function list(value: unknown): Loose[] {
  return Array.isArray(value) ? value.map(record).filter((entry): entry is Loose => entry !== null) : [];
}

function linkIn(link: unknown, lang: Lang, known: Known): unknown {
  const source = record(link);
  return source ? { ...source, label: wordsIn(source.label as Words, lang, false, known) ?? '' } : link;
}

export function localizeItem<I>(item: I, lang: Lang, known: Known): I {
  return itemIn(item, lang, known) as I;
}

function itemIn(item: unknown, lang: Lang, known: Known): unknown {
  const source = record(item);
  if (!source || source.std) {
    return item;
  }
  const out: Loose = { ...source };
  for (const key of ITEM_TEXTS) {
    if (key in out) {
      out[key] = wordsIn(out[key] as Words, lang, false, known);
    }
  }
  if (record(out.link)) {
    out.link = linkIn(out.link, lang, known);
  }
  return out;
}

export function localizeBlocks<B extends { kind: string }>(blocks: readonly B[], lang: Lang, known: Known): B[] {
  return blocks.map((block) => {
    const out: Loose = { ...block };
    for (const [name, standard] of FIELDS[block.kind] ?? []) {
      if (name in out) {
        out[name] = wordsIn(out[name] as Words, lang, standard, known);
      }
    }
    const links = LINKS[block.kind];
    if (links && Array.isArray(out[links])) {
      out[links] = (out[links] as unknown[]).map((link) => linkIn(link, lang, known));
    }
    if (ITEMS.has(block.kind) && Array.isArray(out.items)) {
      out.items = (out.items as unknown[]).map((item) => itemIn(item, lang, known));
    }
    return out as B;
  });
}

export function untranslatedIn(block: { kind: string }, known: Known): number {
  const source = block as unknown as Loose;
  let total = 0;
  const check = (value: unknown) => {
    if (untranslated(value as Words, known)) {
      total += 1;
    }
  };
  for (const [name] of FIELDS[block.kind] ?? []) {
    check(source[name]);
  }
  const links = LINKS[block.kind];
  if (links) {
    list(source[links]).forEach((link) => check(link.label));
  }
  if (ITEMS.has(block.kind)) {
    for (const item of list(source.items)) {
      if (item.std) {
        continue;
      }
      ITEM_TEXTS.forEach((key) => check(item[key]));
      const link = record(item.link);
      if (link) {
        check(link.label);
      }
    }
  }
  return total;
}
