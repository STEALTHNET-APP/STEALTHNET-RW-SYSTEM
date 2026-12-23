export type PayKind = 'card' | 'transfer' | 'crypto' | 'wallet' | 'phone' | 'all' | 'star' | 'balance' | 'bill';

export type PayRef = { provider: string; method?: string | null; kind?: string };

const METHODS: Record<string, PayKind> = {
  page: 'all',
  sbp: 'transfer',
  card: 'card',
  bank_card: 'card',
  intl_card: 'card',
  card_by: 'card',
  sber_loan: 'card',
  crypto: 'crypto',
  btc: 'crypto',
  ton: 'crypto',
  ltc: 'crypto',
  sberpay: 'phone',
  sberbank: 'phone',
  tpay: 'phone',
  tinkoff_bank: 'phone',
  applepay: 'phone',
  googlepay: 'phone',
  yoo_money: 'wallet',
  yoomoney: 'wallet',
  wallet: 'wallet',
  paypal: 'wallet',
  erip: 'bill',
};

const PROVIDERS: Record<string, PayKind> = {
  cryptopay: 'crypto',
  gram: 'crypto',
  nano: 'crypto',
  heleket: 'crypto',
  cryptomus: 'crypto',
  hotpay: 'crypto',
  tribute: 'wallet',
  platega: 'transfer',
  rollypay: 'transfer',
  payhot: 'transfer',
  kassa_ai: 'transfer',
  freekassa: 'transfer',
  onepayment: 'transfer',
  anore: 'transfer',
  stars: 'star',
  balance: 'balance',
};

export function payKind(m: PayRef, currency?: string): PayKind {
  if (m.kind === 'balance') {
    return 'balance';
  }
  if (m.kind === 'stars') {
    return 'star';
  }
  const crypto = PROVIDERS[m.provider] === 'crypto';
  if (m.method) {
    if (crypto || m.method.startsWith('usdt')) {
      return 'crypto';
    }
    if (m.method === 'subscription') {
      return m.provider === 'platega' ? 'transfer' : 'card';
    }
    return METHODS[m.method] ?? 'card';
  }
  if (currency && currency !== 'RUB') {
    if (m.provider === 'cispay') {
      return 'crypto';
    }
    return PROVIDERS[m.provider] === 'transfer' ? 'card' : (PROVIDERS[m.provider] ?? 'card');
  }
  return PROVIDERS[m.provider] ?? 'card';
}
