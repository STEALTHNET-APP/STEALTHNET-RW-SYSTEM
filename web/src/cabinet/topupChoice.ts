import type { Currency } from '../lib/types';

const KEY = 'sn.topup.amount';

type Store = Pick<Storage, 'getItem' | 'setItem'>;

function local(): Store | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

export function rememberAmount(minor: number, currency: Currency, store: Store | null = local()): void {
  try {
    store?.setItem(KEY, `${currency}:${minor}`);
  } catch {
    return;
  }
}

export function startAmount(amounts: { minor: number }[], currency: Currency, store: Store | null = local()): number | null {
  let saved: string | null = null;
  try {
    saved = store?.getItem(KEY) ?? null;
  } catch {
    saved = null;
  }
  const last = amounts.find((amount) => `${currency}:${amount.minor}` === saved);
  return (last ?? amounts[0])?.minor ?? null;
}
