import { count, NBSP } from '../../lib/format';

export type DiscountState = 'active' | 'used' | 'expired' | 'revoked';

export type Discount = {
  id: number;
  percent: number;
  once: boolean;
  payments?: number;
  tariff_ids: number[];
  ends_at: string | null;
  source: 'admin' | 'auto' | 'import' | 'module' | 'invitation';
  reason: string | null;
  admin: string | null;
  created_at: string;
  revoked_at: string | null;
  used: number;
  held: number;
  last_used_at: string | null;
  state: DiscountState;
};

export type DiscountTariff = { id: number; name: string; on_sale: boolean };

export type DiscountsView = {
  discounts: Discount[];
  tariffs: DiscountTariff[];
  contracts: string[];
  offset_minutes: number;
  now: string;
};

export type Term = 'none' | 'week' | 'month' | 'date';

export type DiscountDraft = {
  percent: string;
  once: boolean;
  picked: boolean;
  tariffs: number[];
  term: Term;
  date: string;
  reason: string;
};

export const PERCENT_MAX = 90;
export const REASON_MAX = 300;

const TERM_DAYS: Partial<Record<Term, number>> = { week: 7, month: 30 };
const MONTHS = ['января', 'февраля', 'марта', 'апреля', 'мая', 'июня', 'июля', 'августа', 'сентября', 'октября', 'ноября', 'декабря'];
const DAY = 86_400_000;

function local(ms: number, minutes: number): Date {
  return new Date(ms + minutes * 60_000);
}

export function dayText(iso: string, view: Pick<DiscountsView, 'offset_minutes' | 'now'>): string {
  const at = local(Date.parse(iso), view.offset_minutes);
  const now = local(Date.parse(view.now), view.offset_minutes);
  const year = at.getUTCFullYear() === now.getUTCFullYear() ? '' : `${NBSP}${at.getUTCFullYear()}`;
  return `${at.getUTCDate()}${NBSP}${MONTHS[at.getUTCMonth()] ?? ''}${year}`;
}

export function lastDay(iso: string, view: Pick<DiscountsView, 'offset_minutes' | 'now'>): string {
  return dayText(new Date(Date.parse(iso) - 1).toISOString(), view);
}

function eventDay(iso: string, view: Pick<DiscountsView, 'now'>): string {
  return dayText(iso, { offset_minutes: -new Date(iso).getTimezoneOffset(), now: view.now });
}

function endOfDay(year: number, month: number, day: number, minutes: number): string {
  return new Date(Date.UTC(year, month, day, 23, 59, 59) - minutes * 60_000).toISOString();
}

export function endsAt(draft: DiscountDraft, view: Pick<DiscountsView, 'offset_minutes' | 'now'>): string | null {
  const minutes = view.offset_minutes;
  const days = TERM_DAYS[draft.term];
  if (days) {
    const at = local(Date.parse(view.now) + days * DAY, minutes);
    return endOfDay(at.getUTCFullYear(), at.getUTCMonth(), at.getUTCDate(), minutes);
  }
  const parts = draft.term === 'date' ? /^(\d{4})-(\d{2})-(\d{2})$/.exec(draft.date) : null;
  return parts ? endOfDay(Number(parts[1]), Number(parts[2]) - 1, Number(parts[3]), minutes) : null;
}

export function blankDraft(): DiscountDraft {
  return { percent: '', once: true, picked: false, tariffs: [], term: 'none', date: '', reason: '' };
}

export function draftPercent(draft: DiscountDraft): number | null {
  const percent = Number(draft.percent);
  return /^\d{1,2}$/.test(draft.percent) && percent >= 1 && percent <= PERCENT_MAX ? percent : null;
}

export function draftProblem(draft: DiscountDraft, view: Pick<DiscountsView, 'offset_minutes' | 'now'>): string | null {
  if (draftPercent(draft) === null) {
    return draft.percent === '' ? 'Укажите размер скидки' : `Скидка — от 1 до ${PERCENT_MAX}${NBSP}%`;
  }
  if (draft.picked && draft.tariffs.length === 0) {
    return 'Отметьте хотя бы один тариф';
  }
  if (draft.term === 'date') {
    const end = endsAt(draft, view);
    if (!end) {
      return 'Выберите дату';
    }
    if (Date.parse(end) <= Date.parse(view.now)) {
      return 'Эта дата уже прошла';
    }
  }
  return null;
}

export function draftBody(draft: DiscountDraft, view: Pick<DiscountsView, 'offset_minutes' | 'now'>, requestId: string, notify: boolean) {
  return {
    percent: draftPercent(draft) ?? 0,
    once: draft.once,
    tariff_ids: draft.picked ? draft.tariffs : [],
    ends_at: endsAt(draft, view),
    reason: draft.reason.trim() || null,
    request_id: requestId,
    notify,
  };
}

export function termsText(discount: Discount, view: Pick<DiscountsView, 'offset_minutes' | 'now'>): string {
  const uses = discount.once ? 'на одну оплату' : discount.payments ? `на ${count(discount.payments, 'оплату', 'оплаты', 'оплат')}` : 'на все оплаты';
  return discount.ends_at ? `${uses}, до ${lastDay(discount.ends_at, view)}` : uses;
}

export function tariffsText(discount: Discount, tariffs: DiscountTariff[]): string | null {
  if (discount.tariff_ids.length === 0) {
    return null;
  }
  const names = discount.tariff_ids.map((id) => tariffs.find((t) => t.id === id)?.name ?? `№${id}`);
  return `${names.length === 1 ? 'Тариф' : 'Тарифы'}: ${names.join(', ')}`;
}

export function stateText(discount: Discount, view: Pick<DiscountsView, 'offset_minutes' | 'now'>): string | null {
  switch (discount.state) {
    case 'used':
      return discount.last_used_at ? `Использована ${eventDay(discount.last_used_at, view)}` : 'Использована';
    case 'revoked':
      return discount.revoked_at ? `Отозвана ${eventDay(discount.revoked_at, view)}` : 'Отозвана';
    case 'expired':
      return discount.ends_at ? `Срок вышел ${lastDay(discount.ends_at, view)}` : 'Срок вышел';
    default:
      if (discount.held > 0 && !discount.payments) {
        return 'Стоит в неоплаченном счёте';
      }
      if (discount.payments) {
        const held = discount.held > 0 ? `, в неоплаченных счетах ${discount.held}` : '';
        return discount.used + discount.held > 0 ? `Использована ${discount.used} из ${discount.payments}${held}` : null;
      }
      return discount.used > 0 ? `Использована ${count(discount.used, 'раз', 'раза', 'раз')}` : null;
  }
}

export function originText(discount: Discount, view: Pick<DiscountsView, 'offset_minutes' | 'now'>): string {
  const at = eventDay(discount.created_at, view);
  if (discount.source === 'auto') {
    return `${discount.reason ? `Из авторассылки «${discount.reason}»` : 'Из авторассылки'}, ${at}`;
  }
  if (discount.source === 'invitation') {
    return `По приглашению, ${at}`;
  }
  if (discount.source === 'import') {
    return `Из прежней панели, ${at}`;
  }
  if (discount.source === 'module') {
    return `${discount.reason ?? 'От внешнего модуля'}, ${at}`;
  }
  return discount.admin ? `${discount.admin}, ${at}` : at;
}

export function ownReason(discount: Discount): string | null {
  return discount.source === 'auto' || discount.source === 'module' ? null : discount.reason;
}

export function contractsNote(contracts: string[]): string | null {
  if (contracts.length === 0) {
    return null;
  }
  return `Пока скидка действует, клиенту не предлагается автосписание через ${contracts.join(' и ')}: там сумма фиксированная.`;
}

export function splitDiscounts(view: DiscountsView): { active: Discount[]; past: Discount[] } {
  return {
    active: view.discounts.filter((d) => d.state === 'active'),
    past: view.discounts.filter((d) => d.state !== 'active'),
  };
}
