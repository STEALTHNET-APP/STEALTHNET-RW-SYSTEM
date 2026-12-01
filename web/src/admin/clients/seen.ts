const NBSP = '\u00a0';

const MONTHS = ['января', 'февраля', 'марта', 'апреля', 'мая', 'июня', 'июля', 'августа', 'сентября', 'октября', 'ноября', 'декабря'];

export type SeenLine = { text: string; online: boolean };

type SeenRow = {
  online?: boolean;
  seen_at?: string | null;
  subscription: { ended_at: string | null } | null;
};

function two(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

function dayStart(date: Date): number {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
}

export function lastSeen(iso: string, now = new Date()): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) {
    return '';
  }
  const time = `${two(date.getHours())}:${two(date.getMinutes())}`;
  const diff = Math.round((dayStart(now) - dayStart(date)) / 86_400_000);
  if (diff <= 0) {
    return `Сегодня,${NBSP}${time}`;
  }
  if (diff === 1) {
    return `Вчера,${NBSP}${time}`;
  }
  const year = date.getFullYear() === now.getFullYear() ? '' : `${NBSP}${date.getFullYear()}`;
  return `${date.getDate()}${NBSP}${MONTHS[date.getMonth()] ?? ''}${year},${NBSP}${time}`;
}

export function seenLine(row: SeenRow, now = new Date()): SeenLine | null {
  if (row.online) {
    return { text: 'Онлайн', online: true };
  }
  const when = row.seen_at ? lastSeen(row.seen_at, now) : '';
  if (when) {
    return { text: `Последний${NBSP}раз: ${when}`, online: false };
  }
  if (row.subscription && !row.subscription.ended_at) {
    return { text: 'Подключений ещё не было', online: false };
  }
  return null;
}
