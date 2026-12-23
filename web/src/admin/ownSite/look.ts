import type { FieldsView, SiteBlock } from './fields';

export type Shade = { light?: string; dark?: string };

export type Look = {
  order: string[];
  hidden: string[];
  tariffs: Record<string, number>;
  colors: Record<string, Shade>;
  logo: string | null;
  font: string | null;
};

export type ColorVar = { name: string; label: string; light: string | null; dark: string | null };

export type Appearance = { colors: ColorVar[]; font: string | null; logo: boolean };

export type Card = Record<string, string>;

export type Shelf = { every: boolean; usual: Card[]; tariffs: { id: number; name: string; cards: Card[] }[] };

export type SiteState = { order: string[]; hidden: string[]; cards: Record<string, Card[]>; logo: string | null; css: string };

export const LOOK_KEY = '@look';
export const BRAND_LOGO = 'brand';
export const FONT_ONEST = 'onest';
export const FONT_SYSTEM = 'system';

const SYSTEM_STACK = 'system-ui,-apple-system,"Segoe UI",Roboto,sans-serif';
const ONEST: [string, string][] = [
  ['latin', 'U+0000-00FF,U+2000-206F,U+2122,U+2190-2193,U+2212'],
  ['latin-ext', 'U+0100-02BA,U+20A0-20C0'],
  ['cyrillic', 'U+0301,U+0400-045F,U+0490-0491,U+04B0-04B1,U+2116'],
];

export function arrange(keys: string[], order: string[]): string[] {
  const out = keys.filter((key) => order.includes(key)).sort((a, b) => order.indexOf(a) - order.indexOf(b));
  keys.forEach((key, at) => {
    if (!order.includes(key)) {
      const before = at > 0 ? out.indexOf(keys[at - 1] ?? '') : -1;
      out.splice(before + 1, 0, key);
    }
  });
  return out;
}

export function shownBlocks(blocks: SiteBlock[], order: string[]): SiteBlock[] {
  const queues = new Map<number, string[]>();
  for (const { group } of blocks) {
    if (group !== null && !queues.has(group)) {
      queues.set(
        group,
        arrange(
          blocks.filter((block) => block.group === group).map((block) => block.key),
          order,
        ),
      );
    }
  }
  return blocks.map((block) => {
    const key = block.group === null ? undefined : queues.get(block.group)?.shift();
    return blocks.find((item) => item.key === key) ?? block;
  });
}

export function moveBlock(blocks: SiteBlock[], look: Look, key: string, target: string, after: boolean): Look {
  const shown = shownBlocks(blocks, look.order).filter((block) => block.group !== null);
  const moving = shown.find((block) => block.key === key);
  const goal = shown.find((block) => block.key === target);
  if (!moving || !goal || moving === goal || moving.group !== goal.group) {
    return look;
  }
  const next = shown.map((block) => block.key).filter((item) => item !== key);
  next.splice(next.indexOf(target) + (after ? 1 : 0), 0, key);
  const usual = blocks.filter((block) => block.group !== null).map((block) => block.key);
  const gone = look.order.filter((item) => !usual.includes(item));
  return { ...look, order: !gone.length && next.join() === usual.join() ? [] : [...next, ...gone] };
}

export function neighbour(blocks: SiteBlock[], order: string[], key: string, step: -1 | 1): string | null {
  const group = blocks.find((block) => block.key === key)?.group ?? null;
  if (group === null) {
    return null;
  }
  const row = shownBlocks(blocks, order).filter((block) => block.group === group);
  return row[row.findIndex((block) => block.key === key) + step]?.key ?? null;
}

export function toggleBlock(look: Look, key: string): Look {
  return { ...look, hidden: look.hidden.includes(key) ? look.hidden.filter((item) => item !== key) : [...look.hidden, key].sort() };
}

function shadesOf(look: Look): Record<string, Shade> {
  return Object.fromEntries(Object.entries(look.colors).filter(([, shade]) => shade.light || shade.dark));
}

export function withColor(look: Look, color: ColorVar, part: keyof Shade, value: string): Look {
  const shade: Shade = { ...look.colors[color.name] };
  if (value.toLowerCase() === color[part]) {
    delete shade[part];
  } else {
    shade[part] = value.toLowerCase();
  }
  return { ...look, colors: shadesOf({ ...look, colors: { ...look.colors, [color.name]: shade } }) };
}

export function withTariff(look: Look, shelf: string, tariff: number | null): Look {
  const tariffs = { ...look.tariffs };
  if (tariff === null) {
    delete tariffs[shelf];
  } else {
    tariffs[shelf] = tariff;
  }
  return { ...look, tariffs };
}

function sorted(value: unknown): unknown {
  if (Array.isArray(value) || value === null || typeof value !== 'object') {
    return value;
  }
  return Object.fromEntries(
    Object.entries(value)
      .sort(([a], [b]) => (a < b ? -1 : 1))
      .map(([key, item]) => [key, sorted(item)]),
  );
}

export function sameLook(a: Look, b: Look): boolean {
  return JSON.stringify(sorted(a)) === JSON.stringify(sorted(b));
}

export function fitting(look: Look, view: FieldsView): Look {
  const free = new Set(view.blocks.filter((block) => block.group !== null).map((block) => block.key));
  const shelves = new Set(view.blocks.flatMap((block) => block.tariffs));
  const colors = new Set(view.appearance.colors.map((color) => color.name));
  return {
    ...look,
    order: look.order.filter((key) => free.has(key) || view.look.order.includes(key)),
    hidden: look.hidden.filter((key) => free.has(key) || view.look.hidden.includes(key)),
    tariffs: Object.fromEntries(Object.entries(look.tariffs).filter(([id]) => shelves.has(id) || id in view.look.tariffs)),
    colors: Object.fromEntries(Object.entries(look.colors).filter(([name]) => colors.has(name) || name in view.look.colors)),
  };
}

export function cardsOf(shelf: Shelf, picked: number | undefined): Card[] {
  return picked === undefined ? shelf.usual : (shelf.tariffs.find((tariff) => tariff.id === picked)?.cards ?? []);
}

export function styleOf(look: Look, appearance: Appearance, fonts: string): string {
  let light = '';
  let dark = '';
  let faces = '';
  for (const color of appearance.colors) {
    const own = look.colors[color.name];
    if (!own) {
      continue;
    }
    light += own.light ? `${color.name}:${own.light};` : '';
    const night = own.dark ?? color.dark;
    dark += night ? `${color.name}:${night};` : '';
  }
  if (appearance.font && look.font) {
    const face = (range: string, file: string) =>
      `@font-face{font-family:"sn-site";font-weight:100 900;font-display:swap;${range}src:url(${fonts}${file}) format("woff2")}`;
    if (look.font === FONT_ONEST) {
      faces = ONEST.map(([part, range]) => face(`unicode-range:${range};`, `onest-${part}.woff2`)).join('');
    } else if (look.font !== FONT_SYSTEM) {
      faces = face('', look.font);
    }
    light += `${appearance.font}:${look.font === FONT_SYSTEM ? '' : '"sn-site",'}${SYSTEM_STACK};`;
  }
  return `${faces}${light ? `:root:root{${light}}` : ''}${dark ? `@media (prefers-color-scheme:dark){:root:root{${dark}}}` : ''}`;
}

export function logoUrl(look: Look, view: FieldsView): string | null {
  return look.logo === null ? null : look.logo === BRAND_LOGO ? view.brand_logo : `${view.images}${look.logo}`;
}

export function siteState(view: FieldsView, look: Look, shelf: Shelf | null): SiteState {
  const ids = [...new Set(view.blocks.flatMap((block) => block.tariffs))];
  return {
    order: shownBlocks(view.blocks, look.order)
      .filter((block) => block.group !== null)
      .map((block) => block.key),
    hidden: look.hidden.filter((key) => view.blocks.some((block) => block.key === key && block.group !== null)),
    cards: shelf ? Object.fromEntries(ids.map((id) => [id, cardsOf(shelf, look.tariffs[id])])) : {},
    logo: logoUrl(look, view),
    css: styleOf(look, view.appearance, view.fonts),
  };
}

export function lookTitle(appearance: Appearance): string | null {
  const parts = [appearance.logo ? 'логотип' : '', appearance.colors.length ? 'цвета' : '', appearance.font ? 'шрифт' : ''].filter(Boolean);
  if (!parts.length) {
    return null;
  }
  const text = parts.length > 1 ? `${parts.slice(0, -1).join(', ')} и ${parts[parts.length - 1]}` : (parts[0] ?? '');
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export function lookSummary(look: Look, appearance: Appearance): string {
  const own = appearance.colors.filter((color) => look.colors[color.name]).length;
  const parts = [
    appearance.logo && look.logo ? (look.logo === BRAND_LOGO ? 'логотип из «Оформления»' : 'свой логотип') : '',
    own ? 'свои цвета' : '',
    appearance.font && look.font ? (look.font === FONT_ONEST ? 'шрифт Onest' : look.font === FONT_SYSTEM ? 'системный шрифт' : 'свой шрифт') : '',
  ].filter(Boolean);
  const text = parts.join(', ') || 'как в архиве';
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export function hexOf(raw: string): string | null {
  const value = raw.trim().replace(/^#?/, '#').toLowerCase();
  if (/^#[0-9a-f]{3}$/.test(value)) {
    return `#${[...value.slice(1)].map((c) => c + c).join('')}`;
  }
  return /^#[0-9a-f]{6}$/.test(value) ? value : null;
}
