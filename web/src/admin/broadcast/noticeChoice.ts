export const NOTICES = '/api/admin/m/broadcast/site/notices';

export type NoticeKind = { id: string; title: string; caption: string; on: boolean; pop: boolean };

export type NoticeGroup = { key: string; title: string; kinds: NoticeKind[] };

export type NoticesView = { groups: NoticeGroup[]; site: { enabled: boolean; since: string | null } };

export type NoticesBody = { on: string[]; pop: string[] };

export const FOCUS = ['referral', 'traffic'];

export function bodyOf(view: NoticesView): NoticesBody {
  const kinds = view.groups.flatMap((group) => group.kinds);
  return {
    on: kinds.filter((kind) => kind.on).map((kind) => kind.id),
    pop: kinds.filter((kind) => kind.on && kind.pop).map((kind) => kind.id),
  };
}

export function flipped(view: NoticesView, id: string, field: 'on' | 'pop'): NoticesBody {
  const body = bodyOf(view);
  const list = new Set(body[field]);
  if (list.has(id)) {
    list.delete(id);
  } else {
    list.add(id);
  }
  const on = field === 'on' ? [...list] : body.on;
  const pop = (field === 'pop' ? [...list] : body.pop).filter((kind) => on.includes(kind));
  return { on, pop };
}

export function groupCount(group: NoticeGroup): string {
  return `включено ${group.kinds.filter((kind) => kind.on).length} из ${group.kinds.length}`;
}

export function openFirst(view: NoticesView): string[] {
  const chosen = view.groups.filter((group) => group.kinds.some((kind) => kind.on)).map((group) => group.key);
  return chosen.length > 0 ? chosen : FOCUS.filter((key) => view.groups.some((group) => group.key === key));
}

export const FIRST = 5;

const NAMES = 3;

export function shownKinds(group: NoticeGroup, full: boolean): { shown: NoticeKind[]; rest: NoticeKind[] } {
  if (full) {
    return { shown: group.kinds, rest: [] };
  }
  const shown = group.kinds.filter((kind, index) => index < FIRST || kind.on);
  return { shown, rest: group.kinds.filter((kind) => !shown.includes(kind)) };
}

export function moreText(rest: NoticeKind[]): string {
  const names = rest.slice(0, NAMES).map((kind) => kind.title.charAt(0).toLowerCase() + kind.title.slice(1));
  return `Ещё ${rest.length}: ${names.join(', ')}${rest.length > NAMES ? ' и другие' : ''}`;
}
