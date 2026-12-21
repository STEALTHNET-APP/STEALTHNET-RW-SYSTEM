import { useCallback, useEffect, useState } from 'react';
import { api, ApiError } from './api';
import { t } from './i18n';
import type { IconName } from './icons';

export type ExtButton = { module: string; button: string; icon: string };

export const EXT_MODULES = '/api/client/modules';

const ICONS: IconName[] = ['blocks', 'gift', 'moon', 'star', 'trophy', 'wheel'];
const TELEGRAM_KEYS = ['tgWebAppVersion', 'tgWebAppPlatform'];

let known: ExtButton[] | null = null;

export function extIcon(name: string): IconName {
  return ICONS.find((icon) => icon === name) ?? 'blocks';
}

export function extPath(base: string, module: string): string {
  return `${base}/m/${encodeURIComponent(module)}`;
}

export function withTelegram(url: string, launch: Record<string, string>, fullscreen: boolean): string {
  const extra = new URLSearchParams();
  for (const key of TELEGRAM_KEYS) {
    if (launch[key]) {
      extra.set(key, launch[key]);
    }
  }
  if (fullscreen) {
    extra.set('tgWebAppFullscreen', '1');
  }
  const tail = extra.toString();
  if (!tail) {
    return url;
  }
  return url.includes('#') ? `${url}${url.endsWith('#') ? '' : '&'}${tail}` : `${url}#${tail}`;
}

export function useExtButtons(wanted = true): ExtButton[] {
  const [items, setItems] = useState<ExtButton[]>(known ?? []);
  useEffect(() => {
    if (!wanted || known) {
      return;
    }
    let live = true;
    api<{ items: ExtButton[] }>(EXT_MODULES)
      .then((body) => {
        known = body.items;
        if (live) {
          setItems(body.items);
        }
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [wanted]);
  return wanted ? items : [];
}

export function useExtOpen(module: string, go: (url: string) => void): { error: string | null; retry: () => void } {
  const [error, setError] = useState<string | null>(null);
  const [turn, setTurn] = useState(0);
  useEffect(() => {
    let live = true;
    setError(null);
    api<{ url: string }>(`${EXT_MODULES}/${encodeURIComponent(module)}/open`, { method: 'POST', body: {} })
      .then(({ url }) => {
        if (live) {
          go(url);
        }
      })
      .catch((err) => {
        if (live) {
          setError(err instanceof ApiError && err.message ? err.message : t('Сервер не ответил'));
        }
      });
    return () => {
      live = false;
    };
  }, [module, turn, go]);
  const retry = useCallback(() => setTurn((n) => n + 1), []);
  return { error, retry };
}
