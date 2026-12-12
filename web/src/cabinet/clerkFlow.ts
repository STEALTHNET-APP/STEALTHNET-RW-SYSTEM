export type ClerkSite = { publishable_key: string; frontend_api: string };

export type ClerkColors = {
  primary: string;
  primaryInk: string;
  danger: string;
  ink: string;
  muted: string;
  surface: string;
  line: string;
};

const LABEL = '[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?';
const HOST = new RegExp(`^${LABEL}(?:\\.${LABEL})+$`);

export function clerkScripts(frontendApi: string): { ui: string; js: string } | null {
  const host = frontendApi.trim().toLowerCase();
  if (host.length > 253 || !HOST.test(host)) {
    return null;
  }
  const base = `https://${host}/npm`;
  return { ui: `${base}/@clerk/ui@1/dist/ui.browser.js`, js: `${base}/@clerk/clerk-js@6/dist/clerk.browser.js` };
}

export function clerkReturn(hash: string): boolean {
  return hash.startsWith('#/');
}

export function clerkLook(colors: ClerkColors, fontSize: string) {
  return {
    variables: {
      colorPrimary: colors.primary,
      colorPrimaryForeground: colors.primaryInk,
      colorDanger: colors.danger,
      colorForeground: colors.ink,
      colorMutedForeground: colors.muted,
      colorNeutral: colors.ink,
      colorBackground: colors.surface,
      colorInput: colors.surface,
      colorInputForeground: colors.ink,
      colorBorder: colors.line,
      fontFamily: 'inherit',
      fontSize,
      borderRadius: '12px',
    },
    options: {
      elevation: 'flush',
      logoPlacement: 'none',
    },
    elements: {
      rootBox: { width: '100%' },
      cardBox: { width: '100%', maxWidth: '100%', borderWidth: 0, boxShadow: 'none' },
      card: { backgroundColor: 'transparent', borderWidth: 0, boxShadow: 'none', paddingInline: 0, paddingBlock: 0 },
      footer: { background: 'transparent' },
    },
  };
}
