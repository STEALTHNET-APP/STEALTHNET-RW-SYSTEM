export type CheckState = 'never' | 'ok' | 'unreachable' | 'invalid' | 'no_build';
export type UpdateState = 'requested' | 'waiting' | 'running' | 'done' | 'failed' | 'rolled_back' | 'attention';
export type StatusKind = 'restarting' | 'running' | 'failed' | 'available' | 'quiet';

export type NoteSpan = { text: string; bold?: boolean; code?: boolean; url?: string };
export type NoteSection = { title: NoteSpan[]; installed: NoteSpan[][] };
export type ReleaseNote = { label: string; url: string; published_at: string | null; sections: NoteSection[] };
export type Notes = { since: string; releases: ReleaseNote[]; more: boolean; url: string };

export const NOTES_SHOWN = 3;

export const ACTIVE: string[] = ['requested', 'waiting', 'running'];
export const FAILED: string[] = ['failed', 'rolled_back', 'attention'];

export type StatusInput = {
  owner: boolean;
  update: { id: string; state: UpdateState } | null;
  hidden: string | null;
  offline: boolean;
  latest: boolean;
  check: { allowed: boolean; state: CheckState };
};

const NBSP = ' ';

export const CHECK_GAP = 60;

export function shown<T extends { id: string }>(update: T | null, hidden: string | null): T | null {
  return update && update.id !== hidden ? update : null;
}

export function statusKind(input: StatusInput): StatusKind {
  const update = shown(input.update, input.hidden);
  if (update && input.offline) {
    return 'restarting';
  }
  if (update && ACTIVE.includes(update.state)) {
    return 'running';
  }
  if (update && FAILED.includes(update.state)) {
    return 'failed';
  }
  if (input.latest && input.owner && input.check.allowed && input.check.state === 'ok') {
    return 'available';
  }
  return 'quiet';
}

export function notesShown<T>(releases: T[], all: boolean): { visible: T[]; hidden: number } {
  if (all || releases.length <= NOTES_SHOWN + 1) {
    return { visible: releases, hidden: 0 };
  }
  return { visible: releases.slice(0, NOTES_SHOWN), hidden: releases.length - NOTES_SHOWN };
}

export function readyAt(receivedAt: number, readyIn: number): number {
  return receivedAt + Math.max(0, readyIn) * 1000;
}

export function secondsLeft(ready: number, now: number): number {
  return ready > now ? Math.ceil((ready - now) / 1000) : 0;
}

export function checkLabel(checking: boolean, left: number): string {
  if (checking) {
    return 'Проверяю…';
  }
  return left > 0 ? `Проверить через ${left}${NBSP}с` : 'Проверить сейчас';
}

export function checkFailedNote(kind: StatusKind, state: CheckState): string | null {
  if (kind === 'failed' && (state === 'unreachable' || state === 'invalid')) {
    return 'Реестр сборок не ответил. Проверьте ещё раз через минуту.';
  }
  return null;
}
