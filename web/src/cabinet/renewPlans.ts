import { flatPlans, offerById, type OfferLike, type TermsLike } from '../lib/offers';
import type { SubscriptionView } from './model';
import { answerTargets } from './buyAsk';
import { fullCategory, payTargets, type CategoryRoom, type PayTarget } from './subs';

export type RenewalPlans = { subscriptions: Record<string, number[]>; fresh: number[] };

type Offer = OfferLike & { category: CategoryRoom };

export function freshPlans<T extends OfferLike>(offers: T[], rule: RenewalPlans | null): T[] {
  return rule ? offers.filter((offer) => rule.fresh.includes(offer.tariff.id)) : offers;
}

export function plansFor<T extends Offer>(offers: T[], rule: RenewalPlans | null, target: PayTarget | null, list: SubscriptionView[]): T[] {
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

export function ruledTargets(list: SubscriptionView[], offers: OfferLike[], rule: RenewalPlans, each: boolean, answer: PayTarget | null): PayTarget[] {
  if (answer !== null) {
    return answerTargets(list, null, each, answer);
  }
  const targets = payTargets(list, true, null, each);
  const held = targets.filter((target) => target !== 'new');
  return held.length > 0 && freshPlans(offers, rule).length === 0 ? held : targets;
}

export function linkedTarget(list: SubscriptionView[], offers: Offer[], rule: RenewalPlans, targets: PayTarget[], target: PayTarget, tariffId: number | null): PayTarget {
  const fits = (item: PayTarget) => offerById(plansFor(offers, rule, item, list), tariffId) !== null;
  if (!offerById(offers, tariffId) || fits(target)) {
    return target;
  }
  return targets.includes('new') && fits('new') ? 'new' : (targets.find(fits) ?? target);
}

export function ruledFlat<T extends OfferLike & TermsLike>(plain: T[], offers: T[], currency: string): T[] | null {
  return flatPlans(plain, currency)?.map((offer) => offerById(offers, offer.tariff.id) ?? offer) ?? null;
}
