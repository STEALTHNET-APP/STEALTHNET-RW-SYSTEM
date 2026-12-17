export type SubState = 'active' | 'expiring' | 'limited' | 'expired' | 'disabled' | 'missing' | 'unknown';

export type SubKind = 'paid' | 'trial' | 'gift' | 'promo' | 'manual' | 'custom';

export type SubRow = {
  id: number;
  client: {
    id: number;
    name: string | null;
    telegram_id: string | null;
    telegram_username: string | null;
    email: string | null;
  };
  remna_username: string | null;
  tariff_id: number | null;
  tariff_name: string | null;
  kind: SubKind;
  status: SubState;
  expire_at: string | null;
  traffic_used_bytes: number | null;
  traffic_limit_bytes: number | null;
  devices_count: number | null;
  hwid_limit: number | null;
  created_at: string;
  autorenew: { enabled: boolean; provider: string | null; cancelling: boolean };
};

export type SubPage = { items: SubRow[]; next: string | null };

export type SubPreview = {
  requested: number;
  found: number;
  missing: number[];
  clients: number;
  active: number;
  paid: number;
  paid_active: number;
  autorenew: number;
};

export type SubFailure = { id: number; code: string; message: string };

export type SubOutcome = { deleted: number[]; already: number[]; failed: SubFailure[]; stopped: boolean };

export type SubFact = { key: string; label: string; value: number; note: string; warn: boolean };

export const SUB_CHUNK = 25;

export const SUB_PREVIEW_MAX = 1000;

const SKIPPED = 'subscription.remna_skipped';

const NAMES_SHOWN = 5;

export const FILTER_KEYS = ['q', 'status', 'kind', 'tariff', 'ends', 'ended', 'autorenew'] as const;

export const DEFAULT_SORT = 'expire';

const SORTS = ['expire', '-expire', '-created', 'created'];

export const STATE_WORD: Record<SubState, [string, string]> = {
  active: ['Активна', 'var(--ink-2)'],
  expiring: ['Истекает', 'var(--warn)'],
  limited: ['Трафик исчерпан', 'var(--warn)'],
  expired: ['Истекла', 'var(--muted)'],
  disabled: ['Отключена', 'var(--bad)'],
  missing: ['Нет в Remnawave', 'var(--bad)'],
  unknown: ['Нет данных', 'var(--muted)'],
};

export const KIND_WORD: Record<SubKind, string> = {
  paid: 'Оплаченная',
  trial: 'Пробная',
  gift: 'Подарок',
  manual: 'Выданная',
  promo: 'По промокоду',
  custom: 'Своя сборка',
};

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

export function subWord(n: number): string {
  return `${n} ${plural(n, 'подписка', 'подписки', 'подписок')}`;
}

export function sortOf(params: URLSearchParams): string {
  const raw = params.get('sort') ?? '';
  return SORTS.includes(raw) ? raw : DEFAULT_SORT;
}

export function filtered(params: URLSearchParams): boolean {
  return FILTER_KEYS.some((key) => Boolean(params.get(key)?.trim()));
}

export function patched(params: URLSearchParams, patch: Record<string, string | null>): URLSearchParams {
  const next = new URLSearchParams(params);
  for (const [key, value] of Object.entries(patch)) {
    if (value && !(key === 'sort' && value === DEFAULT_SORT)) {
      next.set(key, value);
    } else {
      next.delete(key);
    }
  }
  return next;
}

export function listPath(params: URLSearchParams, after: string | null, limit: number): string {
  const query = new URLSearchParams();
  for (const key of FILTER_KEYS) {
    const value = params.get(key)?.trim();
    if (value) {
      query.set(key, value);
    }
  }
  query.set('sort', sortOf(params));
  query.set('limit', String(limit));
  if (after) {
    query.set('after', after);
  }
  return `/api/admin/subscriptions?${query}`;
}

export function appended(shown: SubRow[], fresh: SubRow[]): SubRow[] {
  const known = new Set(shown.map((row) => row.id));
  return [...shown, ...fresh.filter((row) => !known.has(row.id))];
}

export function clientPath(row: SubRow): string {
  return `/admin/clients/${row.client.id}?sub=${row.id}`;
}

export const EMPTY: SubOutcome = { deleted: [], already: [], failed: [], stopped: false };

export function joined(into: SubOutcome, part: SubOutcome): SubOutcome {
  return {
    deleted: [...into.deleted, ...part.deleted],
    already: [...into.already, ...part.already],
    failed: [...into.failed, ...part.failed],
    stopped: into.stopped || part.stopped,
  };
}

export function untouched(ids: number[]): SubOutcome {
  return {
    ...EMPTY,
    failed: ids.map((id) => ({ id, code: SKIPPED, message: 'не удаляли: Remnawave не отвечает' })),
    stopped: true,
  };
}

export function broken(ids: number[], message: string): SubOutcome {
  return { ...EMPTY, failed: ids.map((id) => ({ id, code: 'request', message })) };
}

export async function deleteAll(
  ids: number[],
  send: (part: number[]) => Promise<SubOutcome>,
  explain: (err: unknown) => string,
  progress: (done: number) => void,
): Promise<SubOutcome> {
  let outcome = EMPTY;
  for (let at = 0; at < ids.length; at += SUB_CHUNK) {
    try {
      outcome = joined(outcome, await send(ids.slice(at, at + SUB_CHUNK)));
    } catch (err) {
      outcome = joined(outcome, broken(ids.slice(at, at + SUB_CHUNK), explain(err)));
    }
    if (outcome.stopped) {
      return joined(outcome, untouched(ids.slice(at + SUB_CHUNK)));
    }
    progress(Math.min(at + SUB_CHUNK, ids.length));
  }
  return outcome;
}

export function previewSum(parts: SubPreview[]): SubPreview | null {
  const [first, ...rest] = parts;
  if (!first) {
    return null;
  }
  return rest.reduce(
    (sum, part) => ({
      requested: sum.requested + part.requested,
      found: sum.found + part.found,
      missing: [...sum.missing, ...part.missing],
      clients: sum.clients + part.clients,
      active: sum.active + part.active,
      paid: sum.paid + part.paid,
      paid_active: sum.paid_active + part.paid_active,
      autorenew: sum.autorenew + part.autorenew,
    }),
    first,
  );
}

export function previewLead(preview: SubPreview): string {
  const n = preview.found;
  if (!n) {
    return 'Отмеченные подписки уже удалены.';
  }
  const head = `${plural(n, 'Удалится', 'Удалятся', 'Удалятся')} ${subWord(n)}, вернуть ${n === 1 ? 'её' : 'их'} будет нельзя.`;
  const gone = preview.missing.length;
  return gone ? `${head} Ещё ${gone} уже ${plural(gone, 'удалена', 'удалены', 'удалены')}.` : head;
}

export function previewFacts(preview: SubPreview): SubFact[] {
  const all: SubFact[] = [
    { key: 'active', label: 'Действующие', value: preview.active, note: 'перестанут работать сразу', warn: true },
    {
      key: 'paid',
      label: 'Оплаченные',
      value: preview.paid,
      note: preview.paid_active ? `из них действуют ${preview.paid_active}, деньги не возвращаются` : 'ни одна уже не действует',
      warn: preview.paid_active > 0,
    },
    { key: 'autorenew', label: 'С автопродлением', value: preview.autorenew, note: 'автопродление отключится', warn: false },
  ];
  return all.filter((fact) => fact.value > 0);
}

export function deleteLabel(n: number): string {
  return `Удалить ${n} ${plural(n, 'подписку', 'подписки', 'подписок')}`;
}

export function stillPicked(picked: number[], outcome: SubOutcome): number[] {
  const gone = new Set([...outcome.deleted, ...outcome.already]);
  return picked.filter((id) => !gone.has(id));
}

export function reportHead(outcome: SubOutcome): string {
  const done = outcome.deleted.length;
  const left = outcome.failed.length;
  const already = outcome.already.length;
  const parts: string[] = [];
  if (done || (!left && !already)) {
    parts.push(`${plural(done, 'Удалена', 'Удалены', 'Удалено')} ${subWord(done)}.`);
  }
  if (already) {
    parts.push(`${done ? 'Ещё ' : ''}${subWord(already)} ${plural(already, 'была удалена', 'были удалены', 'было удалено')} раньше.`);
  }
  if (left) {
    parts.push(`Не удалось удалить: ${left}, ${left === 1 ? 'она по-прежнему отмечена' : 'они по-прежнему отмечены'}.`);
  }
  return parts.join(' ');
}

function listed(names: string[]): string {
  return names.length <= NAMES_SHOWN ? names.join(', ') : `${names.slice(0, NAMES_SHOWN).join(', ')} и ещё ${names.length - NAMES_SHOWN}`;
}

export function reportReasons(outcome: SubOutcome, nameOf: (id: number) => string): { names: string; why: string }[] {
  const groups = new Map<string, string[]>();
  for (const fail of outcome.failed) {
    const names = groups.get(fail.message) ?? [];
    names.push(nameOf(fail.id));
    groups.set(fail.message, names);
  }
  return [...groups.entries()].map(([why, names]) => ({ names: listed(names), why }));
}

export type TariffName = { id: number; name: string; deleted: boolean };

export const STATE_CHIPS: Array<[SubState | 'all', string]> = [
  ['all', 'Все'],
  ['active', 'Активные'],
  ['expiring', 'Истекают за 3 дня'],
  ['limited', 'Трафик исчерпан'],
  ['expired', 'Истекли'],
  ['disabled', 'Отключены'],
  ['missing', 'Нет в Remnawave'],
];

export const KINDS: SubKind[] = ['paid', 'trial', 'gift', 'manual', 'promo', 'custom'];

export const SORT_WORD: Array<[string, string]> = [
  ['expire', 'Скоро закончатся'],
  ['-expire', 'Давно закончились'],
  ['-created', 'Сначала новые'],
  ['created', 'Сначала старые'],
];

export type Term = { key: 'ends' | 'ended'; days: number };

export const TERMS: Term[] = [
  { key: 'ends', days: 3 },
  { key: 'ends', days: 7 },
  { key: 'ends', days: 30 },
  { key: 'ended', days: 7 },
  { key: 'ended', days: 30 },
  { key: 'ended', days: 90 },
];

export function termText(term: Term): string {
  const span = `${term.days} ${plural(term.days, 'день', 'дня', 'дней')}`;
  return term.key === 'ends' ? `Закончатся за ${span}` : `Закончились за ${span}`;
}

export function termOf(params: URLSearchParams): Term | null {
  for (const key of ['ends', 'ended'] as const) {
    const days = Number(params.get(key));
    if (Number.isInteger(days) && days > 0) {
      return { key, days };
    }
  }
  return null;
}

export function listOf(params: URLSearchParams, key: 'kind' | 'tariff'): string[] {
  return (params.get(key) ?? '').split(',').map((part) => part.trim()).filter(Boolean);
}

export function flipped(list: string[], value: string): string | null {
  const next = list.includes(value) ? list.filter((item) => item !== value) : [...list, value];
  return next.length ? next.join(',') : null;
}

function firstOf(names: string[]): string {
  const [first, ...rest] = names;
  return rest.length ? `${first} и ещё ${rest.length}` : (first ?? '');
}

export function tariffText(params: URLSearchParams, tariffs: TariffName[]): string | null {
  const names = listOf(params, 'tariff').map((id) => (id === 'none' ? 'без тарифа' : (tariffs.find((tariff) => String(tariff.id) === id)?.name ?? `№${id}`)));
  return names.length ? `Тариф: ${firstOf(names)}` : null;
}

export function kindText(params: URLSearchParams): string | null {
  const names = listOf(params, 'kind').map((kind) => (KIND_WORD[kind as SubKind] ?? kind).toLowerCase());
  return names.length ? `Вид: ${firstOf(names)}` : null;
}

export function renewText(params: URLSearchParams): string | null {
  const value = params.get('autorenew');
  return value === 'yes' ? 'Автопродление включено' : value === 'no' ? 'Без автопродления' : null;
}

export function conditionsText(params: URLSearchParams, tariffs: TariffName[]): string[] {
  const query = params.get('q')?.trim();
  const state = STATE_CHIPS.find(([key]) => key !== 'all' && key === params.get('status'));
  const term = termOf(params);
  return [
    query ? `Поиск: «${query}»` : null,
    state ? `Статус: ${state[1].toLowerCase().replace('remnawave', 'Remnawave')}` : null,
    tariffText(params, tariffs),
    kindText(params),
    term ? termText(term) : null,
    renewText(params),
  ].filter((text): text is string => text !== null);
}

export function renewWord(row: SubRow): string {
  if (row.autorenew.cancelling) {
    return 'Отключается';
  }
  if (!row.autorenew.enabled) {
    return 'Нет';
  }
  return row.autorenew.provider ?? 'С баланса';
}

export function handleOf(row: SubRow): string {
  const { telegram_username: username, email, telegram_id: telegram } = row.client;
  if (username) {
    return `@${username}`;
  }
  return email ?? (telegram && row.client.name?.trim() ? `id ${telegram}` : `№${row.client.id}`);
}

export function endedAgo(iso: string, now = Date.now()): string {
  const at = new Date(iso);
  if (at.toDateString() === new Date(now).toDateString()) {
    return 'Сегодня';
  }
  const passed = Math.floor((now - at.getTime()) / 86_400_000);
  return passed < 1 ? 'Вчера' : `${passed} ${plural(passed, 'день', 'дня', 'дней')} назад`;
}

export function headerSort(current: string, column: 'created' | 'expire'): string {
  if (column === 'created') {
    return current === '-created' ? 'created' : '-created';
  }
  return current === 'expire' ? '-expire' : 'expire';
}

export function filledPercent(used: number | null, limit: number | null): number | null {
  if (!limit || limit <= 0) {
    return null;
  }
  return Math.min(100, Math.max(0, Math.round(((used ?? 0) / limit) * 100)));
}
