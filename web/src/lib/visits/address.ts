export type Counter = 'metrika' | 'google';
export type Place = 'landing' | 'cabinet';
export type VisitConfig = { landing: Counter[]; cabinet: Counter[]; ask: boolean; pages: string[] };
export type Section = { place: Place; path: string; title: string };
export type Entry = { tags: string; referrer: string };
export type Visit = { kind: 'sn-visit'; to: Counter[]; url: string; title: string; referrer: string };

type Page = { querySelector(selectors: string): { getAttribute(name: string): string | null } | null };

const COUNTERS: Counter[] = ['metrika', 'google'];
const UTM = ['utm_source', 'utm_medium', 'utm_campaign', 'utm_content', 'utm_term'];
const CLICKS = ['yclid', 'gclid', 'gbraid', 'wbraid'];
const UTM_VALUE = /^[\p{L}\p{N}][\p{L}\p{N} _.\-|:,~()[\]{}!*+]{0,99}$/u;
const CLICK_VALUE = /^[A-Za-z0-9_-]{1,200}$/;
const PHONE = /^[78]9\d{9}$/;
const RETURN_PATH = /^\/(buy\/order|buy\/enter|pay|verify|open-app)(\/|$)/;
const PRIVATE_RETURN = /[?&](payment|oauth|code|state|token|__clerk_[a-z_]+)=/i;

const CABINET = new Map([
  ['', 'Кабинет'],
  ['pay', 'Кабинет: оплата'],
  ['topup', 'Кабинет: пополнение'],
  ['addons', 'Кабинет: докупка'],
  ['payments', 'Кабинет: история оплат'],
  ['security', 'Кабинет: безопасность'],
  ['devices', 'Кабинет: устройства'],
  ['friends', 'Кабинет: друзья'],
  ['friends/list', 'Кабинет: приглашённые'],
  ['gifts', 'Кабинет: подарки'],
  ['roulette', 'Кабинет: рулетка'],
  ['carryover', 'Кабинет: перенос'],
  ['help', 'Кабинет: помощь'],
  ['news', 'Кабинет: новости'],
]);

const BUY = new Map([
  ['', 'Покупка'],
  ['order', 'Покупка: заказ'],
  ['resend', 'Покупка: повтор письма'],
  ['enter', 'Покупка: вход'],
]);

function counters(raw: unknown): Counter[] {
  return Array.isArray(raw) ? COUNTERS.filter((one) => raw.includes(one)) : [];
}

export function servedVisits(page: Page | null): VisitConfig | null {
  const content = page?.querySelector('meta[name="sn-visits"]')?.getAttribute('content');
  if (!content) {
    return null;
  }
  try {
    const raw = JSON.parse(content) as Record<string, unknown> | null;
    const landing = counters(raw?.landing);
    const cabinet = counters(raw?.cabinet);
    if (landing.length + cabinet.length === 0) {
      return null;
    }
    const pages = Array.isArray(raw?.pages) ? raw.pages.filter((one): one is string => typeof one === 'string') : [];
    return { landing, cabinet, ask: raw?.ask === true, pages };
  } catch {
    return null;
  }
}

export function sectionOf(pathname: string, pages: string[]): Section | null {
  const path = pathname.replace(/\/+$/, '') || '/';
  if (path === '/' || path === '/index.html') {
    return { place: 'landing', path: '/', title: 'Главная' };
  }
  const [head = '', ...rest] = path.slice(1).split('/');
  if (head === 'cabinet') {
    const whole = rest.join('/');
    const key = CABINET.has(whole) ? whole : rest[0] === 'help' ? 'help' : '';
    if (rest[0] === 'm') {
      return { place: 'cabinet', path: '/cabinet/m', title: 'Кабинет: модуль' };
    }
    return { place: 'cabinet', path: key ? `/cabinet/${key}` : '/cabinet', title: CABINET.get(key) ?? 'Кабинет' };
  }
  if (head === 'buy') {
    const key = rest[0] ?? '';
    const title = BUY.get(key);
    return title ? { place: 'landing', path: key ? `/buy/${key}` : '/buy', title } : null;
  }
  return pages.includes(path) ? { place: 'landing', path, title: 'Документ' } : null;
}

function utmValue(raw: string | null): string | null {
  const value = raw?.trim() ?? '';
  const digits = value.replace(/[\s()+.-]/g, '');
  return UTM_VALUE.test(value) && !PHONE.test(digits) ? value : null;
}

export function cleanTags(search: string, saved: string | null = null): string {
  const own = new URLSearchParams(search);
  const site = new URLSearchParams(saved ?? '');
  const source = UTM.some((name) => own.has(name)) ? own : site;
  const out = new URLSearchParams();
  for (const name of UTM) {
    const value = utmValue(source.get(name));
    if (value) {
      out.set(name, value);
    }
  }
  for (const name of CLICKS) {
    const value = own.get(name);
    if (value && CLICK_VALUE.test(value)) {
      out.set(name, value);
    }
  }
  return out.toString();
}

type Address = Pick<Location, 'origin' | 'pathname' | 'search' | 'hash'>;

export function cleanReferrer(referrer: string, at: Address): string {
  if (!referrer || RETURN_PATH.test(at.pathname) || PRIVATE_RETURN.test(at.search) || at.hash.startsWith('#/')) {
    return '';
  }
  try {
    const url = new URL(referrer);
    return /^https?:$/.test(url.protocol) && url.origin !== at.origin ? `${url.origin}/` : '';
  } catch {
    return '';
  }
}

export function createTracker(origin: string, config: VisitConfig, entry: Entry, send: (visit: Visit) => void): (section: Section | null) => void {
  const met = new Set<Counter>();
  let last: string | null = null;
  return (section) => {
    if (section?.path === last) {
      return;
    }
    const previous = last;
    last = section?.path ?? null;
    if (!section) {
      return;
    }
    const url = origin + section.path;
    const base = { kind: 'sn-visit' as const, title: section.title };
    const fresh = config[section.place].filter((one) => !met.has(one));
    const known = config[section.place].filter((one) => met.has(one));
    if (known.length) {
      send({ ...base, to: known, url, referrer: previous ? origin + previous : '' });
    }
    if (fresh.length) {
      fresh.forEach((one) => met.add(one));
      send({ ...base, to: fresh, url: entry.tags ? `${url}?${entry.tags}` : url, referrer: entry.referrer });
    }
  };
}
