export type SkipReason = 'hidden' | 'system' | 'panel';

export type SkippedFile = { path: string; reason: SkipReason; label: string };

export type OwnSiteArchive = {
  version: string;
  name: string;
  files: number;
  bytes: number;
  uploaded_at: string;
  skipped: SkippedFile[];
  skipped_total: number;
  template?: boolean;
};

export type OwnSiteLimits = { archive_bytes: number; site_bytes: number; files: number };

export type OwnSiteView = {
  enabled: boolean;
  showing: boolean;
  landing_enabled: boolean;
  archive: OwnSiteArchive | null;
  limits: OwnSiteLimits;
};

export type MainPage = 'landing' | 'own' | 'cabinet';

export type PreviewSource = 'landing' | 'own';

const NBSP = ' ';
const KB = 1024;
const MB = 1024 * 1024;

function decimal(value: number): string {
  const rounded = value >= 10 ? Math.round(value) : Math.round(value * 10) / 10;
  return String(rounded).replace('.', ',');
}

export function fileSize(bytes: number): string {
  if (bytes >= MB) {
    return `${decimal(bytes / MB)}${NBSP}МБ`;
  }
  if (bytes >= KB) {
    return `${decimal(bytes / KB)}${NBSP}КБ`;
  }
  return `${bytes}${NBSP}Б`;
}

export function mainPage(landingActive: boolean, site: Pick<OwnSiteView, 'enabled' | 'archive'> | null): MainPage {
  if (landingActive) {
    return 'landing';
  }
  return site?.enabled && site.archive ? 'own' : 'cabinet';
}

export function archiveProblem(file: { name: string; size: number }, limits: OwnSiteLimits): string | null {
  if (!/\.zip$/i.test(file.name)) {
    return 'Нужен zip-архив: в корне index.html, рядом стили, картинки и скрипты';
  }
  if (file.size === 0) {
    return 'Файл пустой';
  }
  if (file.size > limits.archive_bytes) {
    return `Архив больше ${fileSize(limits.archive_bytes)}. Уменьшите картинки и видео или вынесите их на другой хостинг`;
  }
  return null;
}

export function archiveUrl(name: string): string {
  return `/api/admin/settings/own-site/archive?name=${encodeURIComponent(name)}`;
}

export const SAMPLE = '/api/admin/settings/own-site/sample';

export function sitePreviewUrl(version: string): string {
  return `/api/public/own-site/${encodeURIComponent(version)}/`;
}

export function previewSource(page: MainPage, picked: PreviewSource | null, hasArchive: boolean): PreviewSource {
  if (!hasArchive) {
    return 'landing';
  }
  return picked ?? (page === 'own' ? 'own' : 'landing');
}
