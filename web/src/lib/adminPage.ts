type Page = { querySelector(selectors: string): { getAttribute(name: string): string | null } | null };

export function servedAdmin(page: Page | null, dev = false): boolean {
  return dev || page?.querySelector('meta[name="sn-admin"]')?.getAttribute('content') === '1';
}
