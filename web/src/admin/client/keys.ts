export type ConnectionKeys = { active: string[]; disabled: string[]; hidden: string[] };

export type KeyRow = { id: string; name: string; key: string };
export type KeyGroup = { id: keyof ConnectionKeys; title: string; rows: KeyRow[] };

const GROUPS: Array<[keyof ConnectionKeys, string]> = [
  ['active', 'Активные'],
  ['disabled', 'Отключённые'],
  ['hidden', 'Скрытые'],
];

export const NO_NAME = 'Без названия';

export function keyName(key: string): string {
  const at = key.indexOf('#');
  const raw = at < 0 ? '' : key.slice(at + 1);
  let name = raw;
  try {
    name = decodeURIComponent(raw);
  } catch {
    name = raw;
  }
  return name.trim() || NO_NAME;
}

export function keyGroups(keys: ConnectionKeys, query: string): KeyGroup[] {
  const wanted = query.trim().toLocaleLowerCase('ru');
  return GROUPS.map(([id, title]) => ({
    id,
    title,
    rows: keys[id]
      .map((key, index) => ({ id: `${id}-${index}`, name: keyName(key), key }))
      .filter((row) => row.name.toLocaleLowerCase('ru').includes(wanted)),
  })).filter((group) => group.rows.length > 0);
}

export function keyTotal(groups: KeyGroup[]): number {
  return groups.reduce((sum, group) => sum + group.rows.length, 0);
}

export function keysText(groups: KeyGroup[]): string {
  return groups.flatMap((group) => group.rows.map((row) => row.key)).join('\n');
}
