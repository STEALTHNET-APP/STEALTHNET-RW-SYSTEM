type Period = { period_id: number; months: number; days: number };

type Length = { days: number; months: number };

export const SHORT_PERIOD_DAYS = 28;

export type Term = { months: number } | { days: number };

export function termOf(period: Length): Term {
  return period.days >= SHORT_PERIOD_DAYS ? { months: period.months } : { days: period.days };
}

export function sameTerm(a: Term | null | undefined, b: Term | null | undefined): boolean {
  if (!a || !b) {
    return false;
  }
  return 'months' in a ? 'months' in b && a.months === b.months : 'days' in b && a.days === b.days;
}

export function featuredAt(periods: Length[], featured: Term | null | undefined): number {
  return featured ? periods.findIndex((period) => sameTerm(termOf(period), featured)) : -1;
}

export function defaultPeriod<P extends Length>(periods: P[], featured: Term | null | undefined): P | undefined {
  return periods[featuredAt(periods, featured)] ?? periods[0];
}

export function flatDefault<T extends { periods: Length[] }>(flat: T[], featured: Term | null | undefined): T | undefined {
  return flat.find((offer) => featuredAt(offer.periods, featured) === 0) ?? flat[0];
}

export type OfferLike = {
  category: { id: number; sort: number };
  tariff: { id: number; devices: { included: number; extra: { max: number } | null } };
  periods: Period[];
};

export type OwnTariff = {
  tariff_id: number | null;
  period_days: number | null;
  period_id?: number | null;
  extra_devices: number;
  device_limit?: number | null;
  trial?: boolean;
  included?: number | null;
  hwid_limit?: number | null;
};

export type OwnView = {
  subscription: {
    tariff_id: number | null;
    period_days: number | null;
    autorenew?: { period_id: number | null } | null;
    extra_devices: number;
    device_limit?: number | null;
    kind: string;
    mirror: { hwid_limit: number | null };
  };
  tariff: { devices: { included: number } } | null;
};

export type DeviceChoice = { free: number; sellable: number; suggested: number };

export type OfferPick = { tariffId: number; periodId: number | null; devices: number };

export type OfferLink = { tariffId?: number | null; periodId?: number | null };

export function offerCategories<T extends OfferLike>(offers: T[]): Array<T['category']> {
  const seen = new Map<number, T['category']>();
  for (const offer of offers) {
    if (!seen.has(offer.category.id)) {
      seen.set(offer.category.id, offer.category);
    }
  }
  return [...seen.values()].sort((a, b) => a.sort - b.sort);
}

export function categoryOffers<T extends OfferLike>(offers: T[], categoryId: number | null | undefined): T[] {
  return offers.filter((offer) => offer.category.id === categoryId);
}

export function flatOffers<T extends OfferLike>(offers: T[], terms: (offer: T) => string): T[] | null {
  const [first] = offers;
  if (!first || offers.length < 2 || offers.some((offer) => offer.periods.length !== 1)) {
    return null;
  }
  if (new Set(offers.map((offer) => offer.periods[0]?.days)).size !== offers.length) {
    return null;
  }
  const same = terms(first);
  if (offers.some((offer) => terms(offer) !== same)) {
    return null;
  }
  return offerCategories(offers).flatMap((category) => categoryOffers(offers, category.id));
}

export type TermsLike = {
  tariff: {
    devices: { included: number; extra: { max: number; monthly: { rub?: number; usd?: number }; monthly_stars: number | null; offer_new?: boolean } | null };
    traffic: { limit_bytes: number | null; reset: string };
    device_discounts?: Array<{ from: number; percent: number }>;
  };
};

export function planTerms(offer: TermsLike, currency: string): string {
  const { devices, traffic, device_discounts: discounts } = offer.tariff;
  const extra = devices.extra && devices.extra.max > 0 ? devices.extra : null;
  return JSON.stringify([
    devices.included,
    extra ? [extra.max, currency === 'RUB' ? (extra.monthly.rub ?? 0) : (extra.monthly.usd ?? 0), extra.monthly_stars, (discounts ?? []).map((d) => [d.from, d.percent])] : null,
    traffic.limit_bytes ? [traffic.limit_bytes, traffic.reset] : null,
  ]);
}

type NoteLike = { tariff: { description?: string | null } };

function ownNote(offer: NoteLike): string {
  return (offer.tariff.description ?? '').trim();
}

export function plansNote<T extends NoteLike>(flat: T[] | null, offer: T): string {
  const notes = (flat ?? [offer]).map(ownNote);
  return notes.every((note) => note === notes[0]) ? (notes[0] ?? '') : '';
}

export function termNote<T extends NoteLike>(flat: T[] | null, offer: T): string {
  return flat && !plansNote(flat, offer) ? ownNote(offer) : '';
}

export function flatPlans<T extends OfferLike & TermsLike>(offers: T[], currency: string): T[] | null {
  return flatOffers(offers, (offer) => planTerms(offer, currency));
}

export function forSale<T extends TermsLike>(offers: T[], currency: string, options: boolean): T[] {
  return offers.map((offer) => {
    const extra = offer.tariff.devices.extra;
    const price = extra ? (currency === 'RUB' ? extra.monthly.rub : extra.monthly.usd) : null;
    if (!extra || (options && extra.max > 0 && typeof price === 'number')) {
      return offer;
    }
    return { ...offer, tariff: { ...offer.tariff, devices: { ...offer.tariff.devices, extra: null } } };
  });
}

export type OwnDevicesView = {
  subscription: { tariff_id: number | null; kind?: string };
  tariff: { devices: TermsLike['tariff']['devices'] } | null;
  own_devices?: { applies: boolean } | null;
};

export function withOwnDevices<T extends OfferLike & TermsLike>(offers: T[], view: OwnDevicesView | null | undefined, options: boolean): T[] {
  const devices = view?.own_devices?.applies && options ? view.tariff?.devices : null;
  if (!view || !devices) {
    return offers;
  }
  return offers.map((offer) => (offer.tariff.id === view.subscription.tariff_id ? { ...offer, tariff: { ...offer.tariff, devices } } : offer));
}

export function offeredDevices<T extends OfferLike & TermsLike>(offers: T[], view: OwnDevicesView | null | undefined, options: boolean): T[] {
  const mine = withOwnDevices(offers, view, options);
  if (view && view.subscription.kind !== 'trial') {
    return mine;
  }
  return mine.map((offer) => (offer.tariff.devices.extra?.offer_new === false ? { ...offer, tariff: { ...offer.tariff, devices: { ...offer.tariff.devices, extra: null } } } : offer));
}

export function ownOf(view: OwnView | null | undefined): OwnTariff | null {
  if (!view) {
    return null;
  }
  const { subscription } = view;
  return {
    tariff_id: subscription.tariff_id,
    period_days: subscription.period_days,
    period_id: subscription.autorenew?.period_id ?? null,
    extra_devices: subscription.extra_devices,
    device_limit: subscription.device_limit ?? null,
    trial: subscription.kind === 'trial',
    included: view.tariff?.devices.included ?? null,
    hwid_limit: subscription.mirror.hwid_limit,
  };
}

type Held = { same: true; limit: number | null; extra: number } | { same: false; total: number };

function held(offer: OfferLike, own: OwnTariff | null): Held | null {
  if (!own || own.trial) {
    return null;
  }
  if (own.tariff_id === offer.tariff.id) {
    return { same: true, limit: own.device_limit ?? null, extra: own.extra_devices };
  }
  const total = own.device_limit ?? (typeof own.included === 'number' ? own.included + own.extra_devices : (own.hwid_limit ?? null));
  return total !== null && total > 0 ? { same: false, total } : null;
}

export function devicesNow(offer: OfferLike, own: OwnTariff | null): number | null {
  const now = held(offer, own);
  if (!now) {
    return null;
  }
  return now.same ? (now.limit ?? offer.tariff.devices.included + now.extra) : now.total;
}

export function deviceChoice(offer: OfferLike, own: OwnTariff | null): DeviceChoice {
  const included = offer.tariff.devices.included;
  const sellable = offer.tariff.devices.extra?.max ?? 0;
  const now = held(offer, own);
  if (!now) {
    return { free: included, sellable, suggested: 0 };
  }
  if (now.same) {
    const total = now.limit ?? included + now.extra;
    const suggested = Math.max(0, Math.min(now.extra, sellable, total - 1));
    return { free: total - suggested, sellable, suggested };
  }
  return { free: included, sellable, suggested: Math.max(0, Math.min(now.total - included, sellable)) };
}

export function offerById<T extends OfferLike>(offers: T[], tariffId: number | null | undefined): T | null {
  return offers.find((offer) => offer.tariff.id === tariffId) ?? null;
}

export function renewsCurrent(current: OfferLike | null, offer: OfferLike | null): boolean | null {
  return current && offer ? current.category.id === offer.category.id : null;
}

function standard(offer: OfferLike, featured: Term | null): Period | undefined {
  return defaultPeriod(offer.periods, featured);
}

function ownPeriod(offer: OfferLike, own: OwnTariff | null): Period | undefined {
  if (!own || own.tariff_id !== offer.tariff.id) {
    return undefined;
  }
  return offer.periods.find((p) => p.period_id === own.period_id && p.days === own.period_days) ?? offer.periods.find((p) => p.days === own.period_days);
}

function sameMonths(offer: OfferLike, months: number | null): Period | undefined {
  return months === null ? undefined : offer.periods.find((p) => p.months === months);
}

function made(offer: OfferLike, period: Period | undefined, own: OwnTariff | null): OfferPick {
  const choice = deviceChoice(offer, own);
  return { tariffId: offer.tariff.id, periodId: period?.period_id ?? null, devices: choice.free + choice.suggested };
}

export function pickedMonths(offers: OfferLike[], pick: OfferPick | null): number | null {
  const offer = offerById(offers, pick?.tariffId);
  return offer?.periods.find((p) => p.period_id === pick?.periodId)?.months ?? null;
}

export function firstPick<T extends OfferLike>(offers: T[], own: OwnTariff | null, link: OfferLink = {}, featured: Term | null = null): OfferPick | null {
  const offer = offerById(offers, link.tariffId) ?? offerById(offers, own?.tariff_id) ?? offers[0] ?? null;
  if (!offer) {
    return null;
  }
  const linked = offer.periods.find((p) => p.period_id === link.periodId);
  return made(offer, linked ?? ownPeriod(offer, own) ?? standard(offer, featured), own);
}

export function flatFirst<T extends OfferLike>(flat: T[], own: OwnTariff | null, link: OfferLink = {}, featured: Term | null = null): OfferPick | null {
  const offer = offerById(flat, link.tariffId) ?? offerById(flat, own?.tariff_id) ?? flatDefault(flat, featured);
  return offer ? made(offer, offer.periods[0], own) : null;
}

export function flatTerm<T extends OfferLike>(flat: T[], tariffId: number, current: OfferPick | null, own: OwnTariff | null = null): OfferPick | null {
  const offer = offerById(flat, tariffId);
  if (!offer) {
    return current;
  }
  const { free, sellable, suggested } = deviceChoice(offer, own);
  const devices = Math.min(Math.max(current?.devices ?? free + suggested, free), free + sellable);
  return { tariffId: offer.tariff.id, periodId: offer.periods[0]?.period_id ?? null, devices };
}

export function targetPick<T extends OfferLike>(offers: T[], own: OwnTariff | null, current: OfferPick | null, featured: Term | null = null): OfferPick | null {
  const offer = offerById(offers, own?.tariff_id);
  if (offer) {
    return made(offer, ownPeriod(offer, own) ?? sameMonths(offer, pickedMonths(offers, current)) ?? standard(offer, featured), own);
  }
  const kept = offerById(offers, current?.tariffId);
  if (!kept) {
    return firstPick(offers, own, {}, featured);
  }
  return made(kept, kept.periods.find((p) => p.period_id === current?.periodId) ?? standard(kept, featured), own);
}

function switchTo(offer: OfferLike, own: OwnTariff | null, months: number | null, featured: Term | null): OfferPick {
  return made(offer, sameMonths(offer, months) ?? ownPeriod(offer, own) ?? standard(offer, featured), own);
}

export function categoryPick<T extends OfferLike>(offers: T[], categoryId: number, own: OwnTariff | null, current: OfferPick | null, featured: Term | null = null): OfferPick | null {
  if (current && offerById(offers, current.tariffId)?.category.id === categoryId) {
    return current;
  }
  const inside = categoryOffers(offers, categoryId);
  const offer = inside.find((o) => o.tariff.id === own?.tariff_id) ?? inside[0];
  return offer ? switchTo(offer, own, pickedMonths(offers, current), featured) : current;
}

export function tariffPick<T extends OfferLike>(offers: T[], tariffId: number, own: OwnTariff | null, current: OfferPick | null, featured: Term | null = null): OfferPick | null {
  if (current?.tariffId === tariffId) {
    return current;
  }
  const offer = offerById(offers, tariffId);
  return offer ? switchTo(offer, own, pickedMonths(offers, current), featured) : current;
}
