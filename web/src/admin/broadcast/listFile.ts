import { groupDigits, plural } from '../../lib/format';

export type Numbers = 'telegram' | 'client';

export type ListAudience = { kind: 'list'; list_id: number; total: number };

export type LoadedList = {
  list_id: number | null;
  total: number;
  rows: number;
  by: { telegram: number; email: number; client: number };
  duplicates: number;
  blocked: number;
  missing: number;
  missing_values: string[];
  unread: number;
  numeric: boolean;
};

export type ListLimits = { list_rows: number; list_bytes: number };

export const ACCEPT_LIST = '.csv,.txt,text/csv,text/plain';

export function listFileProblem(file: { name: string; size: number }, limits: ListLimits): string | null {
  if (/\.(xlsx?|ods|numbers)$/i.test(file.name)) {
    return 'Это таблица, а нужен текстовый файл. Сохраните её как CSV и загрузите снова';
  }
  if (!/\.(csv|txt|tsv)$/i.test(file.name)) {
    return 'Нужен файл .csv или .txt';
  }
  if (file.size === 0) {
    return 'Файл пустой';
  }
  if (file.size > limits.list_bytes) {
    return `Файл больше ${Math.round(limits.list_bytes / 1_000_000)}${' '}МБ: разделите его на части`;
  }
  return null;
}

export function foundClients(total: number): string {
  return `${groupDigits(total)}${' '}${plural(total, 'клиент', 'клиента', 'клиентов')}`;
}

export function listFacts(list: LoadedList): Array<{ title: string; value: number }> {
  return [
    { title: 'Найдено', value: list.total },
    { title: 'Не найдено', value: list.missing },
    { title: 'Повторы', value: list.duplicates },
    ...(list.unread > 0 ? [{ title: 'Не прочитано', value: list.unread }] : []),
  ];
}

export function foundBy(list: LoadedList): string | null {
  const parts = [
    list.by.telegram > 0 ? `по Telegram ID ${groupDigits(list.by.telegram)}` : null,
    list.by.email > 0 ? `по почте ${groupDigits(list.by.email)}` : null,
    list.by.client > 0 ? `по номеру клиента ${groupDigits(list.by.client)}` : null,
  ].filter((part): part is string => part !== null);
  return parts.length > 0 ? `Найдено ${parts.join(', ')}` : null;
}

export function missingText(values: string[]): string {
  return values.join('\n');
}
