import { money, moneyExact, type Money } from '../lib/format';
import { t } from '../lib/i18n';
import type { Site } from '../lib/types';
import { stars, type CheckoutMethod } from './model';

type Display = Pick<Site, 'appearance' | 'currency'>;

function enabled(site: Display): boolean {
  return site.currency === 'RUB' && site.appearance.show_kopecks === true;
}

function withKopecks(value: Money | null | undefined, compact = false): string {
  return value?.currency === 'RUB' ? moneyExact(value) : money(value, compact);
}

export function clientMoney(site: Display): typeof money {
  return enabled(site) ? withKopecks : money;
}

export function balanceShortfall(site: Display, reason: { balance: Money; missing: Money }, fallback = reason.balance): string {
  if (enabled(site) && reason.balance.currency === 'RUB') {
    return t('На балансе {balance}. Не\u00a0хватает\u00a0{missing}', { balance: moneyExact(reason.balance), missing: moneyExact(reason.missing) });
  }
  return t('Не хватает: на балансе {amount}', { amount: money(fallback) });
}

function methodStars(method: CheckoutMethod): number | null {
  const amount = method.amount;
  return typeof amount === 'number' ? amount : amount?.stars ?? null;
}

export function paymentHint(site: Display, method: CheckoutMethod, balance: Money, starsTotal = methodStars(method)): string {
  if (method.unavailable?.type === 'insufficient_balance') {
    return balanceShortfall(site, method.unavailable);
  }
  if (method.unavailable?.type === 'no_stars_price') {
    return t('У этого срока нет цены в звёздах');
  }
  if (method.kind === 'balance') {
    const format = clientMoney(site);
    return t('На балансе {amount}', { amount: format(balance) });
  }
  return method.kind === 'stars' && starsTotal !== null ? t('{stars}, оплата в Telegram', { stars: stars(starsTotal) }) : method.hint;
}
