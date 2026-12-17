const KEY = 'sn.cabinet.way';
const KEPT = ['ask', 'tariff'];

function cabinetPath(pathname: string): boolean {
  return pathname.startsWith('/cabinet/') && !/\/\/|\\|(^|\/)\.\.?(\/|$)/.test(pathname) && pathname !== '/cabinet/login';
}

export function askedWay(pathname: string, search: string): string | null {
  const params = new URLSearchParams(search);
  if (!cabinetPath(pathname) || params.has('oauth') || !KEPT.some((name) => params.has(name))) {
    return null;
  }
  for (const name of [...params.keys()]) {
    if (name.startsWith('__clerk')) {
      params.delete(name);
    }
  }
  return `${pathname}?${params}`;
}

export function keptWay(): string | null {
  try {
    const way = window.sessionStorage.getItem(KEY);
    if (way === null) {
      return null;
    }
    const at = way.indexOf('?');
    return at > 0 && askedWay(way.slice(0, at), way.slice(at)) === way ? way : null;
  } catch {
    return null;
  }
}

export function keepWay(way: string | null): void {
  try {
    if (way === null) {
      window.sessionStorage.removeItem(KEY);
    } else {
      window.sessionStorage.setItem(KEY, way);
    }
  } catch {
    return;
  }
}
