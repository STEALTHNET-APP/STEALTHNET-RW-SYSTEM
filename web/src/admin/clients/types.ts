import type { Money } from '../../lib/format';

export type ClientStatus = 'active' | 'expiring' | 'trial' | 'limited' | 'expired' | 'blocked' | 'no_subscription';

export type Mirror = {
  status: 'active' | 'limited' | 'expired' | 'disabled' | null;
  expire_at: string | null;
  traffic_used_bytes: number | null;
  traffic_limit_bytes: number | null;
  traffic_strategy: string | null;
  hwid_limit: number | null;
  devices_count: number | null;
  online_at: string | null;
  first_connected_at: string | null;
  last_node: string | null;
};

export type Grace = { ended_at: string; until: string; days: number; limited?: boolean; traffic?: GraceTraffic };

export type GraceTraffic = { limit_bytes: number; used_bytes: number; exhausted_at: string | null };

export type Renewal = {
  provider: string;
  title: string;
  name: string;
  status: 'pending' | 'active' | 'cancelling' | 'cancelled' | 'failed';
  amount: { minor: number; currency: 'USD' | 'RUB' } | null;
  periodicity: string;
  every: string;
  days: number;
  next_charge_at: string | null;
  started_at: string;
  charges: number;
  email: string;
  cancel_source: string | null;
  ended_at: string | null;
  paid_until: string | null;
  problem: string | null;
  legacy: boolean;
  past_due_at?: string | null;
  consent?: { at: string; channel: string; text: string };
};

export type Subscription = {
  id: number;
  public_id: string;
  client_id: number;
  tariff_id: number | null;
  kind: 'paid' | 'trial' | 'gift' | 'promo' | 'manual' | 'custom';
  remna: { user_id: number; username: string; short_uuid: string | null } | null;
  extra_devices: number;
  period_started_at: string | null;
  period_days: number | null;
  autorenew: { enabled: boolean; period_id: number | null; pinned?: boolean };
  mirror: Mirror;
  created_at: string;
  ended_at: string | null;
  client_name?: string | null;
  archived_at?: string | null;
  deleted_by_client_at?: string | null;
  device_limit?: number | null;
  device_price?: Money | null;
};

export type Client = {
  id: number;
  public_id: string;
  status: 'active' | 'blocked';
  block_reason: string | null;
  note: string | null;
  registration_source: string;
  bot_unreachable: boolean;
  created_at: string;
  blocked_at: string | null;
};

export type ClientRow = {
  client: Client;
  name: string | null;
  telegram_id: string | null;
  telegram_username: string | null;
  email: string | null;
  status: ClientStatus;
  subscription: Subscription | null;
  tariff_name: string | null;
  balance: Money | null;
  paid_total: Money | null;
  seen_at: string | null;
  online: boolean;
};

export type Segment = 'all' | 'active' | 'expiring_soon' | 'trial' | 'never_connected' | 'expired' | 'limited' | 'blocked' | 'no_subscription';

export type SegmentCounts = {
  total: number;
  active: number;
  trial: number;
  no_subscription: number;
  expiring_soon: number;
  never_connected: number;
  expired: number;
  limited: number;
  blocked: number;
};

export function emailName(email: string | null | undefined): string | null {
  const local = email?.split('@')[0]?.trim();
  return local ? local : null;
}

type Named = {
  name: string | null;
  telegram_id: string | null;
  email?: string | null;
  subscription?: { remna?: { username: string } | null } | null;
  client: { id: number };
};

export function remnaName(row: Named): string | null {
  const named = row.name?.trim() || row.telegram_id || emailName(row.email);
  return named ? null : row.subscription?.remna?.username || null;
}

export function devicesOf(used: number, limit: number): string {
  return [used, 'из', limit > 0 ? limit : '∞'].join('\u00a0');
}

export function displayName(row: Named): string {
  if (row.name && row.name.trim()) {
    return row.name.trim();
  }
  if (row.telegram_id) {
    return `id ${row.telegram_id}`;
  }
  return emailName(row.email) ?? remnaName(row) ?? `Клиент ${row.client.id}`;
}

export const STATUS_WORD: Record<ClientStatus, [string, string]> = {
  active: ['Активна', 'var(--ink-2)'],
  expiring: ['Истекает', 'var(--warn)'],
  trial: ['Пробный', 'var(--ink-2)'],
  limited: ['Трафик исчерпан', 'var(--warn)'],
  expired: ['Истекла', 'var(--muted)'],
  blocked: ['Заблокирован', 'var(--bad)'],
  no_subscription: ['Нет подписки', 'var(--muted)'],
};
