import type { Money } from '../../lib/format';

export const BALANCE_MAX = 1000;

export type Person = {
  client_id: number;
  name: string | null;
  telegram_username: string | null;
  telegram_id: string | null;
  email: string | null;
};

export type PreviewRow = Person & { balance: Money; after: Money | null; in_bot: boolean };

export type BalancePreview = { clients: PreviewRow[]; missing: number };

export type ItemStatus = 'waiting' | 'done' | 'skipped' | 'cancelled' | 'undone' | 'stuck';

export type Problem = 'not_enough' | 'gone' | 'failed';

export type ReportRow = Person & { status: ItemStatus; problem: Problem | null; balance: Money | null };

export type Counts = Record<ItemStatus, number>;

export type BalanceReport = {
  id: string;
  delta: Money;
  reason: string;
  notify: boolean;
  created_at: string;
  admin: string | null;
  undone_at: string | null;
  undone_by: string | null;
  running: boolean;
  missing: number;
  counts: Counts;
  clients?: ReportRow[];
};

export type Fmt = (value: Money) => string;

export type Line = { text: string; tone: 'plain' | 'muted' | 'warn' };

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

const toClients = (n: number) => `${n} ${plural(n, 'клиенту', 'клиентам', 'клиентам')}`;

const ofClients = (n: number) => `${n} ${plural(n, 'клиента', 'клиентов', 'клиентов')}`;

const abs = (value: Money): Money => ({ minor: Math.abs(value.minor), currency: value.currency });

const times = (value: Money, n: number): Money => ({ minor: Math.abs(value.minor) * n, currency: value.currency });

export function personTitle(row: Person): string {
  return row.name?.trim() || (row.telegram_username ? `@${row.telegram_username}` : null) || row.email || `№${row.client_id}`;
}

export function willChange(preview: BalancePreview): PreviewRow[] {
  return preview.clients.filter((row) => row.after !== null);
}

export function ordered(rows: PreviewRow[]): PreviewRow[] {
  return [...rows.filter((row) => row.after === null), ...rows.filter((row) => row.after !== null)];
}

export function previewLead(preview: BalancePreview, delta: Money, fmt: Fmt): string {
  const n = willChange(preview).length;
  const add = delta.minor > 0;
  if (n === 0) {
    return add ? 'Отмеченные клиенты уже удалены или не найдены.' : 'Ни у кого из отмеченных не хватает денег на это списание.';
  }
  const head = add ? `Начислим ${toClients(n)} по ${fmt(abs(delta))}, всего ${fmt(times(delta, n))}.` : `Спишем у ${ofClients(n)} по ${fmt(abs(delta))}, всего ${fmt(times(delta, n))}.`;
  const short = preview.clients.length - n;
  const parts = [head];
  if (short > 0) {
    parts.push(`Не хватает денег у ${ofClients(short)}: там баланс не изменится.`);
  }
  if (preview.missing > 0) {
    parts.push(`Уже удалены или не найдены: ${preview.missing}.`);
  }
  return parts.join(' ');
}

export function notifyNote(preview: BalancePreview | null): string {
  const base = 'Клиент увидит сумму, причину — нет';
  if (!preview) {
    return base;
  }
  const rows = willChange(preview);
  const silent = rows.filter((row) => !row.in_bot).length;
  if (silent === 0) {
    return base;
  }
  return `${base}. Без бота ${silent} из ${rows.length}: им сообщение не придёт`;
}

export function runLabel(delta: Money | null, n: number, fmt: Fmt): string {
  if (!delta || n === 0) {
    return delta && delta.minor < 0 ? 'Списать' : 'Начислить';
  }
  return delta.minor > 0 ? `Начислить ${toClients(n)} по ${fmt(abs(delta))}` : `Списать у ${ofClients(n)} по ${fmt(abs(delta))}`;
}

export function finished(report: BalanceReport): number {
  const c = report.counts;
  return report.undone_at ? c.undone + c.stuck : c.done + c.skipped;
}

export function progressTotal(report: BalanceReport): number {
  const c = report.counts;
  return report.undone_at ? c.undone + c.stuck + c.done : c.done + c.skipped + c.waiting;
}

export function reportLead(report: BalanceReport, fmt: Fmt): string {
  const add = report.delta.minor > 0;
  const sum = fmt(abs(report.delta));
  const c = report.counts;
  if (report.running) {
    return `${report.undone_at ? 'Отменяем' : add ? 'Начисляем' : 'Списываем'}: ${finished(report)} из ${progressTotal(report)}. Окно можно закрыть, операция продолжится.`;
  }
  const parts: string[] = [];
  if (report.undone_at) {
    if (c.undone > 0) {
      parts.push(add ? `Операция отменена: у ${ofClients(c.undone)} забрали обратно по ${sum}.` : `Операция отменена: ${toClients(c.undone)} вернули по ${sum}.`);
    } else {
      parts.push(c.stuck > 0 ? 'Отменить не получилось.' : 'Операция отменена, балансы не менялись.');
    }
    if (c.stuck > 0) {
      parts.push(`Осталось без отмены: ${c.stuck}.`);
    }
    return parts.join(' ');
  }
  if (c.done > 0) {
    parts.push(add ? `Начислено ${toClients(c.done)} по ${sum}, всего ${fmt(times(report.delta, c.done))}.` : `Списано у ${ofClients(c.done)} по ${sum}, всего ${fmt(times(report.delta, c.done))}.`);
  } else {
    parts.push('Балансы не изменились.');
  }
  if (c.skipped > 0) {
    parts.push(`Не изменился баланс у ${ofClients(c.skipped)}.`);
  }
  if (report.missing > 0) {
    parts.push(`Уже удалены или не найдены: ${report.missing}.`);
  }
  return parts.join(' ');
}

export function rowLine(row: ReportRow, report: BalanceReport, fmt: Fmt): Line {
  const add = report.delta.minor > 0;
  const now = row.balance ? fmt(row.balance) : null;
  switch (row.status) {
    case 'waiting':
      return { text: 'ждёт очереди', tone: 'muted' };
    case 'done':
      return { text: report.undone_at ? 'ждёт отмены' : now ? `стало ${now}` : 'готово', tone: report.undone_at ? 'muted' : 'plain' };
    case 'cancelled':
      return { text: 'не успели изменить', tone: 'muted' };
    case 'undone':
      return { text: now ? `отменено, стало ${now}` : 'отменено', tone: 'plain' };
    default:
      break;
  }
  if (row.problem === 'not_enough') {
    return { text: row.status === 'stuck' && add ? `уже потрачено, есть ${now ?? '—'}` : `не хватило, есть ${now ?? '—'}`, tone: 'warn' };
  }
  if (row.problem === 'gone') {
    return { text: 'клиент удалён', tone: 'muted' };
  }
  return { text: 'не получилось, баланс прежний', tone: 'warn' };
}

const ORDER: ItemStatus[] = ['stuck', 'skipped', 'waiting', 'done', 'undone', 'cancelled'];

export function orderedReport(rows: ReportRow[]): ReportRow[] {
  return [...rows].sort((a, b) => ORDER.indexOf(a.status) - ORDER.indexOf(b.status) || a.client_id - b.client_id);
}

export function canUndo(report: BalanceReport): boolean {
  const c = report.counts;
  return report.undone_at ? !report.running && c.stuck > 0 : c.done + c.waiting > 0;
}

export function undoText(report: BalanceReport, fmt: Fmt): string {
  const add = report.delta.minor > 0;
  const n = report.undone_at ? report.counts.stuck : report.counts.done;
  const sum = fmt(abs(report.delta));
  if (n === 0) {
    return 'Остановим операцию: балансы не изменятся.';
  }
  return add
    ? `Заберём обратно по ${sum} у ${ofClients(n)}. Кто уже потратил деньги и на балансе меньше ${sum}, у того ничего не спишем и покажем в отчёте. Клиентам об отмене не напишем.`
    : `Вернём по ${sum} ${toClients(n)}. Клиентам об отмене не напишем.`;
}

export function operationTitle(report: BalanceReport, fmt: Fmt): string {
  const c = report.counts;
  const n = report.undone_at ? c.undone + c.stuck + c.done : c.done + c.waiting;
  const add = report.delta.minor > 0;
  if (n === 0) {
    return add ? `Начисление по ${fmt(abs(report.delta))}` : `Списание по ${fmt(abs(report.delta))}`;
  }
  return add ? `Начисление ${toClients(n)} по ${fmt(abs(report.delta))}` : `Списание у ${ofClients(n)} по ${fmt(abs(report.delta))}`;
}

export function operationState(report: BalanceReport): string {
  if (report.running) {
    return report.undone_at ? 'отменяется' : 'выполняется';
  }
  if (report.undone_at) {
    return report.counts.stuck > 0 ? 'отменена не у всех' : 'отменена';
  }
  return report.counts.skipped > 0 ? `не изменилось у ${report.counts.skipped}` : 'выполнена';
}
