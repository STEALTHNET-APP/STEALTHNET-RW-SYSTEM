import type { Subscription } from '../clients/types';
import type { AutoRenewPeriod } from './types';

const NBSP = '\u00a0';

export type AutoRenew = Subscription['autorenew'];
export type AutoRenewFact = { line: string; notes: string[] };

export function autoRenewFact(autorenew: AutoRenew, periods: AutoRenewPeriod[]): AutoRenewFact {
  const period = periods.find((p) => p.id === autorenew.period_id) ?? null;
  const state = autorenew.enabled ? 'включено' : 'выключено';
  const notes: string[] = [];
  if (period && !period.offered) {
    notes.push('этот срок снят с продажи, продлим ближайшим из продающихся');
  }
  if (autorenew.pinned && period) {
    notes.push('срок закреплён: покупка другого срока его не меняет');
  }
  return { line: period ? `${state}, ${period.title.replaceAll(' ', NBSP)}` : state, notes };
}

export function autoRenewChoices(autorenew: AutoRenew, periods: AutoRenewPeriod[]): AutoRenewPeriod[] {
  return periods.filter((p) => p.offered || p.id === autorenew.period_id);
}

export function autoRenewChange(before: AutoRenew, enabled: boolean, periodId: number | null, pinned: boolean) {
  const same = enabled === before.enabled && periodId === before.period_id && pinned === (before.pinned ?? false);
  return same ? null : { enabled, period_id: periodId, pinned: periodId === null ? false : pinned };
}
