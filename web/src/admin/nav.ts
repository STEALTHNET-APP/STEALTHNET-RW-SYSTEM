import type { IconName } from '../lib/icons';
import { isIconName } from '../lib/icons';
import type { Me, Permission } from '../lib/types';
import { menuAllowed, ownPages } from './menuAccess';
import { extPageLink } from './modules/ext';

export type NavItem = {
  key: string;
  label: string;
  icon: IconName;
  to: string;
  group: 'core' | 'module' | 'system';
  badge?: number;
  badgeLabel?: string;
  dot?: boolean;
  blank?: boolean;
  exclude?: string[];
};

const PAYMENT_EVENTS = '/admin/money/webhooks';

const CORE: Array<{ key: string; label: string; icon: IconName; to: string; need?: Permission; exclude?: string[] }> = [
  { key: 'home', label: 'Главная', icon: 'home', to: '/admin', need: 'clients_read' },
  { key: 'clients', label: 'Клиенты', icon: 'users', to: '/admin/clients', need: 'clients_read' },
  { key: 'support', label: 'Поддержка', icon: 'chat', to: '/admin/support', need: 'support' },
  { key: 'money', label: 'Деньги', icon: 'card', to: '/admin/money', need: 'money', exclude: [PAYMENT_EVENTS] },
  { key: 'tariffs', label: 'Тарифы', icon: 'tag', to: '/admin/tariffs', need: 'tariffs' },
  { key: 'infra', label: 'Инфраструктура', icon: 'server', to: '/admin/infra', need: 'infrastructure' },
];

const BADGE_LABEL: Record<string, string> = {
  support: 'без ответа',
  money: 'ждут решения',
};

export function navItems(me: Me, can: (p: Permission) => boolean, supportBadge?: number, updateDot?: boolean, moneyBadge?: number): NavItem[] {
  const badges: Record<string, number | undefined> = { support: supportBadge, money: moneyBadge };
  const items: NavItem[] = CORE.filter((item) => !item.need || can(item.need)).map((item) => ({
    key: item.key,
    label: item.label,
    icon: item.icon,
    to: item.to,
    group: 'core',
    badge: badges[item.key] || undefined,
    badgeLabel: BADGE_LABEL[item.key],
    exclude: item.exclude,
  }));
  for (const entry of [...me.menu].sort((a, b) => a.order - b.order)) {
    if (!menuAllowed(entry.module, can)) {
      continue;
    }
    items.push({
      key: `m-${entry.module}`,
      label: entry.label,
      icon: isIconName(entry.icon) ? entry.icon : 'blocks',
      to: `/admin/m/${entry.module}`,
      group: 'module',
    });
  }
  for (const page of ownPages(me.admin.role, me.modules ?? [], can)) {
    items.push({
      key: `m-${page.module}`,
      label: page.label,
      icon: isIconName(page.icon) ? page.icon : 'blocks',
      to: `/admin/m/${page.module}`,
      group: 'module',
    });
  }
  for (const page of me.pages ?? []) {
    items.push({ key: `x-${page.id}`, label: page.title, icon: 'blocks', to: extPageLink(page.id), group: 'module' });
  }
  if (can('modules')) {
    items.push({ key: 'modules', label: 'Модули', icon: 'blocks', to: '/admin/modules', group: 'system' });
  }
  if (can('audit_log')) {
    items.push({ key: 'audit', label: 'Журнал действий', icon: 'book', to: '/admin/audit', group: 'system' });
  }
  if (can('money')) {
    items.push({ key: 'payment-events', label: 'Уведомления платёжек', icon: 'receipt', to: PAYMENT_EVENTS, group: 'system' });
  }
  if (can('settings')) {
    items.push({ key: 'settings', label: 'Настройки', icon: 'sliders', to: '/admin/settings', group: 'system', dot: updateDot || undefined });
  }
  if (me.site_open) {
    items.push({ key: 'site', label: 'На сайт', icon: 'external', to: '/', group: 'system', blank: true });
  }
  return items;
}

export function isCurrent(item: NavItem, path: string): boolean {
  if (item.blank) {
    return false;
  }
  if (item.exclude?.some((p) => path === p || path.startsWith(`${p}/`))) {
    return false;
  }
  if (item.to === '/admin') {
    return path === '/admin' || path === '/admin/';
  }
  return path === item.to || path.startsWith(`${item.to}/`);
}
