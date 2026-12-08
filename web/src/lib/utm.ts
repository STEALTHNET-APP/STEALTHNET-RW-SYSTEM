import { api } from './api';
import { SEEN_COOKIE, UTM_COOKIE, readCookie, takeCookie } from './siteCookies';
import { savedTags, tagsFrom, type Utm } from './utmTags';

const KEY = 'sn_utm';
const VISIT_KEY = 'sn_utm_visit';

export function storedUtm(): Utm | null {
  try {
    return savedTags(window.localStorage.getItem(KEY), Date.now());
  } catch {
    return null;
  }
}

export function captureUtm(search: string = window.location.search) {
  const fromSite = takeCookie(UTM_COOKIE);
  const utm = tagsFrom(search) ?? (fromSite ? tagsFrom(fromSite) : null);
  if (!utm || storedUtm()) {
    return;
  }
  try {
    window.localStorage.setItem(KEY, JSON.stringify({ ...utm, at: Date.now() }));
  } catch {
    return;
  }
}

export function reportVisit(search: string = window.location.search) {
  const utm = tagsFrom(search);
  if (!utm) {
    return;
  }
  try {
    if (window.sessionStorage.getItem(VISIT_KEY) || readCookie(SEEN_COOKIE)) {
      return;
    }
    window.sessionStorage.setItem(VISIT_KEY, '1');
  } catch {
    return;
  }
  api('/api/public/m/utm/visit', { method: 'POST', body: utm, keepalive: true }).catch(() => undefined);
}
