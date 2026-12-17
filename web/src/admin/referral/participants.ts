import type { Referrer, Summary, Withdrawal } from './model';

export function recipientText(w: Withdrawal, s: Summary | null): { text: string; known: boolean } | null {
  const given = [w.bank?.trim(), w.recipient?.trim()].filter(Boolean).join(', ');
  if (given) {
    return { text: given, known: true };
  }
  const asked = s?.payout_methods?.some((m) => m.id === w.method && m.recipient);
  return asked ? { text: 'Банк и имя не указаны', known: false } : null;
}

export function putReferrer(list: Referrer[], id: number, percent: number | null, referrer: Referrer | null): Referrer[] {
  if (list.some((x) => x.client_id === id)) {
    return list.map((x) => (x.client_id === id ? { ...x, ...referrer, personal_percent: percent } : x));
  }
  return referrer ? [referrer, ...list] : list;
}

export function joinReferrers(list: Referrer[], page: Referrer[]): Referrer[] {
  const seen = new Set(list.map((x) => x.client_id));
  return [...list, ...page.filter((x) => !seen.has(x.client_id))];
}
