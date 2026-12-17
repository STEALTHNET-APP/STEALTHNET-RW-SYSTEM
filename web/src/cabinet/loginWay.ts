const KEY = 'sn.cabinet.way';

export function askedWay(pathname: string, search: string): string | null {
  const params = new URLSearchParams(search);
  if (!params.has('ask')) {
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
    return window.sessionStorage.getItem(KEY);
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
