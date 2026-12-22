type Page = { querySelector(selectors: string): { getAttribute(name: string): string | null } | null };

const LOGO = /^\/api\/public\/theme\/[0-9a-f]{16}\.(png|jpg|webp)$/;

export function servedThemeLogo(page: Page | null): string | null {
  const logo = page?.querySelector('meta[name="sn-theme-logo"]')?.getAttribute('content') ?? '';
  return LOGO.test(logo) ? logo : null;
}

export function withThemeLogo<S extends { logo_url?: string | null }>(site: S, logo: string | null): S {
  return logo ? { ...site, logo_url: logo } : site;
}
