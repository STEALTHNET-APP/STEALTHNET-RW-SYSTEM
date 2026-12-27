export type HighlightPhrase = { ru?: string | null; en?: string | null };
export type HighlightButton = { label: HighlightPhrase; to: string };
export type HighlightBanner = { image: string; image_light?: string | null; button?: HighlightButton | null; lit?: boolean };
export type Highlight = {
  title: HighlightPhrase;
  cover: string;
  cover_light?: string | null;
  miniapp: boolean;
  cabinet: boolean;
  seconds: number;
  banners: HighlightBanner[];
};

export type Place = 'miniapp' | 'cabinet';
export type Loaded = { banner: HighlightBanner; ok: boolean };
export type Spot = { item: number; banner: number };
export type Gesture = 'next' | 'back' | 'close' | null;
export type HighlightTarget = { to?: string; url?: string };

export const HOLD_MS = 250;
const TAP_MOVE = 12;
const SWIPE = 60;

export function highlightsIn(list: Highlight[] | null | undefined, place: Place): Highlight[] {
  return (list ?? []).filter((item) => item[place] && item.banners.length > 0);
}

export function inTheme(list: Highlight[], theme: 'dark' | 'light'): Highlight[] {
  if (theme === 'dark') {
    return list;
  }
  return list.map((item) => ({
    ...item,
    cover: item.cover_light || item.cover,
    banners: item.banners.map((banner) => (banner.image_light ? { ...banner, image: banner.image_light, lit: true } : banner)),
  }));
}

export function leadsTo(list: Highlight[] | null | undefined, place: 'miniapp' | 'cabinet', key: string): boolean {
  return highlightsIn(list, place).some((item) => item.banners.some((banner) => banner.button?.to === key));
}

export function stepFrom(list: Highlight[], at: Spot, way: 'next' | 'back'): Spot | null {
  if (way === 'next') {
    if (at.banner + 1 < (list[at.item]?.banners.length ?? 0)) {
      return { item: at.item, banner: at.banner + 1 };
    }
    return at.item + 1 < list.length ? { item: at.item + 1, banner: 0 } : null;
  }
  if (at.banner > 0) {
    return { item: at.item, banner: at.banner - 1 };
  }
  const before = list[at.item - 1];
  return before ? { item: at.item - 1, banner: before.banners.length - 1 } : { item: 0, banner: 0 };
}

export function imageAhead(list: Highlight[], at: Spot): string | null {
  const next = stepFrom(list, at, 'next');
  return next ? (list[next.item]?.banners[next.banner]?.image ?? null) : null;
}

export function shownWhile(next: HighlightBanner, ready: Loaded | null): HighlightBanner {
  return ready?.ok && ready.banner.image !== next.image ? ready.banner : next;
}

export function gestureOf(move: { dx: number; dy: number; ms: number; x: number; width: number }): Gesture {
  const { dx, dy, ms, x, width } = move;
  if (dy > SWIPE && dy > Math.abs(dx)) {
    return 'close';
  }
  if (Math.abs(dx) > SWIPE && Math.abs(dx) > Math.abs(dy)) {
    return dx < 0 ? 'next' : 'back';
  }
  if (ms >= HOLD_MS || Math.abs(dx) > TAP_MOVE || Math.abs(dy) > TAP_MOVE) {
    return null;
  }
  return x < width / 3 ? 'back' : 'next';
}

export type CabinetSections = {
  topup: boolean;
  addons: boolean;
  promo: boolean;
  connect: boolean;
  trial: boolean;
  friends: boolean;
  gifts: boolean;
  roulette: boolean;
  faq: boolean;
  carryover: boolean;
  support: HighlightTarget | null;
};

export function cabinetTarget(to: string, open: CabinetSections): HighlightTarget | null {
  const at = (path: string, shown = true): HighlightTarget | null => (shown ? { to: path } : null);
  switch (to) {
    case 'plans':
      return at('/cabinet/pay');
    case 'promo':
      return at('/cabinet/pay', open.promo);
    case 'connect':
      return at('/cabinet#connect', open.connect);
    case 'trial':
      return at('/cabinet', open.trial);
    case 'topup':
      return at('/cabinet/topup', open.topup);
    case 'addons':
      return at('/cabinet/addons', open.addons);
    case 'friends':
      return at('/cabinet/friends', open.friends);
    case 'gifts':
      return at('/cabinet/gifts', open.gifts);
    case 'roulette':
      return at('/cabinet/roulette', open.roulette);
    case 'payments':
      return at('/cabinet/payments');
    case 'support':
      return open.support;
    case 'faq':
      return at('/cabinet/help/faq', open.faq);
    case 'carryover':
      return at('/cabinet/carryover', open.carryover);
    case 'profile':
      return at('/cabinet/security');
    default:
      return /^https:\/\//i.test(to) ? { url: to } : null;
  }
}
