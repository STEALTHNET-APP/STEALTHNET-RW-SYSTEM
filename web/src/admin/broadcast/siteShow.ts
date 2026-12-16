import { at, clients, count, localInput, type Channel, type Reach, type RuleSite, type SiteShow, type SiteView } from './model';

const DAY = 86_400_000;

export type SiteDraft = { shown: boolean; card: boolean; limited: boolean; until: string };

function weekAhead(now: Date): string {
  const date = new Date(now.getTime() + 7 * DAY);
  date.setHours(23, 59, 0, 0);
  return localInput(date);
}

export function siteFrom(saved: SiteShow | null | undefined, now = new Date()): SiteDraft {
  const until = saved?.until ?? null;
  return {
    shown: saved?.shown ?? true,
    card: saved?.card ?? false,
    limited: until !== null,
    until: until === null ? weekAhead(now) : localInput(new Date(until)),
  };
}

export function siteShown(draft: SiteDraft, channel: Channel): boolean {
  return channel === 'site' || draft.shown;
}

export function siteBody(draft: SiteDraft, channel: Channel): SiteShow {
  const shown = siteShown(draft, channel);
  const until = new Date(draft.until);
  return {
    shown,
    card: shown && draft.card,
    until: shown && draft.limited && !Number.isNaN(until.getTime()) ? until.toISOString() : null,
  };
}

export function untilProblem(draft: SiteDraft, from: Date, days: number): string | null {
  if (!draft.limited) {
    return null;
  }
  const until = new Date(draft.until).getTime();
  if (Number.isNaN(until)) {
    return 'Выберите дату и время';
  }
  if (until <= from.getTime()) {
    return 'Выберите время позже, чем начнётся показ';
  }
  return until > from.getTime() + days * DAY ? `Не дальше чем на ${days} дней вперёд` : null;
}

export function siteReach(reach: Reach | null, shown: boolean): number {
  return shown ? (reach?.site ?? 0) : 0;
}

export function siteTail(clientsOnSite: number): string {
  return clientsOnSite > 0 ? ` На сайте покажем ${clients(clientsOnSite)}.` : '';
}

export function siteCount(total: number | null): string | null {
  return total !== null && total > 0 ? `на сайте ${count(total)}` : null;
}

export function siteFact(site: SiteShow): string {
  if (!site.shown) {
    return 'Не показывать';
  }
  const where = site.card ? 'Всплывающей карточкой и в уведомлениях' : 'Только в уведомлениях';
  return site.until ? `${where}, до ${at(site.until)}` : where;
}

const CARD_DAYS = 3;

export type RuleSiteDraft = { shown: boolean; card: boolean; days: string };

export function ruleSiteFrom(saved: RuleSite | null | undefined): RuleSiteDraft {
  return { shown: saved?.shown ?? true, card: saved?.card ?? false, days: String(saved?.days ?? CARD_DAYS) };
}

export function cardDays(draft: RuleSiteDraft, max: number): number | null {
  const days = /^\d+$/.test(draft.days) ? Number.parseInt(draft.days, 10) : 0;
  return days >= 1 && days <= max ? days : null;
}

export function ruleSiteOk(draft: RuleSiteDraft, max: number): boolean {
  return !draft.shown || !draft.card || cardDays(draft, max) !== null;
}

export function ruleSiteBody(draft: RuleSiteDraft, max: number): RuleSite {
  return { shown: draft.shown, card: draft.shown && draft.card, days: cardDays(draft, max) ?? CARD_DAYS };
}

export type SiteState = { text: string; live: boolean; over: boolean };

export function siteState(site: SiteView, startedAt: string | null, feedDays: number, now = new Date()): SiteState {
  if (site.until !== null && Date.parse(site.until) > now.getTime()) {
    return { text: `Показывается до ${at(site.until)}`, live: true, over: false };
  }
  const over = startedAt === null || Date.parse(startedAt) <= now.getTime() - feedDays * DAY;
  if (site.until !== null) {
    return { text: `Показ закончен ${at(site.until)}`, live: false, over };
  }
  return over ? { text: `Показ закончен: прошло больше ${feedDays} дней`, live: false, over } : { text: 'Показывается', live: true, over };
}
