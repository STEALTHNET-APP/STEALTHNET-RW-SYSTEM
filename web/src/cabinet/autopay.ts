import type { CheckoutMethod } from './model';

type Choice = Pick<CheckoutMethod, 'provider' | 'method' | 'renewal'>;

export const AUTOPAY_METHOD = 'subscription';

export function autopayKey(chosen: Choice | null | undefined): string | null {
  const offer = chosen?.renewal;
  return chosen && offer ? `${chosen.provider}:${chosen.method ?? ''}:${offer.amount.minor}:${offer.amount.currency}:${offer.every}` : null;
}

export function autopayOn(chosen: Choice | null | undefined, agreed: string | null): boolean {
  const key = autopayKey(chosen);
  return key !== null && key === agreed;
}

export function methodToPay(chosen: Choice, agreed: string | null): string | undefined {
  return autopayOn(chosen, agreed) ? AUTOPAY_METHOD : (chosen.method ?? undefined);
}
