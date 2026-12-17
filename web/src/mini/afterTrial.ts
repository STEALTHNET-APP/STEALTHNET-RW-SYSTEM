import type { SubscriptionView } from '../cabinet/model';
import { freshTrial, pendingTrial } from '../cabinet/subs';

export function afterTrial(after: 'connect' | undefined, subs: SubscriptionView[], waiting: boolean, each = false, known: number[] = []): '/app' | '/app/connect' | null {
  if (subs.length === 0) {
    return null;
  }
  if (each) {
    if (freshTrial(subs, known)) {
      return after === 'connect' ? '/app/connect' : '/app';
    }
    return waiting ? null : '/app';
  }
  if (after !== 'connect') {
    return '/app';
  }
  if (subs.some((view) => !pendingTrial(view))) {
    return '/app/connect';
  }
  return waiting ? null : '/app';
}
