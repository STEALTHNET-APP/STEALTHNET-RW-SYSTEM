export type TokenVisit = { token: string; holder: string };
export type KeyVisit = { key: string; app: string | null; platform: string | null };
export type DeviceVisit = { device: string };
export type Visit = TokenVisit | KeyVisit | DeviceVisit;

export type VisitPage = {
  location: { hash: string; pathname: string };
  history: { state: unknown; replaceState: (state: unknown, title: string, url: string) => void };
  sessionStorage: Pick<Storage, 'getItem' | 'setItem'>;
};

export type StayPage = {
  document: Pick<Document, 'visibilityState' | 'addEventListener' | 'removeEventListener'>;
  setTimeout: (run: () => void, ms: number) => number;
  clearTimeout: (timer: number) => void;
};

export const STAY_MS = 2000;
const SAVED = 'sn.open';
const TOKEN = /^[0-9a-f]{64}$/;
const DEVICE = /^d[0-9a-f]{64}$/;
const HOLDER = /^[0-9a-f]{32}$/;
const KEY_MAX = 2048;
const NAME_MAX = 80;

function named(value: unknown): string | null {
  return typeof value === 'string' && value !== '' && value.length <= NAME_MAX ? value : null;
}

function keyVisit(key: unknown, app: unknown, platform: unknown): KeyVisit | null {
  if (typeof key !== 'string' || key === '' || key.length > KEY_MAX) {
    return null;
  }
  return { key, app: named(app), platform: named(platform) };
}

function saved(page: VisitPage): Visit | null {
  try {
    const visit = JSON.parse(page.sessionStorage.getItem(SAVED) ?? 'null') as Partial<TokenVisit & KeyVisit & DeviceVisit> | null;
    if (visit && TOKEN.test(visit.token ?? '') && HOLDER.test(visit.holder ?? '')) {
      return { token: visit.token as string, holder: visit.holder as string };
    }
    if (visit && DEVICE.test(visit.device ?? '')) {
      return { device: visit.device as string };
    }
    return keyVisit(visit?.key, visit?.app, visit?.platform);
  } catch {
    return null;
  }
  return null;
}

function newHolder(): string {
  return Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) => byte.toString(16).padStart(2, '0')).join('');
}

function keep(page: VisitPage, visit: Visit): void {
  try {
    page.sessionStorage.setItem(SAVED, JSON.stringify(visit));
  } catch {
    return;
  }
}

export function sameVisit(a: Visit | null, b: Visit | null): boolean {
  if (!a || !b) {
    return a === b;
  }
  if ('token' in a || 'token' in b) {
    return 'token' in a && 'token' in b && a.token === b.token;
  }
  if ('device' in a || 'device' in b) {
    return 'device' in a && 'device' in b && a.device === b.device;
  }
  return a.key === b.key && a.app === b.app && a.platform === b.platform;
}

function fromAddress(raw: string, before: Visit | null): Visit | null {
  if (TOKEN.test(raw)) {
    return before && 'token' in before && before.token === raw ? before : { token: raw, holder: newHolder() };
  }
  if (DEVICE.test(raw)) {
    return { device: raw };
  }
  const params = new URLSearchParams(raw);
  return keyVisit(params.get('k') ?? params.get('key'), params.get('a') ?? params.get('client'), params.get('p'));
}

export function takeVisit(page: VisitPage): Visit | null {
  const before = saved(page);
  const visit = fromAddress(page.location.hash.slice(1), before);
  if (!visit) {
    return before;
  }
  keep(page, visit);
  page.history.replaceState(page.history.state, '', page.location.pathname);
  return visit;
}

export function watchStay(page: StayPage, onStay: () => void): () => void {
  let left = false;
  const look = () => {
    if (page.document.visibilityState === 'hidden') {
      left = true;
    } else if (left) {
      onStay();
    }
  };
  const timer = page.setTimeout(() => {
    if (page.document.visibilityState !== 'hidden') {
      onStay();
    }
  }, STAY_MS);
  page.document.addEventListener('visibilitychange', look);
  return () => {
    page.clearTimeout(timer);
    page.document.removeEventListener('visibilitychange', look);
  };
}
