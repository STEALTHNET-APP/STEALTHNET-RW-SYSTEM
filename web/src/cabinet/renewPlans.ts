import { t } from '../lib/i18n';
import { flatPlans, offerById, type OfferLike, type TermsLike } from '../lib/offers';
import type { SubscriptionView } from './model';
import { answerTargets } from './buyAsk';
import { fullCategory, payTargets, type CategoryRoom, type PayTarget } from './subs';

export type RenewalPlans = { subscriptions: Record<string, number[]>; fresh: number[] };

type Hidden = { renews?: number[] };
type Offer = OfferLike & Hidden & { category: CategoryRoom };
type Named = Hidden & { tariff: { id: number; name: string } };

function holds(offer: Hidden, target: PayTarget | null): boolean {
  return typeof target === 'number' && offer.renews?.includes(target) === true;
}

export function openFor<T extends Hidden>(offers: T[], target: PayTarget | null): T[] {
  return offers.some((offer) => offer.renews) ? offers.filter((offer) => !offer.renews || holds(offer, target)) : offers;
}

export function hiddenNote(offers: Named[], target: PayTarget | null, picked: Named | null, leaves: string | undefined): { own: boolean; text: string } | null {
  if (!picked) {
    return null;
  }
  if (holds(picked, target)) {
    return { own: true, text: t('Тариф снят с продажи, но для вас продление открыто, пока вы не перейдёте на другой.') };
  }
  const name = offers.find((offer) => holds(offer, target))?.tariff.name ?? leaves;
  return name ? { own: false, text: t('Тариф «{name}» снят с продажи: если перейти с него, вернуться не получится.', { name }) } : null;
}

export function freshPlans<T extends OfferLike & Hidden>(offers: T[], rule: RenewalPlans | null): T[] {
  const open = openFor(offers, 'new');
  return rule ? open.filter((offer) => rule.fresh.includes(offer.tariff.id)) : open;
}

export function plansFor<T extends Offer>(all: T[], rule: RenewalPlans | null, target: PayTarget | null, list: SubscriptionView[]): T[] {
  const offers = openFor(all, target);
  if (!rule || target === null) {
    return offers;
  }
  const own = target === 'new' ? rule.fresh : rule.subscriptions[String(target)];
  const kept = offers.filter((offer) => {
    if (own) {
      return own.includes(offer.tariff.id);
    }
    const full = fullCategory(list, true, offer.category);
    return !full || full.some((view) => view.subscription.id === target);
  });
  return kept.length > 0 ? kept : offers;
}

export function sellableTargets(targets: PayTarget[], offers: (OfferLike & Hidden)[]): PayTarget[] {
  const held = targets.filter((target) => target !== 'new');
  return held.length > 0 && offers.length > 0 && openFor(offers, 'new').length === 0 ? held : targets;
}

export function ruledTargets(list: SubscriptionView[], offers: OfferLike[], rule: RenewalPlans, each: boolean, answer: PayTarget | null): PayTarget[] {
  if (answer !== null) {
    return answerTargets(list, null, each, answer);
  }
  const targets = payTargets(list, true, null, each);
  const held = targets.filter((target) => target !== 'new');
  return held.length > 0 && freshPlans(offers, rule).length === 0 ? held : targets;
}

export function linkedTarget(list: SubscriptionView[], offers: Offer[], rule: RenewalPlans | null, targets: PayTarget[], target: PayTarget, tariffId: number | null): PayTarget {
  const fits = (item: PayTarget) => offerById(plansFor(offers, rule, item, list), tariffId) !== null;
  if (!offerById(offers, tariffId) || fits(target)) {
    return target;
  }
  return targets.includes('new') && fits('new') ? 'new' : (targets.find(fits) ?? target);
}

export function ruledFlat<T extends OfferLike & TermsLike>(plain: T[], offers: T[], currency: string): T[] | null {
  return flatPlans(plain, currency)?.map((offer) => offerById(offers, offer.tariff.id) ?? offer) ?? null;
}
