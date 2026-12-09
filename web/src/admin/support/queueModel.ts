export type QueueAdmin = { id: number; email: string };

export type QueueRules = { sla_minutes: number; work: boolean };

export type QueueMark = { claimed_by: QueueAdmin | null; due_at: string | null; late: boolean };

export type ThreadQueue = QueueMark & { first_reply_at: string | null; rules: QueueRules };

export type Viewer = { id: number; email: string };

export type Urgency = 'late' | 'soon' | 'calm';

export type SlashToken = { start: number; end: number; query: string };

type Titled = { title: string; text: string };

export const QUEUE_MODULE = 'support_queue';

const SLASH = /(?:^|\s)\/([^\s/]{0,40})$/u;

export function adminName(email: string): string {
  const at = email.indexOf('@');
  return at > 0 ? email.slice(0, at) : email;
}

export function claimWho(claim: QueueAdmin | null, me: number): string | null {
  if (!claim) {
    return null;
  }
  return claim.id === me ? 'вас' : adminName(claim.email);
}

export function urgency(mark: Pick<QueueMark, 'due_at' | 'late'>, slaMinutes: number, now: number): Urgency | null {
  if (!mark.due_at) {
    return null;
  }
  const due = Date.parse(mark.due_at);
  if (Number.isNaN(due)) {
    return null;
  }
  if (mark.late || due <= now) {
    return 'late';
  }
  return due - now <= Math.max(slaMinutes, 1) * 15_000 ? 'soon' : 'calm';
}

export function wholeMinutes(from: number, to: number): number {
  return Math.max(0, Math.floor((to - from) / 60_000));
}

export function dayShift(iso: string, now: number): number {
  const start = (date: Date) => new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
  return Math.round((start(new Date(iso)) - start(new Date(now))) / 86_400_000);
}

export function slashToken(text: string, caret: number): SlashToken | null {
  if (caret < 1 || caret > text.length) {
    return null;
  }
  const found = SLASH.exec(text.slice(0, caret));
  if (!found) {
    return null;
  }
  const query = found[1] ?? '';
  return { start: caret - query.length - 1, end: caret, query };
}

function fold(value: string): string {
  return value.toLocaleLowerCase('ru').replaceAll('ё', 'е');
}

export function slashMatches<T extends Titled>(items: T[], query: string, limit = 8): T[] {
  const wanted = fold(query);
  if (!wanted) {
    return items.slice(0, limit);
  }
  const titled = items.filter((item) => fold(item.title).includes(wanted));
  const found = titled.length > 0 ? titled : items.filter((item) => fold(item.text).includes(wanted));
  return found.slice(0, limit);
}
