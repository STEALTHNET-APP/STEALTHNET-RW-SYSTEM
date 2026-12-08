export type SortKey = 'created' | 'subscription' | 'days_left' | 'devices' | 'balance' | 'paid';
export type SortDir = 'asc' | 'desc';
export type Sort = { key: SortKey; dir: SortDir };
export type SortAccess = { balance: boolean; money: boolean };

type SortDef = {
  key: SortKey;
  column: string;
  first: SortDir;
  short: Record<SortDir, string>;
  words: Record<SortDir, string>;
  need?: keyof SortAccess;
};

export const DEFAULT_SORT: Sort = { key: 'created', dir: 'desc' };

const MORE = { short: { desc: 'Больше', asc: 'Меньше' }, words: { desc: 'больше сверху', asc: 'меньше сверху' } };

export const SORTS: SortDef[] = [
  { key: 'created', column: 'Клиент', first: 'desc', short: { desc: 'Новые', asc: 'Старые' }, words: { desc: 'новые сверху', asc: 'старые сверху' } },
  {
    key: 'subscription',
    column: 'Подписка',
    first: 'asc',
    short: { asc: 'Активные', desc: 'Без подписки' },
    words: { asc: 'активные сверху', desc: 'без подписки сверху' },
  },
  { key: 'days_left', column: 'Осталось', first: 'asc', short: { asc: 'Меньше', desc: 'Больше' }, words: { asc: 'меньше сверху', desc: 'больше сверху' } },
  { key: 'devices', column: 'Устройства', first: 'desc', ...MORE },
  { key: 'balance', column: 'Баланс', first: 'desc', ...MORE, need: 'balance' },
  { key: 'paid', column: 'Оплачено', first: 'desc', ...MORE, need: 'money' },
];

export function sortDef(key: SortKey): SortDef {
  return SORTS.find((def) => def.key === key) ?? SORTS[0]!;
}

export function allowed(key: SortKey, access: SortAccess): boolean {
  const need = sortDef(key).need;
  return need ? access[need] : true;
}

export function sameSort(a: Sort, b: Sort): boolean {
  return a.key === b.key && a.dir === b.dir;
}

export function sortValue(sort: Sort): string | null {
  return sameSort(sort, DEFAULT_SORT) ? null : `${sort.key}_${sort.dir}`;
}

export function parseSort(raw: string | null, access: SortAccess): Sort {
  const value = raw?.trim() ?? '';
  const dir: SortDir | null = value.endsWith('_asc') ? 'asc' : value.endsWith('_desc') ? 'desc' : null;
  if (!dir) {
    return DEFAULT_SORT;
  }
  const key = value.slice(0, value.length - dir.length - 1);
  const def = SORTS.find((item) => item.key === key);
  if (!def || !allowed(def.key, access)) {
    return DEFAULT_SORT;
  }
  return { key: def.key, dir };
}

export function writeSort(sort: Sort, base: URLSearchParams): URLSearchParams {
  const next = new URLSearchParams(base);
  const value = sortValue(sort);
  if (value) {
    next.set('sort', value);
  } else {
    next.delete('sort');
  }
  return next;
}

export function nextSort(current: Sort, key: SortKey): Sort {
  if (current.key !== key) {
    return { key, dir: sortDef(key).first };
  }
  return { key, dir: current.dir === 'asc' ? 'desc' : 'asc' };
}

export function dirsOf(key: SortKey): SortDir[] {
  return sortDef(key).first === 'desc' ? ['desc', 'asc'] : ['asc', 'desc'];
}

export function sortText(sort: Sort): string {
  const def = sortDef(sort.key);
  return `${def.column}: ${def.words[sort.dir]}`;
}
