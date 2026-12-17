export type Drafts = Record<string, string>;
export type Followed = { key: string; follows?: string };

export function shownText(drafts: Drafts, entry: Followed): string {
  return drafts[entry.key] ?? (entry.follows ? drafts[entry.follows] : undefined) ?? '';
}

export function putText(drafts: Drafts, entry: Followed, value: string): Drafts {
  const next = { ...drafts, [entry.key]: value };
  if (entry.follows && value === drafts[entry.follows]) {
    delete next[entry.key];
  }
  return next;
}

export function fillDraft(drafts: Drafts, entry: Followed, saved: string | null | undefined, standard: string): void {
  if (!entry.follows) {
    drafts[entry.key] = saved ?? standard;
  } else if (typeof saved === 'string') {
    drafts[entry.key] = saved;
  }
}

export function textChanged(drafts: Drafts, entry: Followed, saved: string | null | undefined, standard: string): boolean {
  if (entry.follows) {
    return (drafts[entry.key] ?? null) !== (saved ?? null);
  }
  return (drafts[entry.key] ?? '') !== (saved ?? standard);
}

export function textBody(drafts: Drafts, entry: Followed, standard: string): string | null {
  const own = drafts[entry.key];
  if (entry.follows) {
    return own ?? null;
  }
  return (own ?? '') === standard ? null : (own ?? '');
}
