export type LinkRow = { id: number; tariff: string | null; current: string | null; problem: string | null };

export type LinkStatus = 'changed' | 'changed_partly' | 'already' | 'failed' | 'skipped';

export type LinkOutcome = { id: number; status: LinkStatus; url: string | null; problem: string | null; sent: boolean };

export type LinkTarget = { id: number; current: string };

export type LinkLine = { id: number; title: string; text: string; tone: 'plain' | 'muted' | 'warn'; url: string | null };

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

const links = (n: number) => `${n} ${plural(n, 'новую ссылку', 'новые ссылки', 'новых ссылок')}`;

export function title(row: LinkRow, index: number): string {
  return `Подписка ${index + 1}${row.tariff ? ` · ${row.tariff}` : ''}`;
}

export function merged(before: LinkOutcome[], next: LinkOutcome[]): LinkOutcome[] {
  const fresh = new Map(next.map((row) => [row.id, row]));
  const known = new Set(before.map((row) => row.id));
  return [...before.map((row) => fresh.get(row.id) ?? row), ...next.filter((row) => !known.has(row.id))];
}

const FINAL: LinkStatus[] = ['changed', 'changed_partly', 'already'];

export function targets(rows: LinkRow[], outcome: LinkOutcome[]): LinkTarget[] {
  const ready = new Set(outcome.filter((row) => FINAL.includes(row.status)).map((row) => row.id));
  return rows.flatMap((row) => (row.current !== null && !ready.has(row.id) ? [{ id: row.id, current: row.current }] : []));
}

export function lines(rows: LinkRow[], outcome: LinkOutcome[]): LinkLine[] {
  const done = new Map(outcome.map((row) => [row.id, row]));
  const all = rows.map((row, index): LinkLine => {
    const result = done.get(row.id);
    const base = { id: row.id, title: title(row, index), url: result?.url ?? null };
    if (!result) {
      return row.problem ? { ...base, text: row.problem, tone: 'warn' } : { ...base, text: 'ссылка сменится', tone: 'muted' };
    }
    const sent = result.sent ? ', отправлена клиенту' : '';
    switch (result.status) {
      case 'changed':
        return { ...base, text: `новая ссылка выпущена${sent}`, tone: 'plain' };
      case 'changed_partly':
        return { ...base, text: `новая ссылка выпущена${sent}, но устройства отключились не все: отключите их в карточке`, tone: 'warn' };
      case 'already':
        return { ...base, text: 'ссылка уже новая', tone: 'plain' };
      case 'skipped':
        return { ...base, text: result.problem ?? 'не меняли', tone: 'warn' };
      default:
        return { ...base, text: `не сменилась: ${result.problem ?? 'нет ответа'}`, tone: 'warn' };
    }
  });
  return outcome.length > 0 ? [...all.filter((line) => line.tone === 'warn'), ...all.filter((line) => line.tone !== 'warn')] : all;
}

export function runLabel(left: number, started: boolean): string {
  if (started) {
    return `Повторить для оставшихся (${left})`;
  }
  return left > 0 ? `Выпустить ${links(left)}` : 'Выпустить новые ссылки';
}

export function summary(outcome: LinkOutcome[], left: number): string {
  const ready = outcome.filter((row) => FINAL.includes(row.status)).length;
  if (left === 0) {
    return `Готово: ${ready} ${plural(ready, 'подписка', 'подписки', 'подписок')} с новыми ссылками.`;
  }
  return ready === 0 ? 'Ссылки не сменились, старые продолжают работать.' : `Сменилось: ${ready}, осталось: ${left}. У оставшихся старые ссылки пока работают.`;
}
