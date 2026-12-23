import { dateLong } from '../lib/format';
import { t } from '../lib/i18n';
import { readStored, writeStored } from '../lib/theme';
import type { Site } from '../lib/types';
import { planName, type SubscriptionView, type Tone } from './model';
import { archived, betterStart, byTimeLeft, listed, numbered, numberOf } from './subOrder';

export { useShowPressed } from '../lib/scrollRow';
export { archived } from './subOrder';

export const NEWEST = 'newest';

export type Remembered = number | typeof NEWEST;

export type PayTarget = number | 'new';

export function liveSubs(list: SubscriptionView[]): SubscriptionView[] {
  return byTimeLeft(list.filter((v) => !v.subscription.ended_at));
}

export function pendingTrial(view: SubscriptionView | null | undefined): boolean {
  return view?.status === 'no_subscription' && view.subscription.kind === 'trial';
}

export function runningTrials(list: SubscriptionView[]): SubscriptionView[] {
  return list.filter((v) => v.subscription.kind === 'trial' && !['no_subscription', 'expired', 'blocked'].includes(v.status));
}

export function freshTrial(list: SubscriptionView[], known: number[] = []): SubscriptionView | null {
  return runningTrials(list).find((v) => !known.includes(v.subscription.id)) ?? null;
}

export function listStamp(list: SubscriptionView[]): string {
  return list.map((v) => `${v.subscription.id}:${v.status}`).join(' ');
}

export function ownName(view: SubscriptionView | null | undefined): string | null {
  return view?.subscription.client_name?.trim() || null;
}

export function subName(view: SubscriptionView, list: SubscriptionView[], site: Site): string {
  const own = ownName(view);
  if (own) {
    return numbered(own, view.subscription.id, list.filter((v) => ownName(v) === own));
  }
  if (site.appearance.subscription_names === 'number' && list.length > 1) {
    return t('Подписка №{n}', { n: numberOf(view.subscription.id, list) });
  }
  return numbered(planName(view), view.subscription.id, list);
}

export function subLabel(view: SubscriptionView, list: SubscriptionView[], site: Site): string {
  return site.appearance.subscription_names === 'bot' && !ownName(view) ? listed(planName(view), view.subscription.id, list) : subName(view, list, site);
}

export function subUntil(iso: string, site: Site): string {
  return dateLong(iso, site.appearance.subscription_names === 'bot');
}

export function subState(view: SubscriptionView, blocked: boolean, site: Site): { text: string; tone: Tone } {
  const term = subTerm(view, blocked, site);
  return ownName(view) ? { ...term, text: `${planName(view)} · ${term.text}` } : term;
}

export function subTerm(view: SubscriptionView, blocked: boolean, site: Site): { text: string; tone: Tone } {
  const expire = view.subscription.mirror.expire_at;
  const date = expire ? subUntil(expire, site) : '';
  if (blocked || view.status === 'blocked') {
    return { text: t('Заблокирована'), tone: 'bad' };
  }
  if (view.status === 'expired') {
    return { text: date ? t('Истекла {date}', { date }) : t('Истекла'), tone: 'muted' };
  }
  if (view.status === 'limited') {
    return { text: t('Трафик закончился'), tone: 'warn' };
  }
  if (view.status === 'expiring') {
    return { text: date ? t('Закончится {date}', { date }) : t('Скоро закончится'), tone: 'warn' };
  }
  return { text: date ? t('Активна до {date}', { date }) : t('Активна'), tone: 'ink2' };
}

export function readRemembered(key: string): Remembered | null {
  const raw = readStored(key);
  if (raw === NEWEST) {
    return NEWEST;
  }
  const id = Number(raw);
  return Number.isInteger(id) && id > 0 ? id : null;
}

export function remember(key: string, value: Remembered): void {
  writeStored(key, String(value));
}

const started = new Set<string>();

export function takeBetterStart(key: string, list: SubscriptionView[]): number | null {
  if (started.has(key) || list.length === 0) {
    return null;
  }
  started.add(key);
  const better = betterStart(list, readRemembered(key));
  if (better !== null) {
    remember(key, better);
  }
  return better;
}

export function pickSub(list: SubscriptionView[], wanted: Remembered | null): SubscriptionView | null {
  if (wanted === NEWEST) {
    return list.reduce<SubscriptionView | null>((best, v) => (!best || v.subscription.id > best.subscription.id ? v : best), null);
  }
  return list.find((v) => v.subscription.id === wanted) ?? list[0] ?? null;
}

export type CategoryRoom = { id: number; name: string; subscription_limit?: number | null };

export function fullCategory(list: SubscriptionView[], multi: boolean, category: CategoryRoom | null | undefined): SubscriptionView[] | null {
  const limit = category?.subscription_limit ?? null;
  if (!multi || !category || !limit) {
    return null;
  }
  const held = liveSubs(list).filter((v) => v.tariff?.category_id === category.id);
  return held.length >= limit ? held : null;
}

export function payTargets(list: SubscriptionView[], multi: boolean, full: SubscriptionView[] | null = null, each = false): PayTarget[] {
  if (full && full.length > 0) {
    return full.map((v) => v.subscription.id);
  }
  if (multi && each && list.filter((v) => v.subscription.kind === 'trial').length > 1) {
    return list.map((v) => v.subscription.id);
  }
  const hideArchive = multi || list.some((v) => !archived(v));
  const renewable = list.filter((v) => !(hideArchive && archived(v)) && !(multi && v.subscription.kind === 'trial')).map((v) => v.subscription.id);
  return multi || renewable.length === 0 ? [...renewable, 'new'] : renewable;
}

export function withAsked(targets: PayTarget[], list: SubscriptionView[], asked: PayTarget | null): PayTarget[] {
  const held = list.find((v) => v.subscription.id === asked);
  return held && archived(held) && held.subscription.kind !== 'trial' && !targets.includes(held.subscription.id) ? [held.subscription.id, ...targets] : targets;
}

export function fullNote(full: SubscriptionView[] | null, category: CategoryRoom | null | undefined): string | null {
  if (!full || full.length === 0 || !category) {
    return null;
  }
  return full.length === 1
    ? t('В категории «{category}» у вас уже есть подписка, поэтому оплата продлит её.', { category: category.name })
    : t('В категории «{category}» новую подписку не оформить. Выберите, какую продлить.', { category: category.name });
}

export function resolveTarget(targets: PayTarget[], list: SubscriptionView[], multi: boolean, want: PayTarget | null): PayTarget {
  if (want !== null && targets.includes(want)) {
    return want;
  }
  if (multi && typeof want === 'number' && list.some((v) => v.subscription.id === want && v.subscription.kind === 'trial')) {
    return 'new';
  }
  const trials = want === 'new' ? list.filter((v) => v.subscription.kind === 'trial' && targets.includes(v.subscription.id)) : [];
  return trials.at(-1)?.subscription.id ?? targets[0] ?? 'new';
}

export function targetView(list: SubscriptionView[], target: PayTarget | null, multi: boolean): SubscriptionView | null {
  if (typeof target === 'number') {
    return list.find((v) => v.subscription.id === target) ?? null;
  }
  return multi ? (list.find((v) => v.subscription.kind === 'trial') ?? null) : null;
}

export function targetTitle(view: SubscriptionView | null, list: SubscriptionView[], multi: boolean, site: Site): string {
  if (!view) {
    return t('Оформить новую подписку');
  }
  const name = subName(view, list, site);
  return multi && view.subscription.kind === 'trial' ? t('Вместо пробного «{name}»', { name: name.replace(/ · (\d+)$/, '\u00a0·\u00a0$1') }) : t('Продлить «{name}»', { name });
}

export function newTargetNote(list: SubscriptionView[], multi: boolean): string | null {
  return multi && list.some((v) => v.subscription.kind === 'trial') ? t('Вместо пробного периода') : null;
}
