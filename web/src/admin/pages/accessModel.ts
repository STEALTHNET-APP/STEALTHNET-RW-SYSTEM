import type { AdminRole, ModuleAccess, ModulePages, Permission } from '../../lib/types';

export type UtmLinkBrief = { id: number; title: string; source: string; medium: string | null; campaign: string | null; archived?: boolean };

export type UtmSource = { name: string; links: number };

export type ModulePage = { id: string; title: string; name: string; enabled: boolean; permission: Permission; permission_title: string };

export type Access = {
  permissions: Permission[];
  utm_links: number[] | null;
  utm_sources: string[] | null;
  utm_sums: boolean;
  module_pages: ModulePages;
};

export const NO_ACCESS: Access = { permissions: [], utm_links: null, utm_sources: null, utm_sums: false, module_pages: {} };

export const ACCESS_GROUPS: Array<{ title: string; items: Array<[Permission, string]> }> = [
  {
    title: 'Клиенты',
    items: [
      ['clients_read', 'Просмотр'],
      ['clients_finance', 'Просмотр финансов клиента'],
      ['clients_disconnect', 'Отключение устройств'],
      ['clients_write', 'Изменения'],
      ['clients_delete', 'Удаление клиентов и подписок'],
      ['clients_login', 'Вход за клиента'],
      ['clients_export', 'Выгрузка в CSV и JSON'],
      ['discounts', 'Личные скидки'],
      ['balance', 'Изменение баланса'],
      ['withdrawals', 'Заявки на вывод'],
    ],
  },
  { title: 'Поддержка', items: [['support', 'Обращения клиентов']] },
  {
    title: 'Деньги',
    items: [
      ['money', 'Платежи, суммы, аналитика, рефералы'],
      ['refunds', 'Возвраты'],
    ],
  },
  {
    title: 'Тарифы и серверы',
    items: [
      ['tariffs', 'Тарифы'],
      ['infrastructure', 'Инфраструктура'],
    ],
  },
  {
    title: 'Маркетинг',
    items: [
      ['broadcast', 'Рассылки'],
      ['promo', 'Промокоды'],
      ['promolinks', 'Промо-ссылки'],
      ['gifts', 'Подарки'],
      ['contests', 'Конкурсы'],
      ['roulette', 'Рулетка'],
      ['utm', 'UTM-метки'],
    ],
  },
  {
    title: 'Система',
    items: [
      ['modules', 'Модули'],
      ['settings', 'Настройки'],
      ['audit_log', 'Журнал действий'],
      ['backups', 'Резервные копии'],
      ['remna_sync', 'Синхронизация с Remnawave'],
      ['bot_management', 'Дополнительные боты'],
    ],
  },
];

const NEEDS: Partial<Record<Permission, Permission[]>> = {
  clients_finance: ['clients_read'],
  clients_disconnect: ['clients_read'],
  clients_write: ['clients_read'],
  clients_login: ['clients_read'],
  clients_export: ['clients_read'],
  clients_delete: ['clients_read', 'clients_write'],
  discounts: ['clients_read'],
  balance: ['clients_read'],
  withdrawals: ['clients_read'],
};

export const PART_OF: Partial<Record<Permission, [Permission, string]>> = {
  clients_disconnect: ['clients_write', 'входит в «Изменения»'],
  discounts: ['money', 'входят в «Деньги»'],
  balance: ['money', 'входит в «Деньги»'],
  withdrawals: ['money', 'входят в «Деньги»'],
};

export function toggled(access: Access, permission: Permission): Access {
  const on = access.permissions.includes(permission);
  const permissions = on
    ? access.permissions.filter((p) => p !== permission && !NEEDS[p]?.includes(permission))
    : [...new Set([...access.permissions, permission, ...(NEEDS[permission] ?? [])])];
  const utm = permissions.includes('utm');
  const utm_links = utm ? access.utm_links : null;
  const utm_sources = utm ? access.utm_sources : null;
  return { ...access, permissions, utm_links, utm_sources, utm_sums: (utm_links !== null || utm_sources !== null) && access.utm_sums };
}

export function tagsOf(link: UtmLinkBrief): string {
  return [link.source, link.medium, link.campaign].filter(Boolean).join(' · ');
}

export function count(n: number, one: string, few: string, many: string): string {
  const mod10 = n % 10;
  const mod100 = n % 100;
  const word = mod10 === 1 && mod100 !== 11 ? one : mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14) ? few : many;
  return `${n} ${word}`;
}

const STAFF_RIGHTS: Partial<Record<AdminRole, Permission[]>> = {
  support: ['clients_read', 'clients_write', 'support'],
  read_only: ['clients_read'],
};

const MARKETING: Permission[] = ['broadcast', 'promo', 'promolinks', 'gifts', 'contests', 'roulette', 'utm'];

const PAGE_ACCESS: Record<ModuleAccess, string> = { view: 'просмотр', full: 'просмотр и изменения' };

export type PageRow = { id: string; title: string; access: ModuleAccess | null; note: string; installed: boolean };

export function staffRights(role: AdminRole, discounts = false, balance = false, withdrawals = false): Permission[] | null {
  const rights = STAFF_RIGHTS[role] ?? null;
  if (!rights) {
    return null;
  }
  const extra: Permission[] = [];
  if (discounts) {
    extra.push('discounts');
  }
  if (balance) {
    extra.push('balance');
  }
  if (withdrawals) {
    extra.push('withdrawals');
  }
  return [...rights, ...extra];
}

function holds(rights: Permission[], permission: Permission): boolean {
  const whole = PART_OF[permission]?.[0];
  if (rights.includes(permission) || (whole !== undefined && rights.includes(whole))) {
    return true;
  }
  return permission === 'marketing' && MARKETING.every((part) => rights.includes(part));
}

function pageNote(page: ModulePage, open: boolean): string {
  const name = page.name === page.title ? null : `«${page.name}»`;
  const module = name || !page.enabled ? ['модуль', name, page.enabled ? null : 'выключен'].filter(Boolean).join(' ') : null;
  return [module, open ? `уже открыта правом «${page.permission_title}»` : null].filter(Boolean).join(' · ');
}

export function pageRows(marks: ModulePages, pages: ModulePage[] | null, rights: Permission[]): PageRow[] {
  const installed = (pages ?? []).map((page) => ({
    id: page.id,
    title: page.title,
    access: marks[page.id] ?? null,
    note: pageNote(page, holds(rights, page.permission)),
    installed: true,
  }));
  const lost = Object.entries(marks)
    .filter(([id]) => !installed.some((row) => row.id === id))
    .map(([id, access]) => ({ id, title: id, access, note: pages ? 'такой страницы больше нет' : '', installed: false }));
  return [...installed, ...lost];
}

export function pageToggled(marks: ModulePages, id: string): ModulePages {
  const { [id]: marked, ...rest } = marks;
  return marked ? rest : { ...rest, [id]: 'view' };
}

export function pageChanges(marks: ModulePages, id: string): ModulePages {
  return { ...marks, [id]: marks[id] === 'full' ? 'view' : 'full' };
}

function pageNames(marks: ModulePages, pages: ModulePage[] | null): string[] {
  return pageRows(marks, pages, []).flatMap((row) => (row.access ? [`${row.title} (${PAGE_ACCESS[row.access]})`] : []));
}

export function pagesSummary(marks: ModulePages, pages: ModulePage[] | null): string {
  return pageNames(marks, pages).join(' · ') || 'не отмечены';
}

export function newAdminBody(email: string, role: AdminRole, access: Access): Record<string, unknown> {
  if (role === 'custom') {
    return { email, role, ...access };
  }
  return staffRights(role) && Object.keys(access.module_pages).length ? { email, role, module_pages: access.module_pages } : { email, role };
}

export function accessReady(access: Access): boolean {
  const marked = access.permissions.length > 0 || Object.keys(access.module_pages).length > 0;
  return marked && access.utm_links?.length !== 0 && access.utm_sources?.length !== 0;
}

function utmScope(access: Access): string | null {
  const sums = access.utm_sums ? ', с суммами' : '';
  if (access.utm_sources) {
    return `${count(access.utm_sources.length, 'источник', 'источника', 'источников')}${sums}`;
  }
  return access.utm_links ? `${count(access.utm_links.length, 'ссылка', 'ссылки', 'ссылок')}${sums}` : null;
}

export function accessSummary(access: Access, pages: ModulePage[] | null): string {
  const names: string[] = [];
  const scope = utmScope(access);
  for (const group of ACCESS_GROUPS) {
    const on = group.items.filter(([p]) => access.permissions.includes(p));
    if (!on.length) {
      continue;
    }
    if (group.title === 'Маркетинг' || group.title === 'Система' || group.title === 'Тарифы и серверы') {
      for (const [p, label] of on) {
        names.push(p === 'utm' && scope ? `${label} (${scope})` : label);
      }
    } else {
      names.push(`${group.title}: ${on.map(([, label]) => label.toLowerCase()).join(', ')}`);
    }
  }
  names.push(...pageNames(access.module_pages, pages));
  return names.length ? names.join(' · ') : 'Пока ничего не отмечено';
}
