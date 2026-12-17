import { count, money, type Money } from '../../lib/format';
import type { Currency } from '../../lib/types';
import type { Subscription } from '../clients/types';
import type { TariffBrief } from './types';

export const PRICE_MAX = 10_000_000;

export function priceText(price: Money | null | undefined, currency: Currency): string {
  if (!price || price.currency !== currency) {
    return '';
  }
  return price.minor % 100 === 0 ? String(price.minor / 100) : (price.minor / 100).toFixed(2);
}

export function parsePrice(raw: string, currency: Currency): number | null | undefined {
  const clean = raw.replace(/\s/g, '').replace(',', '.');
  if (clean === '') {
    return null;
  }
  const valid = currency === 'RUB' ? /^\d+$/ : /^\d+(\.\d{0,2})?$/;
  if (!valid.test(clean) || Number(clean) > PRICE_MAX) {
    return undefined;
  }
  return Math.round(Number(clean) * 100);
}

export function tariffPrice(tariff: TariffBrief | null, currency: Currency): Money | null {
  const monthly = tariff?.devices.extra?.monthly;
  const minor = currency === 'RUB' ? monthly?.rub : monthly?.usd;
  return typeof minor === 'number' ? { minor, currency } : null;
}

export function mayPrice(subscription: Subscription, tariff: TariffBrief | null): boolean {
  return tariff !== null && subscription.kind !== 'trial';
}

export function ownPrice(subscription: Subscription, currency: Currency): Money | null {
  return subscription.device_price?.currency === currency ? subscription.device_price : null;
}

export type PriceFacts = {
  price: number | null | undefined;
  extra: number;
  tariff: TariffBrief | null;
  currency: Currency;
  options: boolean;
  stale: Money | null;
};

export function priceNotes({ price, extra, tariff, currency, options, stale }: PriceFacts): string[] {
  const common = tariffPrice(tariff, currency);
  const base = common ? `Пусто — цена тарифа, ${money(common)}. 0 — бесплатно.` : 'Пусто — тариф не продаёт доп. устройства, они остаются без доплаты. 0 — тоже бесплатно.';
  const notes = [base];
  if (stale) {
    notes.push(`Раньше цена была задана в другой валюте, ${money(stale)}, и сейчас не действует.`);
  }
  if (price === undefined) {
    notes.push(currency === 'RUB' ? 'Введите цену целыми рублями.' : 'Введите цену числом, например 1.50.');
    return notes;
  }
  if (price === null) {
    return notes;
  }
  const monthly: Money = { minor: price * extra, currency };
  if (extra === 0) {
    notes.push('Сейчас доп. устройств нет, цена понадобится, когда они появятся.');
  } else if (price === 0) {
    notes.push(`${count(extra, 'доп. устройство', 'доп. устройства', 'доп. устройств')} продлятся без доплаты.`);
  } else {
    notes.push(`За ${count(extra, 'доп. устройство', 'доп. устройства', 'доп. устройств')} к продлению прибавится ${money(monthly)} за месяц, скидки посчитаются отдельно.`);
  }
  if (typeof tariff?.devices.extra?.monthly_stars === 'number') {
    notes.push('Звёздами такие устройства не оплатить.');
  }
  notes.push('При смене тарифа своя цена сбросится.');
  if (!options) {
    notes.push('Модуль «Доп. опции» выключен, поэтому доплата за устройства сейчас не берётся.');
  }
  return notes;
}
