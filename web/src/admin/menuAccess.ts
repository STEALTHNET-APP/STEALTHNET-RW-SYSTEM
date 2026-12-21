import type { Permission } from '../lib/types';

const MODULE_NEED: Record<string, Permission | Permission[]> = {
  analytics: ['money', 'infrastructure'],
  referral: 'withdrawals',
  broadcast: 'broadcast',
  promo: 'promo',
  promolinks: 'promolinks',
  gifts: 'gifts',
  contests: 'contests',
  roulette: 'roulette',
  utm: 'utm',
  stats_bot: 'utm',
  automations: 'modules',
  antishare: 'modules',
  torrents: 'modules',
  blocks: 'modules',
  leaving: 'clients_read',
  carryover: 'modules',
};

const INSIDE: Array<{ module: string; label: string; icon: string; host: string | null }> = [
  { module: 'promolinks', label: 'Промо-ссылки', icon: 'external', host: 'promo' },
  { module: 'roulette', label: 'Рулетка', icon: 'refresh', host: null },
];

export function menuAllowed(module: string, can: (permission: Permission) => boolean): boolean {
  const need = MODULE_NEED[module];
  if (!need) {
    return true;
  }
  return Array.isArray(need) ? need.some((permission) => can(permission)) : can(need);
}

export function ownPages(
  role: string,
  modules: string[],
  can: (permission: Permission) => boolean,
): Array<{ module: string; label: string; icon: string }> {
  if (role !== 'custom') {
    return [];
  }
  return INSIDE.filter((page) => modules.includes(page.module) && menuAllowed(page.module, can))
    .filter((page) => !(page.host && modules.includes(page.host) && menuAllowed(page.host, can)))
    .map(({ module, label, icon }) => ({ module, label, icon }));
}
