import { archived } from '../cabinet/subOrder';
import type { SubscriptionView } from '../cabinet/model';

export const NAME_MAX = 30;

export type Act = 'rename' | 'archive' | 'restore' | 'delete';

export type Item = { act: Act; off: null | 'active' | 'support' };

export function nameLength(raw: string): number {
  return [...raw.trim().replace(/\s+/g, ' ')].length;
}

export function menuItems(view: SubscriptionView, mayDelete: boolean, inGrace: boolean): Item[] {
  const over = view.status === 'expired' && !inGrace;
  const items: Item[] = [
    { act: 'rename', off: null },
    archived(view) ? { act: 'restore', off: null } : { act: 'archive', off: over ? null : 'active' },
  ];
  if (mayDelete) {
    items.push({ act: 'delete', off: view.status === 'blocked' ? 'support' : null });
  }
  return items;
}

export function managed(view: SubscriptionView | null | undefined, clientBlocked: boolean): boolean {
  return !!view && !clientBlocked && view.status !== 'no_subscription' && !view.subscription.ended_at;
}

export function archiveOf(list: SubscriptionView[]): SubscriptionView[] {
  return list.filter(archived);
}

export type Changed = 'renamed' | 'archived' | 'restored' | 'deleted' | 'stale';

export function nextAfter(kind: Changed, list: SubscriptionView[], id: number, chosen: number | null): number | null {
  if (kind === 'restored') {
    return id;
  }
  if (kind === 'renamed' || id !== chosen) {
    return null;
  }
  const rest = list.filter((v) => v.subscription.id !== id);
  const live = rest.find((v) => !archived(v));
  return (live ?? (kind === 'archived' ? undefined : rest[0]))?.subscription.id ?? null;
}

export function losesTerm(view: SubscriptionView, inGrace: boolean): boolean {
  return view.status !== 'expired' && !inGrace && view.subscription.mirror.expire_at !== null;
}
