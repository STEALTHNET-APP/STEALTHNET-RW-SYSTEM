export type Scope = 'all' | 'mini';

export type ThemeInfo = { id: string; name: string; version?: string; archive: string; uploaded_at: string; logo_url?: string; styled?: boolean };

export type AppliedInfo = ThemeInfo & { scope: Scope; since: string };

export type ThemesView = {
  draft: ThemeInfo | null;
  current: AppliedInfo | null;
  previous: AppliedInfo | null;
  limits: { archive_bytes: number };
};

export type ScreenKey = 'landing' | 'cabinet' | 'mini' | 'open' | 'pay';

export const SCREENS: Array<{ key: ScreenKey; name: string }> = [
  { key: 'landing', name: 'Лендинг' },
  { key: 'cabinet', name: 'Кабинет' },
  { key: 'mini', name: 'Мини-приложение' },
  { key: 'open', name: 'Подключение' },
  { key: 'pay', name: 'Оплата' },
];

export const NO_THEME = 'none';

export function shownTheme(view: ThemesView, fresh: boolean, screen: ScreenKey): string {
  if (fresh && view.draft) {
    return view.draft.id;
  }
  const { current } = view;
  return current && (current.scope === 'all' || screen === 'mini') ? current.id : NO_THEME;
}

export function zipProblem(file: { name: string; size: number }, limit: number): string | null {
  if (!/\.zip$/i.test(file.name)) {
    return 'Нужен ZIP-архив с файлом theme.json';
  }
  if (file.size === 0) {
    return 'Файл пустой';
  }
  return file.size > limit ? `Архив больше ${Math.floor(limit / 1024 / 1024)}\u00a0МБ` : null;
}

export function archivePath(id: string): string {
  return `/api/admin/settings/theme/archive?id=${encodeURIComponent(id)}`;
}
