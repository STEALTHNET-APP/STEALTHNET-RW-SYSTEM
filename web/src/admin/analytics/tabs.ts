import type { Permission } from '../../lib/types';

export const TABS: Array<[string, string]> = [
  ['money', 'Деньги'],
  ['days', 'По дням'],
  ['clients', 'Клиенты'],
  ['path', 'Путь клиента'],
  ['retention', 'Удержание'],
  ['payments', 'Платёжки'],
  ['sources', 'Источники'],
  ['bots', 'Боты'],
  ['tariffs', 'Тарифы'],
  ['economy', 'Экономика'],
  ['infra', 'Инфраструктура'],
  ['support', 'Поддержка'],
];

export const DAYS_TAB = 'days';
export const PATH_TAB = 'path';
export const INFRA_TAB = 'infra';

export function tabNeed(tab: string): Permission {
  return tab === INFRA_TAB ? 'infrastructure' : 'money';
}

export function openTabs(can: (permission: Permission) => boolean): Array<[string, string]> {
  return TABS.filter(([key]) => can(tabNeed(key)));
}

export function startTab(wanted: string | null, can: (permission: Permission) => boolean): string {
  const open = openTabs(can);
  return open.find(([key]) => key === wanted)?.[0] ?? open[0]?.[0] ?? 'money';
}

export function usesFilters(tab: string): boolean {
  return tab !== INFRA_TAB;
}
