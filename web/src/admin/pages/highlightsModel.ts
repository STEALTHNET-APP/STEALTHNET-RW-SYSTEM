import { isSection, type ImageKind, type Phrase } from '../../mini/config';
import { chars, normalizeUrl, urlProblem, type SectionInfo } from '../miniapp/model';

export type Picture = { tag: string; kind?: ImageKind };
export type Banner = { image: Picture; image_light?: Picture | null; button?: { label: Phrase; to: string | null } | null };
export type Item = { on: boolean; title: Phrase; cover?: Picture | null; cover_light?: Picture | null; miniapp: boolean; cabinet: boolean; seconds: number; banners: Banner[] };
export type HighlightLimits = {
  items: number;
  banners: number;
  title: number;
  button: number;
  url: number;
  seconds_min: number;
  seconds_max: number;
  cover_bytes: number;
  banner_bytes: number;
};
export type HighlightsView = { items: Item[]; limits: HighlightLimits; sections: SectionInfo[]; english: boolean; bytes: number };
export type Place = 'cover' | 'banner';

export const HIGHLIGHTS_API = '/api/admin/settings/highlights';

const SIZES: Record<Place, { width: number; height: number; least: number }> = {
  cover: { width: 256, height: 256, least: 64 },
  banner: { width: 1080, height: 1920, least: 200 },
};

export type Cut = { sx: number; sy: number; sw: number; sh: number; width: number; height: number };

export function cutOf(place: Place, width: number, height: number): Cut | null {
  const size = SIZES[place];
  const side = Math.min(width, height);
  const from = place === 'cover' ? { sx: Math.floor((width - side) / 2), sy: Math.floor((height - side) / 2), sw: side, sh: side } : { sx: 0, sy: 0, sw: width, sh: height };
  const scale = Math.min(1, size.width / from.sw, size.height / from.sh);
  const cut = { ...from, width: Math.round(from.sw * scale), height: Math.round(from.sh * scale) };
  return Math.min(cut.width, cut.height) >= size.least ? cut : null;
}

export function pictureUrl(picture: Picture | null | undefined): string | null {
  if (!picture) {
    return null;
  }
  const kind = picture.kind ?? 'jpeg';
  return `/api/public/highlights/${picture.tag}.${kind === 'jpeg' ? 'jpg' : kind}`;
}

export function blankItem(): Item {
  return { on: false, title: { ru: '' }, cover: null, miniapp: true, cabinet: true, seconds: 7, banners: [] };
}

function cleanPhrase(phrase: Phrase | null | undefined): { ru: string; en?: string } {
  const ru = (phrase?.ru ?? '').trim();
  const en = (phrase?.en ?? '').trim();
  return en ? { ru, en } : { ru };
}

function cleanButton(button: Banner['button']): { button?: { label: { ru: string; en?: string }; to: string } } {
  const label = cleanPhrase(button?.label);
  return label.ru || label.en ? { button: { label, to: isSection(button?.to) ? button.to : normalizeUrl(button?.to ?? '') } } : {};
}

function cleanPicture(picture: Picture): Picture {
  return picture.kind ? { tag: picture.tag, kind: picture.kind } : { tag: picture.tag };
}

export function canonical(items: Item[]): { items: Item[] } {
  return {
    items: items.map((item) => ({
      on: item.on,
      title: cleanPhrase(item.title),
      ...(item.cover ? { cover: cleanPicture(item.cover) } : {}),
      ...(item.cover_light ? { cover_light: cleanPicture(item.cover_light) } : {}),
      miniapp: item.miniapp,
      cabinet: item.cabinet,
      seconds: item.seconds,
      banners: item.banners.map((banner) => ({ image: cleanPicture(banner.image), ...(banner.image_light ? { image_light: cleanPicture(banner.image_light) } : {}), ...cleanButton(banner.button) })),
    })),
  };
}

export function sameItems(a: Item[], b: Item[]): boolean {
  return JSON.stringify(canonical(a)) === JSON.stringify(canonical(b));
}

export function bannerProblem(banner: Banner, limits: HighlightLimits): string | null {
  const { button } = cleanButton(banner.button);
  if (!button) {
    return null;
  }
  if (!button.label.ru) {
    return 'напишите текст кнопки и на русском';
  }
  if (chars(button.label.ru) > limits.button || chars(button.label.en ?? '') > limits.button) {
    return `текст кнопки не длиннее ${limits.button} символов`;
  }
  return isSection(button.to) ? null : urlProblem(button.to, limits.url);
}

export function missing(item: Item): string | null {
  if (!cleanPhrase(item.title).ru) {
    return 'напишите заголовок';
  }
  if (!item.cover) {
    return 'загрузите обложку';
  }
  if (item.banners.length === 0) {
    return 'добавьте хотя бы один баннер';
  }
  return item.miniapp || item.cabinet ? null : 'выберите, где показывать';
}

export function itemProblem(item: Item, limits: HighlightLimits): string | null {
  const title = cleanPhrase(item.title);
  if (chars(title.ru) > limits.title || chars(title.en ?? '') > limits.title) {
    return `заголовок не длиннее ${limits.title} символов`;
  }
  if (!Number.isInteger(item.seconds) || item.seconds < limits.seconds_min || item.seconds > limits.seconds_max) {
    return `время на баннер от ${limits.seconds_min} до ${limits.seconds_max} секунд`;
  }
  for (const [index, banner] of item.banners.entries()) {
    const problem = bannerProblem(banner, limits);
    if (problem) {
      return `баннер ${index + 1}: ${problem}`;
    }
  }
  return item.on ? missing(item) : null;
}

export function placesOf(item: Item): string {
  if (item.cabinet && item.miniapp) {
    return 'Кабинет и мини-приложение';
  }
  return item.cabinet ? 'Кабинет' : item.miniapp ? 'Мини-приложение' : 'Нигде не показывается';
}
