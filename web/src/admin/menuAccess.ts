import type { Permission } from '../lib/types';

const MODULE_NEED: Record<string, Permission> = {
  analytics: 'money',
  referral: 'money',
  broadcast: 'broadcast',
  promo: 'promo',
  promolinks: 'promolinks',
  gifts: 'gifts',
  contests: 'contests',
  roulette: 'roulette',
  utm: 'utm',
};

const INSIDE: Array<{ module: string; label: string; icon: string; host: string | null }> = [
  { module: 'promolinks', label: 'Промо-ссылки', icon: 'external', host: 'promo' },
  { module: 'roulette', label: 'Рулетка', icon: 'refresh', host: null },
];

export function menuAllowed(module: string, can: (permission: Permission) => boolean): boolean {
  const need = MODULE_NEED[module];
  return !need || can(need);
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
