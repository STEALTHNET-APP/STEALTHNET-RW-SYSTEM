import { offerById, type OfferLike } from '../lib/offers';
import type { ClientMe, SubscriptionView } from './model';
import { archived, fullCategory, type CategoryRoom, type PayTarget } from './subs';

export type BuyStep = { at: 'plain' } | { at: 'ask' } | { at: 'which' } | { at: 'plans'; answer: PayTarget };

export type BuyWay = 'ask' | 'renew' | 'new' | number;

type Asker = Pick<ClientMe, 'buy_ask' | 'multi_subscriptions'> & { client: Pick<ClientMe['client'], 'status'> };

type Roomed = { category: CategoryRoom };

const WAY = 'ask';
const SUB = 'sub';
const STEP = 'step';

export function mayAsk(me: Pick<Asker, 'buy_ask' | 'multi_subscriptions'>): boolean {
  return me.buy_ask === true && me.multi_subscriptions === true;
}

export function renewable(list: SubscriptionView[]): SubscriptionView[] {
  return list.filter((v) => v.subscription.kind !== 'trial' && !archived(v));
}

export function withRoom<T extends Roomed>(list: SubscriptionView[], offers: T[]): T[] {
  return offers.filter((offer) => fullCategory(list, true, offer.category) === null);
}

export function asksFirst(me: Asker, list: SubscriptionView[], offers: Roomed[]): boolean {
  return mayAsk(me) && me.client.status !== 'blocked' && renewable(list).length > 0 && withRoom(list, offers).length > 0;
}

export function buyStep(me: Asker, list: SubscriptionView[], offers: Roomed[], params: URLSearchParams, held: boolean): BuyStep {
  if (!asksFirst(me, list, offers)) {
    return { at: 'plain' };
  }
  const way = params.get(WAY);
  const sub = params.get(SUB);
  if (way === 'new') {
    return { at: 'plans', answer: 'new' };
  }
  if (way === 'renew') {
    const own = renewable(list);
    const named = list.find((v) => String(v.subscription.id) === sub);
    if (named && !own.includes(named)) {
      return { at: 'plain' };
    }
    const picked = named ?? (own.length === 1 ? own[0] : undefined);
    return picked ? { at: 'plans', answer: picked.subscription.id } : { at: 'which' };
  }
  if (held || sub === 'new' || list.some((v) => String(v.subscription.id) === sub)) {
    return { at: 'plain' };
  }
  return { at: 'ask' };
}

export function stepKey(step: BuyStep | null): string {
  if (!step) {
    return '';
  }
  return step.at === 'plans' ? `plans:${step.answer}` : step.at;
}

function written(params: URLSearchParams): string {
  const text = params.toString();
  return text ? `?${text}` : '';
}

export function waySearch(search: string, way: BuyWay): string {
  const params = new URLSearchParams(search);
  for (const key of [WAY, SUB, STEP]) {
    params.delete(key);
  }
  if (typeof way === 'number') {
    params.set(WAY, 'renew');
    params.set(SUB, String(way));
  } else if (way !== 'ask') {
    params.set(WAY, way);
  }
  return written(params);
}

export function earlierSearch(search: string, several = true): string | null {
  const params = new URLSearchParams(search);
  if (!params.has(WAY)) {
    return null;
  }
  return waySearch(search, several && params.get(WAY) === 'renew' && params.has(SUB) ? 'renew' : 'ask');
}

export function payingSearch(search: string, step: string | null): string {
  const from = new URLSearchParams(search);
  const params = new URLSearchParams();
  for (const key of [WAY, SUB]) {
    const value = from.get(key);
    if (value !== null) {
      params.set(key, value);
    }
  }
  if (step) {
    params.set(STEP, step);
  }
  return written(params);
}

export function askedSub(search: string): PayTarget | null {
  const sub = new URLSearchParams(search).get(SUB);
  if (sub === 'new') {
    return 'new';
  }
  const id = Number(sub);
  return Number.isInteger(id) && id > 0 ? id : null;
}

export function askedState(state: unknown): Record<string, unknown> {
  return { ...(typeof state === 'object' ? state : null), asked: true };
}

export function cameFromAsk(state: unknown): boolean {
  return typeof state === 'object' && state !== null && (state as { asked?: unknown }).asked === true;
}

export function renewPath(path: string, me: Pick<Asker, 'buy_ask' | 'multi_subscriptions'>, view: SubscriptionView | null | undefined): string {
  return view && mayAsk(me) ? `${path}?${SUB}=${view.subscription.id}` : path;
}

export function answerTargets(list: SubscriptionView[], full: SubscriptionView[] | null, each: boolean, answer: PayTarget): PayTarget[] {
  if (full && full.length > 0) {
    const held = full.map((v) => v.subscription.id);
    return answer !== 'new' && held.includes(answer) ? [answer] : held;
  }
  const trials = answer === 'new' && each ? list.filter((v) => v.subscription.kind === 'trial') : [];
  return trials.length > 1 ? trials.map((v) => v.subscription.id) : [answer];
}

export function startOffers<T extends OfferLike & Roomed>(list: SubscriptionView[], offers: T[], answer: PayTarget | null, tariffId: number | null): T[] {
  if (answer === null || offerById(offers, tariffId)) {
    return offers;
  }
  const home = list.find((v) => v.subscription.id === answer)?.tariff?.category_id;
  const near = offers.filter((offer) => offer.category.id === home);
  if (near.length > 0) {
    return near;
  }
  const free = withRoom(list, offers);
  return free.length > 0 ? free : offers;
}

export function renewListPath(path: string, me: Pick<Asker, 'buy_ask' | 'multi_subscriptions'>): string {
  return mayAsk(me) ? `${path}?${WAY}=renew` : path;
}
