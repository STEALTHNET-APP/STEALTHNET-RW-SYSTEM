import { money } from '../lib/format';
import { stars, type CheckoutMethod, type Quote } from '../cabinet/model';

type Kind = CheckoutMethod['kind'] | null | undefined;

export function inStars(paying: boolean, kind: Kind): boolean {
  return paying && kind === 'stars';
}

export function planTotal(paying: boolean, kind: Kind, quote: Quote['quote'] | null, format = money): string {
  if (!quote) {
    return '';
  }
  return inStars(paying, kind) && quote.stars ? stars(quote.stars.total) : format(quote.total);
}
