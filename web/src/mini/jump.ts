import { api, ApiError } from '../lib/api';
import { appScheme } from '../lib/appScheme';
import { t } from '../lib/i18n';
import { telegramWeb } from '../lib/telegramUrl';
import { webApp } from './telegram';

export type Spot = { platform: string; app: string; step: number; button?: number };

export const JUMP_WAIT_MS = 8000;
export const LINK_LIFE_MS = 10 * 60_000;
export const RENEW_BEFORE_MS = 3 * 60_000;
export const RENEW_EVERY_MS = 60_000;
export const TAP_MARGIN_MS = 30_000;

type Ready = { token: string; until: number };

const ready = new Map<string, Ready>();
const asking = new Set<string>();

export function needsJump(link: string): boolean {
  return Boolean(webApp()?.openLink) && appScheme(telegramWeb(link)) !== null;
}

export function readyAhead(): boolean {
  return webApp()?.platform === 'ios';
}

function keyOf(subscription: number, spot: Spot): string {
  return [subscription, spot.platform, spot.app, spot.step, spot.button ?? ''].join(':');
}

async function issue(subscription: number, spot: Spot): Promise<string> {
  const controller = new AbortController();
  const timer = window.setTimeout(() => controller.abort(), JUMP_WAIT_MS);
  try {
    const { token } = await api<{ token: string }>(`/api/client/subscriptions/${subscription}/app-link`, { method: 'POST', body: spot, signal: controller.signal });
    return token;
  } catch (err) {
    throw err instanceof ApiError ? err : new ApiError(0, 'timeout', t('Сервер долго не отвечает. Попробуйте ещё раз'));
  } finally {
    window.clearTimeout(timer);
  }
}

function open(token: string): void {
  try {
    webApp()?.openLink?.(`${window.location.origin}/open-app#${token}`);
  } catch {
    throw new ApiError(0, 'openLink', t('Telegram не открыл браузер. Попробуйте ещё раз'));
  }
}

export async function jump(subscription: number, spot: Spot): Promise<void> {
  open(await issue(subscription, spot));
}

export async function prepare(subscription: number, spot: Spot): Promise<void> {
  const key = keyOf(subscription, spot);
  const since = Date.now();
  const have = ready.get(key);
  if (asking.has(key) || (have && have.until - since > RENEW_BEFORE_MS)) {
    return;
  }
  asking.add(key);
  try {
    ready.set(key, { token: await issue(subscription, spot), until: since + LINK_LIFE_MS });
  } catch {
    return;
  } finally {
    asking.delete(key);
  }
}

export function keepReady(subscription: number, spot: Spot): () => void {
  void prepare(subscription, spot);
  const timer = window.setInterval(() => void prepare(subscription, spot), RENEW_EVERY_MS);
  return () => window.clearInterval(timer);
}

export function jumpNow(subscription: number, spot: Spot): boolean {
  const key = keyOf(subscription, spot);
  const have = ready.get(key);
  ready.delete(key);
  if (!have || have.until - Date.now() < TAP_MARGIN_MS) {
    return false;
  }
  open(have.token);
  return true;
}
