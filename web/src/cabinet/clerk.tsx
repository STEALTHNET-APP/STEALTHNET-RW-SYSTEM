import { useEffect, useRef, useState } from 'react';
import { lang, t } from '../lib/i18n';
import type { Theme } from '../lib/theme';
import { clerkLook, clerkScripts, type ClerkColors, type ClerkSite } from './clerkFlow';

export type { ClerkSite } from './clerkFlow';
export { clerkReturn } from './clerkFlow';

export type ClerkSession = {
  id: string;
  status: string;
  getToken: (options?: { skipCache?: boolean }) => Promise<string | null>;
};

type ClerkApi = {
  session?: ClerkSession | null;
  load: (options: Record<string, unknown>) => Promise<void>;
  addListener: (listener: (state: { session?: ClerkSession | null }) => void) => () => void;
  mountSignIn: (node: HTMLDivElement, props: Record<string, unknown>) => void;
  unmountSignIn: (node: HTMLDivElement) => void;
  signOut: (options?: Record<string, unknown>) => Promise<unknown>;
  __internal_updateProps?: (props: Record<string, unknown>) => unknown;
};

declare global {
  interface Window {
    Clerk?: ClerkApi;
    __internal_ClerkUICtor?: unknown;
  }
}

const LOAD_TIMEOUT_MS = 15_000;
let loading: Promise<ClerkApi> | null = null;

function addScript(src: string, key?: string): Promise<void> {
  return new Promise((resolve, reject) => {
    const script = document.createElement('script');
    script.src = src;
    script.async = true;
    script.crossOrigin = 'anonymous';
    if (key) {
      script.setAttribute('data-clerk-publishable-key', key);
    }
    script.onload = () => resolve();
    script.onerror = () => {
      script.remove();
      reject(new Error('clerk'));
    };
    document.head.appendChild(script);
  });
}

function nothing(): void {
  return;
}

function update(clerk: ClerkApi | undefined, props: Record<string, unknown>): Promise<void> {
  try {
    return Promise.resolve(clerk?.__internal_updateProps?.(props)).then(nothing, nothing);
  } catch {
    return Promise.resolve();
  }
}

function loadClerk(site: ClerkSite, first: Record<string, unknown>): Promise<ClerkApi> {
  if (loading) {
    return loading;
  }
  const scripts = clerkScripts(site.frontend_api);
  if (!scripts) {
    return Promise.reject(new Error('clerk'));
  }
  const promise = new Promise<ClerkApi>((resolve, reject) => {
    const timer = window.setTimeout(() => reject(new Error('clerk')), LOAD_TIMEOUT_MS);
    const ui = window.__internal_ClerkUICtor ? Promise.resolve() : addScript(scripts.ui);
    const js = window.Clerk ? Promise.resolve() : addScript(scripts.js, site.publishable_key);
    Promise.all([ui, js])
      .then(async () => {
        const clerk = window.Clerk;
        const ClerkUI = window.__internal_ClerkUICtor;
        if (!clerk || !ClerkUI) {
          throw new Error('clerk');
        }
        await clerk.load({ ...first, ui: { ClerkUI }, telemetry: false, routerPush: nothing, routerReplace: nothing });
        return clerk;
      })
      .then(resolve, reject)
      .finally(() => window.clearTimeout(timer));
  });
  loading = promise;
  promise.catch(() => {
    if (loading === promise) {
      loading = null;
    }
  });
  return promise;
}

async function localization(): Promise<unknown> {
  if (lang() !== 'ru') {
    return undefined;
  }
  const { ruRU } = await import('@clerk/localizations/ru-RU');
  return ruRU;
}

function colors(node: HTMLElement): ClerkColors {
  const probe = document.createElement('span');
  probe.hidden = true;
  node.appendChild(probe);
  const canvas = document.createElement('canvas');
  canvas.width = 1;
  canvas.height = 1;
  const paint = canvas.getContext('2d', { willReadFrequently: true });
  const read = (name: string): string => {
    probe.style.color = `var(${name})`;
    const value = getComputedStyle(probe).color;
    if (!paint) {
      return value;
    }
    paint.clearRect(0, 0, 1, 1);
    paint.fillStyle = value;
    paint.fillRect(0, 0, 1, 1);
    const [r = 0, g = 0, b = 0, a = 0] = paint.getImageData(0, 0, 1, 1).data;
    return a === 255 ? `rgb(${r}, ${g}, ${b})` : `rgba(${r}, ${g}, ${b}, ${Math.round((a / 255) * 1000) / 1000})`;
  };
  const result = {
    primary: read('--btn'),
    primaryInk: read('--btn-ink'),
    danger: read('--bad'),
    ink: read('--ink'),
    muted: read('--muted'),
    surface: read('--surface'),
    line: read('--line'),
  };
  probe.remove();
  return result;
}

function look(node: HTMLElement): Record<string, unknown> {
  return clerkLook(colors(node), getComputedStyle(node).fontSize || '15px');
}

export function signOutClerk(): Promise<void> {
  const clerk = window.Clerk;
  if (!clerk?.session) {
    return Promise.resolve();
  }
  return clerk.signOut().then(nothing, nothing);
}

type Props = {
  site: ClerkSite;
  theme: Theme;
  keep: boolean;
  home?: string | null;
  hidden?: boolean;
  onSession: (session: ClerkSession) => void;
};

export function ClerkForm({ site, theme, keep, home = null, hidden = false, onSession }: Props) {
  const node = useRef<HTMLDivElement>(null);
  const sessionRef = useRef(onSession);
  sessionRef.current = onSession;
  const keepRef = useRef(keep);
  const homeRef = useRef(home);
  homeRef.current = home;
  const [state, setState] = useState<'loading' | 'ready' | 'failed'>('loading');
  const [retry, setRetry] = useState(0);

  useEffect(() => {
    let gone = false;
    let stop: (() => void) | null = null;
    let mounted: HTMLDivElement | null = null;
    const seen = new Set<string>();
    setState('loading');
    (async () => {
      const el = node.current;
      if (!el) {
        return;
      }
      const words = await localization();
      const clerk = await loadClerk(site, { appearance: look(el), localization: words });
      if (gone) {
        return;
      }
      await update(clerk, { appearance: look(el), options: { localization: words } });
      if (!keepRef.current && clerk.session) {
        await clerk.signOut().then(nothing, nothing);
      }
      if (gone) {
        return;
      }
      stop = clerk.addListener(({ session }) => {
        if (session && session.status === 'active' && !seen.has(session.id)) {
          seen.add(session.id);
          sessionRef.current(session);
        }
      });
      const back = homeRef.current ?? window.location.pathname;
      clerk.mountSignIn(el, {
        routing: 'hash',
        withSignUp: true,
        forceRedirectUrl: back,
        signUpForceRedirectUrl: back,
      });
      mounted = el;
      setState('ready');
    })().catch(() => {
      if (!gone) {
        setState('failed');
      }
    });
    return () => {
      gone = true;
      stop?.();
      if (mounted) {
        window.Clerk?.unmountSignIn(mounted);
      }
    };
  }, [site.frontend_api, site.publishable_key, retry]);

  useEffect(() => {
    const el = node.current;
    if (state !== 'ready' || !el) {
      return;
    }
    const frame = window.requestAnimationFrame(() => {
      void update(window.Clerk, { appearance: look(el) });
    });
    return () => window.cancelAnimationFrame(frame);
  }, [theme, state]);

  return (
    <div className="cb-clerk" hidden={hidden}>
      {state === 'loading' ? (
        <p className="cb-clerk-wait cb-muted" aria-busy="true">
          {t('Готовим вход…')}
        </p>
      ) : null}
      {state === 'failed' ? (
        <div className="cb-clerk-wait">
          <p className="cb-error" role="alert">
            {t('Форма входа не загрузилась')}
          </p>
          <button type="button" className="cb-second" onClick={() => setRetry((n) => n + 1)}>
            {t('Повторить')}
          </button>
        </div>
      ) : null}
      <div ref={node} className="cb-clerk-box" />
    </div>
  );
}
