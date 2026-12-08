export const REF_COOKIE = 'sn_ref';
export const UTM_COOKIE = 'sn_utm';
export const SEEN_COOKIE = 'sn_utm_seen';

export function cookieValue(cookies: string, name: string): string | null {
  for (const part of cookies.split(';')) {
    const at = part.indexOf('=');
    if (at > 0 && part.slice(0, at).trim() === name) {
      return part.slice(at + 1).trim() || null;
    }
  }
  return null;
}

export function droppedCookie(name: string): string {
  return `${name}=; Path=/; Max-Age=0; SameSite=Lax`;
}

export function readCookie(name: string): string | null {
  try {
    return cookieValue(document.cookie, name);
  } catch {
    return null;
  }
}

export function takeCookie(name: string): string | null {
  const value = readCookie(name);
  if (value !== null) {
    try {
      document.cookie = droppedCookie(name);
    } catch {
      return value;
    }
  }
  return value;
}
