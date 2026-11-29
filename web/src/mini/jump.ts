import { api, ApiError } from '../lib/api';
import { appScheme } from '../lib/appScheme';
import { t } from '../lib/i18n';
import { webApp } from './telegram';

export type Spot = { platform: string; app: string; step: number; button?: number };

export const JUMP_WAIT_MS = 8000;

export function needsJump(link: string): boolean {
  return Boolean(webApp()?.openLink) && appScheme(link) !== null;
}

export async function jump(subscription: number, spot: Spot): Promise<void> {
  const controller = new AbortController();
  const timer = window.setTimeout(() => controller.abort(), JUMP_WAIT_MS);
  let token: string;
  try {
    ({ token } = await api<{ token: string }>(`/api/client/subscriptions/${subscription}/app-link`, { method: 'POST', body: spot, signal: controller.signal }));
  } catch (err) {
    throw err instanceof ApiError ? err : new ApiError(0, 'timeout', t('Сервер долго не отвечает. Попробуйте ещё раз'));
  } finally {
    window.clearTimeout(timer);
  }
  try {
    webApp()?.openLink?.(`${window.location.origin}/open-app#${token}`);
  } catch {
    throw new ApiError(0, 'openLink', t('Telegram не открыл браузер. Попробуйте ещё раз'));
  }
}

// Telegram on iPhone opens links only right inside the tap. jump() asks the
// server first and calls openLink after the answer, so iOS silently ignores it.
// Fetch the one-time token ahead of time and open the page synchronously on tap.
type Ready = { token: string; until: number };
const ready = new Map<string, Ready>();
const preparing = new Set<string>();
const READY_MARGIN_MS = 60_000;

function spotKey(subscription: number, spot: Spot): string {
  return `${subscription}:${spot.platform}:${spot.app}:${spot.step}:${spot.button ?? ''}`;
}

export async function prepare(subscription: number, spot: Spot): Promise<void> {
  const key = spotKey(subscription, spot);
  const have = ready.get(key);
  if (preparing.has(key) || (have && have.until - Date.now() > READY_MARGIN_MS)) {
    return;
  }
  preparing.add(key);
  try {
    const { token, expires_in } = await api<{ token: string; expires_in?: number }>(`/api/client/subscriptions/${subscription}/app-link`, { method: 'POST', body: spot });
    ready.set(key, { token, until: Date.now() + (expires_in ?? 600) * 1000 });
  } catch {
    // the tap falls back to jump()
  } finally {
    preparing.delete(key);
  }
}

/** Opens a prepared link right away; false when nothing usable is prepared. */
export function jumpNow(subscription: number, spot: Spot): boolean {
  const key = spotKey(subscription, spot);
  const have = ready.get(key);
  ready.delete(key);
  const open = webApp()?.openLink;
  if (!have || !open || have.until - Date.now() < 5_000) {
    return false;
  }
  try {
    open(`${window.location.origin}/open-app#${have.token}`);
    return true;
  } catch {
    return false;
  }
}
