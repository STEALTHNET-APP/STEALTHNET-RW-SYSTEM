import { count, dateLong, traffic, type Money } from '../lib/format';
import { api } from '../lib/api';
import { t } from '../lib/i18n';
import { ladderText, quotaMeter, type CheckoutMethod, type DeviceDiscount, type Quote, type ServerQuota, type TrafficReset } from './model';

export type Unavailable = { code: string; message: string };

export type Availability<T> = { offer: T | null; unavailable: Unavailable | null };

export type DevicesOffer = {
  subscription_id: number;
  included: number;
  extra_now: number;
  can_add: number;
  days: number;
  monthly: Money;
  monthly_stars: number | null;
  per_device: Money;
  per_device_stars: number | null;
  expire_at: string;
  discounts?: DeviceDiscount[];
};

export type TrafficPack = { gb: number; price: Money; stars: number | null };

export type TrafficOffer = {
  subscription_id: number;
  packs: TrafficPack[];
  limit_bytes: number | null;
  used_bytes: number | null;
  extra_bytes: number;
  leftover: 'burn' | 'carry';
  reset: TrafficReset;
  expire_at: string;
  window_ends_at: string | null;
  quotas?: ServerQuota[];
};

export type AddonsOffer = {
  subscription_id: number;
  devices: Availability<DevicesOffer>;
  traffic: Availability<TrafficOffer>;
  removal?: DevicesRemoval;
};

export type HeldLimit = { until: string; limit_later: number };

export type DevicesRemoval = { included: number; extra_now: number; limit_after: number; held?: HeldLimit };

export type DevicesLeft = { extra_now: number; limit: number; held?: HeldLimit };

export function removeDevice(subscriptionId: number, extraNow: number): Promise<DevicesLeft> {
  return api<DevicesLeft>('/api/client/m/options/devices/remove', { method: 'POST', body: { subscription_id: subscriptionId, extra_now: extraNow } });
}

export function removalText(removal: DevicesRemoval): string {
  const count = devicesText(removal.limit_after);
  return removal.held
    ? t('До {date} останется {count}: этот срок уже оплачен. Потом — {later}. Деньги не возвращаются. Следующее продление посчитаем без этого устройства, а чтобы вернуть его, понадобится новая оплата.', {
        date: dateLong(removal.held.until, true),
        count,
        later: devicesText(removal.held.limit_later),
      })
    : t('Лимит сразу станет {count}. Деньги за оставшиеся дни не возвращаются. Следующее продление посчитаем без этого устройства, а чтобы вернуть его, понадобится новая оплата.', { count });
}

export function addonLadder(discounts: DeviceDiscount[]): string {
  return `${ladderText(discounts) ?? ''}. ${t('Скидка считается по числу доп. устройств у подписки после покупки.')}`;
}

export type AddonKind = 'devices' | 'traffic';

export type AddonChoice = { kind: 'devices'; count: number } | { kind: 'traffic'; gb: number; quota?: boolean };

export type ItemQuote = { quote: Quote['quote']; methods: CheckoutMethod[]; promotion?: Quote['promotion']; others_only?: boolean };

export type PayResult = { type: 'redirect'; payment_id: string; pay_url: string } | { type: 'completed'; payment_id: string };

export function addonItem(subscriptionId: number, choice: AddonChoice) {
  return {
    module: 'options',
    kind: choice.kind,
    payload: choice.kind === 'devices' ? { subscription_id: subscriptionId, count: choice.count } : { subscription_id: subscriptionId, gb: choice.gb },
    subscription_id: subscriptionId,
  };
}

export function offerUrl(subscriptionId: number): string {
  return `/api/client/m/options/offer/${subscriptionId}`;
}

const PERIODIC: TrafficReset[] = ['day', 'week', 'month', 'month_rolling'];

export function leftoverText(offer: TrafficOffer): string {
  if (offer.quotas?.length && offer.quotas.every((quota) => quota.carry)) {
    return t('Докупленные гигабайты прибавятся к квоте. Что не израсходуете, перейдёт в следующий период и не сгорит при продлении.');
  }
  if (offer.quotas?.length) {
    return offer.quotas.length > 1 ? t('Докупленные гигабайты прибавятся к каждой из этих квот. Что не израсходуете, сгорит, когда квота обновится или вы продлите подписку.') : t('Докупленные гигабайты прибавятся к этой квоте. Что не израсходуете, сгорит, когда она обновится или вы продлите подписку.');
  }
  const periodic = PERIODIC.includes(offer.reset);
  if (offer.leftover === 'carry') {
    return periodic ? t('Неизрасходованный остаток перейдёт на следующий период после сброса трафика.') : t('Неизрасходованный остаток сохранится после продления.');
  }
  return periodic ? t('Что не израсходуете до сброса трафика, сгорит.') : t('Что не израсходуете до продления, сгорит.');
}

export function daysText(n: number): string {
  return count(n, 'день', 'дня', 'дней');
}

export function devicesText(n: number): string {
  return count(n, 'устройство', 'устройства', 'устройств');
}

export function firstKind(offer: AddonsOffer, asked: string | null): AddonKind {
  if (asked === 'traffic' && offer.traffic.offer) {
    return 'traffic';
  }
  if (asked === 'devices' && offer.devices.offer) {
    return 'devices';
  }
  return offer.devices.offer && offer.devices.offer.can_add > 0 ? 'devices' : offer.traffic.offer ? 'traffic' : 'devices';
}

export function spentText(offer: TrafficOffer): string {
  const quotas = offer.quotas ?? [];
  if (quotas.length) {
    return quotas
      .map(quotaMeter)
      .map((m) => t('{title}: {used} из {limit}, {tail}.', { title: m.title, used: m.used, limit: m.limit, tail: m.tail }))
      .join(' ');
  }
  return t('Израсходовано {used} из {limit}. Докупленный трафик расходуется после основного.', { used: traffic(offer.used_bytes ?? 0), limit: traffic(offer.limit_bytes ?? 0) });
}

export function doneText(choice: AddonChoice): string {
  if (choice.kind === 'traffic' && choice.quota) {
    return t('Готово, к квоте прибавлено {n} ГБ.', { n: choice.gb });
  }
  return choice.kind === 'devices' ? t('Готово, лимит устройств вырос на {n}.', { n: choice.count }) : t('Готово, лимит трафика вырос на {n} ГБ.', { n: choice.gb });
}
