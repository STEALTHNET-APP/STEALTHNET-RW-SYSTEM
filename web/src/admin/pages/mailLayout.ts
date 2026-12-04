export type Header = 'logo_name' | 'logo' | 'none';
export type Paint = 'brand' | 'custom';
export type Backdrop = 'gray' | 'white' | 'custom';
export type Corners = 'round' | 'square';
export type Font = 'sans' | 'serif';
export type Scheme = 'light' | 'dark';

export type Layout = {
  header: Header;
  button: Paint;
  button_color: string | null;
  backdrop: Backdrop;
  backdrop_color: string | null;
  corners: Corners;
  font: Font;
};

export const GRAY = '#f2f4f7';
export const WHITE = '#ffffff';
const DARK_QUERY = '@media (prefers-color-scheme: dark)';

export function normalizeColor(raw: string): string | null {
  const digits = raw.trim().replace(/^#/, '');
  if (!/^[0-9a-f]+$/i.test(digits)) {
    return null;
  }
  if (digits.length === 3) {
    return `#${[...digits].map((c) => c + c).join('')}`.toLowerCase();
  }
  if (digits.length === 6) {
    return `#${digits}`.toLowerCase();
  }
  return null;
}

export function backdropColor(layout: Layout): string {
  if (layout.backdrop === 'white') {
    return WHITE;
  }
  if (layout.backdrop === 'custom') {
    return normalizeColor(layout.backdrop_color ?? '') ?? GRAY;
  }
  return GRAY;
}

function sameChoice(a: string, aColor: string | null, b: string, bColor: string | null): boolean {
  return a === b && (a !== 'custom' || normalizeColor(aColor ?? '') === normalizeColor(bColor ?? ''));
}

export function layoutChanges(draft: Layout, saved: Layout): number {
  let count = 0;
  if (draft.header !== saved.header) {
    count += 1;
  }
  if (!sameChoice(draft.button, draft.button_color, saved.button, saved.button_color)) {
    count += 1;
  }
  if (!sameChoice(draft.backdrop, draft.backdrop_color, saved.backdrop, saved.backdrop_color)) {
    count += 1;
  }
  if (draft.corners !== saved.corners) {
    count += 1;
  }
  if (draft.font !== saved.font) {
    count += 1;
  }
  return count;
}

export function layoutProblem(layout: Layout): string | null {
  if (layout.button === 'custom' && !normalizeColor(layout.button_color ?? '')) {
    return 'Цвет кнопок: нужен цвет в виде #RRGGBB';
  }
  if (layout.backdrop === 'custom' && !normalizeColor(layout.backdrop_color ?? '')) {
    return 'Фон вокруг письма: нужен цвет в виде #RRGGBB';
  }
  return null;
}

export function sendable(layout: Layout): Layout {
  return {
    ...layout,
    button_color: normalizeColor(layout.button_color ?? ''),
    backdrop_color: normalizeColor(layout.backdrop_color ?? ''),
  };
}

export function themed(html: string, scheme: Scheme): string {
  return html.split(DARK_QUERY).join(scheme === 'dark' ? '@media all' : '@media not all');
}
