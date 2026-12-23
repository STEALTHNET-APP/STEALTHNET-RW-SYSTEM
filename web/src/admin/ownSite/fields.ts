import type { Appearance, Look } from './look';

export type FieldKind = 'text' | 'link' | 'image';

export type SiteField = { id: string; kind: FieldKind; key: string; name: string; original: string };

export type SiteBlock = { key: string; name: string; page: string; group: number | null; tariffs: string[]; fields: SiteField[] };

export type Values = Record<string, string>;

export type FieldsView = {
  version: string | null;
  blocks: SiteBlock[];
  values: Values;
  lost: { id: string; value: string }[];
  look: Look;
  appearance: Appearance;
  brand_logo: string | null;
  images: string;
  fonts: string;
  limits: { text: number; link: number; image_bytes: number; font_bytes: number };
};

export type FieldGroup = { key: string; name: string; text?: SiteField; link?: SiteField; image?: SiteField };

export type Sent = { kind: FieldKind; key: string; value: string };

export const LINK_TARGETS: { to: string; name: string }[] = [
  { to: '/cabinet', name: 'Ведёт в кабинет' },
  { to: '/cabinet/pay', name: 'Ведёт к выбору тарифа' },
];

export const OWN_LINK = 'own';

const SUMMARY_MAX = 80;

export function allFields(blocks: SiteBlock[]): SiteField[] {
  return blocks.flatMap((block) => block.fields);
}

export function groupsOf(block: SiteBlock): FieldGroup[] {
  const out: FieldGroup[] = [];
  for (const field of block.fields) {
    let group = out.find((item) => item.key === field.key);
    if (!group) {
      group = { key: field.key, name: field.name };
      out.push(group);
    }
    group[field.kind] = field;
  }
  return out;
}

export function valueOf(field: SiteField, draft: Values): string {
  return draft[field.id] ?? field.original;
}

export function withValue(draft: Values, field: SiteField, value: string | null): Values {
  const next = { ...draft };
  if (value === null || (field.kind !== 'image' && value === field.original)) {
    delete next[field.id];
  } else {
    next[field.id] = value;
  }
  return next;
}

export function sameValues(a: Values, b: Values): boolean {
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length && keys.every((key) => a[key] === b[key]);
}

export function unsavedValues(draft: Values, saved: Values): Values {
  return Object.fromEntries(Object.entries(draft).filter(([id, value]) => saved[id] !== value));
}

export function normalizeLink(raw: string): string {
  const value = raw.trim();
  return /^t\.me\//i.test(value) ? `https://${value}` : value;
}

export function linkProblem(raw: string, max: number): string | null {
  const value = raw.trim();
  if (!value) {
    return 'Укажите ссылку';
  }
  if ([...value].length > max) {
    return `Ссылка длиннее ${max} знаков`;
  }
  if (/[\s\\"<>]/.test(value)) {
    return 'В ссылке не должно быть пробелов, кавычек и знаков \\ < >';
  }
  if (/^(#|\/(?!\/))/.test(value) || /^https:\/\/[^/?#]/i.test(value) || /^tg:\/\/./i.test(value) || /^mailto:.*@/i.test(value)) {
    return null;
  }
  return 'Ссылка начинается с https://, tg://, mailto:, / или #';
}

export function fieldProblem(field: SiteField, draft: Values, limits: FieldsView['limits']): string | null {
  const value = draft[field.id];
  if (value === undefined || field.kind === 'image') {
    return null;
  }
  if (field.kind === 'link') {
    return linkProblem(value, limits.link);
  }
  const length = [...value.trim()].length;
  return length > limits.text ? `Не длиннее ${limits.text} знаков, сейчас ${length}` : null;
}

export function linkChoice(value: string): string {
  return LINK_TARGETS.some((target) => target.to === value) ? value : OWN_LINK;
}

export function summaryOf(block: SiteBlock, draft: Values): string {
  const texts = block.fields.filter((field) => field.kind === 'text').map((field) => valueOf(field, draft).replace(/\s+/g, ' ').trim());
  const first = texts.find((text) => text && text !== block.name) ?? texts.find(Boolean);
  if (!first && !block.fields.length) {
    return '';
  }
  if (!first) {
    return block.fields.some((field) => field.kind === 'image') ? 'Картинка' : 'Ссылка';
  }
  return first.length > SUMMARY_MAX ? `${first.slice(0, SUMMARY_MAX)}…` : first;
}

export function sentFields(fields: SiteField[], touched: ReadonlySet<string>, draft: Values, images: string): Sent[] {
  return fields
    .filter((field) => touched.has(field.id))
    .map((field) => {
      const own = draft[field.id];
      return { kind: field.kind, key: field.key, value: own === undefined ? field.original : field.kind === 'image' ? `${images}${own}` : own };
    });
}

export function originalPicture(base: string, page: string, original: string): string | null {
  if (!original) {
    return null;
  }
  if (/^data:image\//i.test(original)) {
    return original;
  }
  if (original.startsWith('/')) {
    return `${base}${original.slice(1)}`;
  }
  return `${base}${page.slice(0, page.lastIndexOf('/') + 1)}${original}`;
}

export function pagePath(page: string): string {
  return page === 'index.html' ? '' : page.split('/').map(encodeURIComponent).join('/');
}

export function lostNames(lost: FieldsView['lost']): string {
  return lost.map((item) => item.id.slice(item.id.indexOf(':') + 1)).join(', ');
}
