import type { SubscriptionView } from '../cabinet/model';
import { pendingTrial } from '../cabinet/subs';

export function afterTrial(after: 'connect' | undefined, subs: SubscriptionView[], waiting: boolean): '/app' | '/app/connect' | null {
  if (subs.length === 0) {
    return null;
  }
  if (after !== 'connect') {
    return '/app';
  }
  if (subs.some((view) => !pendingTrial(view))) {
    return '/app/connect';
  }
  return waiting ? null : '/app';
}
