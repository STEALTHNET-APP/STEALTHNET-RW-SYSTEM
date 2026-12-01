import type { Money } from '../../lib/format';

export type DeletePreview = {
  requested: number;
  found: number;
  missing: number[];
  remna_users: number;
  active: number;
  active_trial: number;
  balance_clients: number;
  balance: Money;
  paid_clients: number;
  paid: Money;
  autorenew: number;
};

export type DeleteFailure = { id: number; code: string; message: string };

export type DeleteOutcome = { deleted: number[]; failed: DeleteFailure[] };

export type Fact = { key: string; label: string; value: number; note: string; warn: boolean };

export type Reason = { names: string; why: string };

export const CHUNK = 25;

export const PREVIEW_MAX = 1000;

const SKIPPED = 'client.remna_skipped';

const NAMES_SHOWN = 5;

function plural(n: number, one: string, few: string, many: string): string {
  const mod10 = Math.abs(n) % 10;
  const mod100 = Math.abs(n) % 100;
  if (mod10 === 1 && mod100 !== 11) {
    return one;
  }
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) {
    return few;
  }
  return many;
}

export function chunks<T>(items: T[], size = CHUNK): T[][] {
  const out: T[][] = [];
  for (let at = 0; at < items.length; at += size) {
    out.push(items.slice(at, at + size));
  }
  return out;
}

export function merge(into: DeleteOutcome, part: DeleteOutcome): DeleteOutcome {
  return { deleted: [...into.deleted, ...part.deleted], failed: [...into.failed, ...part.failed] };
}

export function lost(ids: number[], message: string): DeleteOutcome {
  return { deleted: [], failed: ids.map((id) => ({ id, code: 'request', message })) };
}

export function combine(parts: DeletePreview[]): DeletePreview | null {
  const [first, ...rest] = parts;
  if (!first) {
    return null;
  }
  return rest.reduce(
    (sum, part) => ({
      requested: sum.requested + part.requested,
      found: sum.found + part.found,
      missing: [...sum.missing, ...part.missing],
      remna_users: sum.remna_users + part.remna_users,
      active: sum.active + part.active,
      active_trial: sum.active_trial + part.active_trial,
      balance_clients: sum.balance_clients + part.balance_clients,
      balance: { minor: sum.balance.minor + part.balance.minor, currency: sum.balance.currency },
      paid_clients: sum.paid_clients + part.paid_clients,
      paid: { minor: sum.paid.minor + part.paid.minor, currency: sum.paid.currency },
      autorenew: sum.autorenew + part.autorenew,
    }),
    first,
  );
}

export function lead(preview: DeletePreview): string {
  const n = preview.found;
  if (!n) {
    return 'Отмеченные клиенты уже удалены или не найдены.';
  }
  const head = `${plural(n, 'Удалится', 'Удалятся', 'Удалятся')} ${n} ${plural(n, 'клиент', 'клиента', 'клиентов')}, вернуть ${n === 1 ? 'его' : 'их'} будет нельзя.`;
  const gone = preview.missing.length;
  if (!gone) {
    return head;
  }
  return `${head} Ещё ${gone} уже ${plural(gone, 'удалён', 'удалены', 'удалены')} или не ${plural(gone, 'найден', 'найдены', 'найдены')}.`;
}

export function confirmLabel(n: number): string {
  return `Удалить ${n} ${plural(n, 'клиента', 'клиентов', 'клиентов')}`;
}

export function facts(preview: DeletePreview, fmt: (value: Money) => string): Fact[] {
  const all: Fact[] = [
    {
      key: 'active',
      label: 'Действующая подписка',
      value: preview.active,
      note: preview.active_trial ? `из них пробная у ${preview.active_trial}` : 'подписка перестанет работать',
      warn: true,
    },
    {
      key: 'balance',
      label: 'Деньги на балансе',
      value: preview.balance_clients,
      note: `${fmt(preview.balance)} пропадут вместе с клиентами`,
      warn: true,
    },
    {
      key: 'remna',
      label: 'Пользователи в Remnawave',
      value: preview.remna_users,
      note: 'удалятся, ссылки и устройства перестанут работать',
      warn: false,
    },
    {
      key: 'paid',
      label: 'Платили раньше',
      value: preview.paid_clients,
      note: `всего ${fmt(preview.paid)}, оплаты останутся в отчётах`,
      warn: false,
    },
    {
      key: 'autorenew',
      label: 'Автопродление',
      value: preview.autorenew,
      note: 'отменится у платёжки',
      warn: false,
    },
  ];
  return all.filter((fact) => fact.value > 0);
}

export function remaining(selected: number[], outcome: DeleteOutcome): number[] {
  const gone = new Set(outcome.deleted);
  return selected.filter((id) => !gone.has(id));
}

export function headline(outcome: DeleteOutcome, total: number): string {
  const done = outcome.deleted.length;
  const left = outcome.failed.length;
  if (!left) {
    return `${plural(done, 'Удалён', 'Удалено', 'Удалено')} ${done} ${plural(done, 'клиент', 'клиента', 'клиентов')}`;
  }
  if (!done) {
    return left === 1 ? 'Клиента удалить не получилось, он по-прежнему отмечен.' : `Никого не удалили, все ${left} по-прежнему отмечены.`;
  }
  return `Удалено ${done} из ${total}. Остальные ${left} по-прежнему отмечены.`;
}

function joinNames(names: string[]): string {
  if (names.length <= NAMES_SHOWN) {
    return names.join(', ');
  }
  return `${names.slice(0, NAMES_SHOWN).join(', ')} и ещё ${names.length - NAMES_SHOWN}`;
}

function why(fail: DeleteFailure): string {
  if (fail.code === 'not_found') {
    return 'уже удалён или не найден';
  }
  if (fail.code === SKIPPED) {
    return fail.message;
  }
  return `не удалось: ${fail.message}`;
}

export function reasons(outcome: DeleteOutcome, nameOf: (id: number) => string): Reason[] {
  const groups = new Map<string, string[]>();
  for (const fail of outcome.failed) {
    const text = why(fail);
    const names = groups.get(text) ?? [];
    names.push(nameOf(fail.id));
    groups.set(text, names);
  }
  return [...groups.entries()].map(([text, names]) => ({ names: joinNames(names), why: text }));
}
