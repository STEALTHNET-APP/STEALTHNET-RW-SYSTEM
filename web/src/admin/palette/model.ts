import type { IconName } from '../../lib/icons';
import type { Permission } from '../../lib/types';

export type Target = { key: string; label: string; to: string; icon: IconName; where: string | null; words: string[] };

export type NavEntry = { key: string; label: string; to: string; icon: IconName };

export type SectionEntry = { label: string; to: string; need: Permission[] };

type Can = (permission: Permission) => boolean;

type Inner = { key: string; label: string; to: string; icon: IconName; where: string; need: Permission[]; module?: string; words?: string[] };

const INNER: Inner[] = [
  { key: 'subscriptions', label: 'Подписки', to: '/admin/clients/subscriptions', icon: 'users', where: 'Клиенты', need: ['clients_read'], words: ['все подписки', 'удалить подписки'] },
  { key: 'antibot', label: 'Антибот', to: '/admin/clients/antibot', icon: 'users', where: 'Клиенты', need: ['clients_read', 'modules'], module: 'antibot' },
  { key: 'limits', label: 'Лимиты трафика', to: '/admin/clients/limits', icon: 'users', where: 'Клиенты', need: ['clients_read', 'modules'], module: 'limits' },
  { key: 'torrents', label: 'Торренты', to: '/admin/clients/torrents', icon: 'users', where: 'Клиенты', need: ['clients_read', 'modules'], module: 'torrents' },
  { key: 'blocks', label: 'Блокировки', to: '/admin/clients/blocks', icon: 'users', where: 'Клиенты', need: ['clients_read', 'modules'], module: 'blocks' },
  { key: 'infra-squads', label: 'Сквады', to: '/admin/infra/squads', icon: 'server', where: 'Инфраструктура', need: ['infrastructure'] },
  { key: 'infra-hosts', label: 'Хосты', to: '/admin/infra/hosts', icon: 'server', where: 'Инфраструктура', need: ['infrastructure'] },
  { key: 'infra-billing', label: 'Оплата серверов', to: '/admin/infra/billing', icon: 'server', where: 'Инфраструктура', need: ['infrastructure'], words: ['хостинг'] },
  { key: 'remna-sync', label: 'Синхронизация с Remnawave', to: '/admin/settings/remnawave/sync', icon: 'refresh', where: 'Настройки', need: ['remna_sync'] },
  { key: 'bots-extra', label: 'Дополнительные боты', to: '/admin/settings/bot/extra', icon: 'sliders', where: 'Настройки', need: ['bot_management'] },
  { key: 'antishare', label: 'Анти-шаринг', to: '/admin/clients/antishare', icon: 'users', where: 'Клиенты', need: ['clients_read', 'modules'], module: 'antishare', words: ['посторонние'] },
  { key: 'geography', label: 'География', to: '/admin/clients/geography', icon: 'users', where: 'Клиенты', need: ['clients_read', 'modules'], module: 'antishare', words: ['страны', 'операторы', 'карта'] },
];

const PROFILE: Inner[] = [
  { key: 'security', label: 'Безопасность', to: '/admin/security', icon: 'user', where: 'Профиль', need: [], words: ['пароль', '2fa', 'вход'] },
  { key: 'bug-report', label: 'Сообщить об ошибке', to: '/admin/bug-report', icon: 'flag', where: 'Профиль', need: [] },
];

const WORDS: Record<string, string[]> = {
  home: ['обзор', 'сводка'],
  clients: ['пользователи', 'подписки'],
  support: ['обращения', 'тикеты', 'чат'],
  money: ['платежи', 'оплаты', 'счета', 'возвраты'],
  tariffs: ['цены', 'периоды'],
  infra: ['ноды', 'серверы', 'сервера'],
  audit: ['аудит', 'журнал'],
  'payment-events': ['вебхуки', 'платёжки'],
};

export function fold(text: string): string {
  return text.toLowerCase().replace(/ё/g, 'е').replace(/\s+/g, ' ').trim();
}

function tokens(text: string): string[] {
  return fold(text)
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean);
}

export function paletteTargets(nav: NavEntry[], sections: SectionEntry[], modules: readonly string[], can: Can): Target[] {
  const out: Target[] = nav.map((item) => ({ key: item.key, label: item.label, to: item.to, icon: item.icon, where: null, words: WORDS[item.key] ?? [] }));
  const known = new Set(out.map((item) => item.to));
  const push = (inner: Inner) => {
    if (known.has(inner.to) || !inner.need.every(can) || (inner.module && !modules.includes(inner.module))) {
      return;
    }
    known.add(inner.to);
    out.push({ key: inner.key, label: inner.label, to: inner.to, icon: inner.icon, where: inner.where, words: inner.words ?? [] });
  };
  INNER.forEach(push);
  for (const section of sections) {
    if (section.need.every(can) && !known.has(section.to)) {
      known.add(section.to);
      out.push({ key: `settings:${section.to}`, label: section.label, to: section.to, icon: 'sliders', where: 'Настройки', words: [] });
    }
  }
  PROFILE.forEach(push);
  return out;
}

function rank(target: Target, words: string[], whole: string): number | null {
  const label = tokens(target.label);
  const rest = [...tokens(target.where ?? ''), ...target.words.flatMap(tokens)];
  let best = 0;
  for (const word of words) {
    if (label.some((token) => token.startsWith(word))) {
      continue;
    }
    if (rest.some((token) => token.startsWith(word))) {
      best = Math.max(best, 2);
      continue;
    }
    return null;
  }
  if (best === 0 && fold(target.label).startsWith(whole)) {
    return 0;
  }
  return best === 0 ? 1 : best;
}

export function matchTargets(targets: Target[], query: string): Target[] {
  const whole = fold(query);
  if (!whole) {
    return targets;
  }
  const words = tokens(whole);
  if (words.length === 0) {
    return [];
  }
  const scored: Array<[Target, number, number]> = [];
  targets.forEach((target, index) => {
    const score = rank(target, words, whole);
    if (score !== null) {
      scored.push([target, score, index]);
    }
  });
  scored.sort((a, b) => a[1] - b[1] || a[2] - b[2]);
  return scored.map(([target]) => target);
}

export function clientQuery(query: string, canRead: boolean): string | null {
  const text = query.trim();
  if (!canRead || !text) {
    return null;
  }
  const bare = text.replace(/^№\s*/, '');
  if (/^\d+$/.test(bare)) {
    return text;
  }
  return Array.from(text).length >= 2 ? text.slice(0, 200) : null;
}

export type KeyLike = {
  key: string;
  code?: string;
  metaKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  defaultPrevented?: boolean;
  repeat?: boolean;
};

export function opensPalette(event: KeyLike, mac: boolean): boolean {
  if (event.altKey || event.shiftKey || event.defaultPrevented || event.repeat) {
    return false;
  }
  const key = event.key.toLowerCase();
  if (event.code !== 'KeyK' && key !== 'k' && key !== 'л') {
    return false;
  }
  return mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
}

export function shortcutLabel(mac: boolean): string {
  return mac ? '⌘K' : 'Ctrl+K';
}

export function isMac(platform: string): boolean {
  return /mac|iphone|ipad|ipod/i.test(platform);
}

export type FocusLike = { isContentEditable?: boolean; tagName?: string } | null;

export function inTextEditor(target: FocusLike): boolean {
  return !!target && (target.isContentEditable === true || target.tagName === 'TEXTAREA');
}
