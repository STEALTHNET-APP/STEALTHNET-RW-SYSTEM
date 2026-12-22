import { useLayoutEffect, useState } from 'react';

export type ThemeScreen = 'landing' | 'cabinet' | 'mini' | 'connect';

type Page = { querySelector(selectors: string): { getAttribute(name: string): string | null } | null };
type Sheet = { media: string };

const STYLE = /^(landing|cabinet|mini|connect)=(\/api\/public\/theme\/[0-9a-f]{16}\.css)$/;
const WAIT_MS = 2500;

export function servedThemeStyles(page: Page | null): Partial<Record<ThemeScreen, string>> {
  const listed = page?.querySelector('meta[name="sn-theme-styles"]')?.getAttribute('content') ?? '';
  const found: Partial<Record<ThemeScreen, string>> = {};
  for (const item of listed.split(' ')) {
    const [, screen, href] = STYLE.exec(item) ?? [];
    if (screen && href) {
      found[screen as ThemeScreen] = href;
    }
  }
  return found;
}

export function themeSheets() {
  const sheets = new Set<Sheet>();
  let plain = 0;
  const media = () => (plain > 0 ? 'not all' : 'all');
  const refresh = () => sheets.forEach((sheet) => (sheet.media = media()));
  return {
    add(sheet: Sheet): () => void {
      sheets.add(sheet);
      sheet.media = media();
      return () => void sheets.delete(sheet);
    },
    hold(): () => void {
      let held = true;
      plain += 1;
      refresh();
      return () => {
        if (held) {
          held = false;
          plain -= 1;
          refresh();
        }
      };
    },
  };
}

const page = themeSheets();

export function useThemeStyles(screen: ThemeScreen): boolean {
  const [href] = useState(() => servedThemeStyles(typeof document === 'undefined' ? null : document)[screen] ?? null);
  const [settled, setSettled] = useState(false);
  useLayoutEffect(() => {
    if (!href) {
      return;
    }
    const link = document.createElement('link');
    const settle = () => setSettled(true);
    link.rel = 'stylesheet';
    link.href = href;
    link.addEventListener('load', settle);
    link.addEventListener('error', settle);
    const timer = window.setTimeout(settle, WAIT_MS);
    const drop = page.add(link);
    document.head.append(link);
    return () => {
      window.clearTimeout(timer);
      drop();
      link.remove();
    };
  }, [href]);
  return href === null || settled;
}

export function usePlainPay(): void {
  useLayoutEffect(() => page.hold(), []);
}
