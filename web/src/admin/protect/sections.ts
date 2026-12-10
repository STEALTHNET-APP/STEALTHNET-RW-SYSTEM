import type { Permission } from '../../lib/types';

export type Sections = { antibot: boolean; limits: boolean; torrents: boolean; antishare: boolean; blocks: boolean };

export const PROTECT_CLOSED = 'Раздел доступен администраторам с правами «Клиенты» и «Модули».';

export function seesProtect(can: (permission: Permission) => boolean): boolean {
  return can('clients_read') && can('modules');
}

export function protectSections(modules: readonly string[] | undefined, allowed: boolean): Sections {
  const enabled = allowed ? (modules ?? []) : [];
  return {
    antibot: enabled.includes('antibot'),
    limits: enabled.includes('limits'),
    torrents: enabled.includes('torrents'),
    antishare: enabled.includes('antishare'),
    blocks: enabled.includes('blocks'),
  };
}

export function clientFrom(raw: string | null): number | null {
  return raw && /^[1-9]\d{0,15}$/.test(raw) ? Number(raw) : null;
}
