export type NodeBillingNow = { uuid: string; provider_uuid: string; next_billing_at: string };

export type NodeBillingEdit = { uuid: string | null; provider_uuid: string | null; next_billing_at: string | null };

const pad = (n: number) => String(n).padStart(2, '0');

export function billingDate(text: string): string | null {
  const m = /^(\d{2})\.(\d{2})\.(\d{4})$/.exec(text.trim());
  if (!m) {
    return null;
  }
  const day = Number(m[1]);
  const month = Number(m[2]) - 1;
  const year = Number(m[3]);
  const date = new Date(year, month, day, 12);
  if (date.getFullYear() !== year || date.getMonth() !== month || date.getDate() !== day) {
    return null;
  }
  return date.toISOString();
}

export function billingDateText(iso: string): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? '' : `${pad(date.getDate())}.${pad(date.getMonth() + 1)}.${date.getFullYear()}`;
}

export function billingStart(now: NodeBillingNow | null, nodeProvider: string | null): { provider: string; date: string } {
  return { provider: now?.provider_uuid ?? nodeProvider ?? '', date: now ? billingDateText(now.next_billing_at) : '' };
}

export function billingBad(text: string, start: string): boolean {
  const value = text.trim();
  return value !== '' && value !== start && billingDate(value) === null;
}

export function billingEdit(now: NodeBillingNow | null, nodeProvider: string | null, provider: string, text: string): NodeBillingEdit | null {
  const start = billingStart(now, nodeProvider);
  const value = text.trim();
  if (provider === start.provider && value === start.date) {
    return null;
  }
  const uuid = now?.uuid ?? null;
  if (!provider) {
    return { uuid, provider_uuid: null, next_billing_at: null };
  }
  const next = value === '' ? null : now && value === start.date ? now.next_billing_at : billingDate(value);
  return { uuid, provider_uuid: provider, next_billing_at: next };
}
