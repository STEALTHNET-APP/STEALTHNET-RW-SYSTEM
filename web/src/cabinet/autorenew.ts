import type { Renewal } from '../admin/clients/types';
import { dateLong, money, type Money } from '../lib/format';
import { t } from '../lib/i18n';
import { graceOf, paidUntil } from './grace';
import type { Catalog, ClientMe, SubscriptionView } from './model';

const DAY = 86_400_000;

type Facts = {
  view: SubscriptionView | null;
  me: Pick<ClientMe, 'client' | 'balance' | 'balance_enabled' | 'autorenew_card'>;
  catalog: Pick<Catalog, 'tariffs'> | null;
  format?: typeof money;
  daysBefore?: number;
  short?: boolean;
  now?: number;
};

export type AutoRenew = { on: boolean; locked: boolean; text: string; renewal: Renewal | null };

export function renewalOf(view: SubscriptionView | null): Renewal | null {
  const renewal = view?.renewal ?? null;
  return renewal && (renewal.status === 'active' || renewal.status === 'cancelling') ? renewal : null;
}

export function renewalText(renewal: Renewal, format = money): string {
  if (renewal.status === 'cancelling') {
    return t('Отключаем автопродление в {provider}', { provider: renewal.title });
  }
  if (renewal.past_due_at && renewal.amount) {
    return t('{provider} не смогла списать {amount}. Если не спишет до конца срока, автопродление отключится', { provider: renewal.title, amount: format(renewal.amount) });
  }
  if (renewal.amount && renewal.next_charge_at) {
    return t('{provider} спишет {amount} около {date}', { provider: renewal.title, amount: format(renewal.amount), date: dateLong(renewal.next_charge_at, false) });
  }
  return t('Продлевает {provider}', { provider: renewal.title });
}

export function autoRenewOf({ format = money, view, me, catalog, daysBefore = 1, short = false, now = Date.now() }: Facts): AutoRenew {
  const renewal = renewalOf(view);
  const blocked = me.client.status === 'blocked';
  const on = renewal ? renewal.status === 'active' : (view?.subscription.autorenew.enabled ?? false);
  const locked = blocked || renewal?.status === 'cancelling';
  const said = (text: string): AutoRenew => ({ on, locked, text, renewal });
  if (!view) {
    return said('');
  }
  if (renewal) {
    return said(renewalText(renewal, format));
  }
  if (blocked) {
    return said(on ? t('На время блокировки не списываем') : t('Выключено'));
  }
  if (on && view.tariff_blocked) {
    return said(t('Не спишем: тариф вам недоступен'));
  }
  const lapsed = view.status === 'expired' || graceOf(view, now) !== null;
  if (!on) {
    return said(lapsed ? t('Выключено') : t('Выключено, напомним за 3 дня'));
  }
  const { tariff_id, period_days, autorenew, mirror } = view.subscription;
  const periods = catalog?.tariffs.find((item) => item.tariff.id === tariff_id)?.periods ?? [];
  const period = periods.find((p) => p.period_id === autorenew.period_id) ?? periods.find((p) => p.days === period_days) ?? null;
  const base = paidUntil(view, mirror.expire_at ?? null, now);
  const charge = base ? new Date(Date.parse(base) - daysBefore * DAY).toISOString() : null;
  const promotion = period?.promotion ?? null;
  const promoOver = promotion !== null && promotion.ends_at !== null && Math.max(now, charge ? Date.parse(charge) : 0) >= Date.parse(promotion.ends_at);
  const price: Money | null = view.next_charge ?? view.own_devices?.renewal ?? (period ? (promotion && promoOver ? promotion.full_price : period.price) : null);
  const balanceOff = me.balance_enabled === false;
  const canCharge = !balanceOff || me.autorenew_card === true || (price !== null && me.balance.minor >= price.minor);
  if (!canCharge) {
    return said(lapsed ? t('Продлите подписку вручную') : charge ? t('Напомним продлить {date}', { date: dateLong(charge, false) }) : t('Напомним продлить перед окончанием'));
  }
  if (lapsed) {
    if (balanceOff) {
      return said(price ? t('Спишем {amount} при следующей попытке', { amount: format(price) }) : t('Спишем при следующей попытке'));
    }
    return said(price ? t('Спишем {amount}, когда хватит баланса', { amount: format(price) }) : t('Спишем, когда хватит баланса'));
  }
  if (price && charge) {
    const words = { amount: format(price), date: dateLong(charge, false) };
    return said(short ? t('Спишем {amount} {date}', words) : t('{date} спишем {amount}', words));
  }
  return said(balanceOff ? t('Спишем перед окончанием') : t('Спишем с баланса перед окончанием'));
}
