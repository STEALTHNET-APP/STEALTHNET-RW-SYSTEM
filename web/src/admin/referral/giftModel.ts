import { count, days as daysText, groupDigits, money, NBSP, plural } from '../../lib/format';
import type { Person } from '../home/model';
import { RESETS, type TrafficReset } from '../tariffs/model';
import type { FirstPayments, FriendBonus } from './bonusModel';
import type { Summary } from './model';

export type Model = 'percent' | 'gift';
export type GiftKind = 'days' | 'tariff' | 'custom';

export type Gift =
  | { kind: 'days'; days: number }
  | { kind: 'tariff'; tariff_id: number; name: string; days: number }
  | { kind: 'custom'; name: string; days: number; devices: number; traffic_gb: number | null; traffic_reset: TrafficReset; squads: string[] };

export type TariffOption = { id: number; name: string; on_sale: boolean; days: number[]; ready: boolean };

export type Terms = {
  model: Model;
  gift: Gift;
  skip_promo: boolean;
  since: string | null;
  tariff_missing: boolean;
  several: boolean;
  tariffs: TariffOption[];
  levels?: number[];
  antibot?: boolean;
  first?: FirstPayments | null;
  friend?: FriendBonus | null;
};

export type RewardCounts = { issued: number; waiting: number; failed: number; canceled: number };

export type RewardStatus = 'waiting' | 'issuing' | 'issued' | 'canceled' | 'failed';

export type Reward = {
  id: number;
  referrer_id: number;
  referral_id: number;
  payment_id: number;
  gift: Gift;
  status: RewardStatus;
  reason: string | null;
  error: string | null;
  subscription_id: number | null;
  order_id: number | null;
  for_friend?: boolean;
  created_at: string;
  issued_at: string | null;
  referrer: Person | null;
  referral: Person | null;
};

export type RewardFilter = 'all' | 'waiting' | 'issued' | 'failed' | 'canceled';

export const MODELS: Array<[Model, string]> = [
  ['percent', 'Проценты с оплат'],
  ['gift', 'Подарок за друга'],
];

export const GIFTS: Array<[GiftKind, string]> = [
  ['days', 'Дни к подписке'],
  ['tariff', 'Тариф из панели'],
  ['custom', 'Свой тариф'],
];

export const REWARD_FILTERS: Array<[RewardFilter, string]> = [
  ['all', 'Все'],
  ['waiting', 'Ждут'],
  ['issued', 'Выданы'],
  ['failed', 'Ошибка'],
  ['canceled', 'Отменены'],
];

export const GIFT_RESETS = RESETS.filter((r) => r.value !== 'on_payment');

export const DAYS_MAX = 365;
export const PLAN_DAYS_MAX = 3650;

export type Draft = {
  model: Model;
  kind: GiftKind;
  days: string;
  tariff: string;
  tariffDays: string;
  name: string;
  planDays: string;
  devices: string;
  traffic: string;
  reset: TrafficReset;
  squads: string[];
  skipPromo: boolean;
};

export type DraftErrors = Partial<Record<'days' | 'tariff' | 'tariffDays' | 'name' | 'planDays' | 'devices' | 'traffic' | 'squads', string>>;

export function draftOf(terms: Terms, model: Model): Draft {
  const { gift } = terms;
  const draft: Draft = {
    model,
    kind: gift.kind,
    days: '30',
    tariff: '',
    tariffDays: '30',
    name: '',
    planDays: '30',
    devices: '1',
    traffic: '',
    reset: 'no_reset',
    squads: [],
    skipPromo: terms.skip_promo,
  };
  if (gift.kind === 'days') {
    draft.days = String(gift.days);
  } else if (gift.kind === 'tariff') {
    draft.tariff = terms.tariff_missing ? '' : String(gift.tariff_id);
    draft.tariffDays = String(gift.days);
  } else {
    draft.name = gift.name;
    draft.planDays = String(gift.days);
    draft.devices = String(gift.devices);
    draft.traffic = gift.traffic_gb ? String(gift.traffic_gb) : '';
    draft.reset = gift.traffic_reset;
    draft.squads = gift.squads;
  }
  return draft;
}

function whole(raw: string, min: number, max: number): number | null {
  const clean = raw.trim();
  if (!/^\d{1,7}$/.test(clean)) {
    return null;
  }
  const value = Number(clean);
  return value >= min && value <= max ? value : null;
}

function termError(max: number): string {
  return `От 1 до ${max} дней`;
}

export function buildBody(draft: Draft): { body: Record<string, unknown>; errors: DraftErrors } {
  const errors: DraftErrors = {};
  if (draft.model === 'percent') {
    return { errors, body: { model: 'percent' } };
  }
  const body = (gift: Record<string, unknown>) => ({ errors, body: { model: 'gift', gift: { kind: draft.kind, ...gift }, skip_promo: draft.skipPromo } });
  if (draft.kind === 'days') {
    const days = whole(draft.days, 1, DAYS_MAX);
    if (days === null) {
      errors.days = termError(DAYS_MAX);
    }
    return body({ days });
  }
  if (draft.kind === 'tariff') {
    const days = whole(draft.tariffDays, 1, PLAN_DAYS_MAX);
    if (days === null) {
      errors.tariffDays = termError(PLAN_DAYS_MAX);
    }
    if (!draft.tariff) {
      errors.tariff = 'Выберите тариф';
    }
    return body({ tariff_id: Number(draft.tariff), days });
  }
  const name = draft.name.trim();
  if (!name || name.length > 100) {
    errors.name = name ? 'Не длиннее 100 знаков' : 'Напишите название: клиент увидит его в подписке';
  }
  const days = whole(draft.planDays, 1, PLAN_DAYS_MAX);
  if (days === null) {
    errors.planDays = termError(PLAN_DAYS_MAX);
  }
  const devices = whole(draft.devices || '0', 0, 100);
  if (devices === null) {
    errors.devices = 'От 0 до 100';
  }
  const gb = draft.traffic.trim() ? whole(draft.traffic, 0, 1_000_000) : 0;
  if (gb === null) {
    errors.traffic = 'До 1 000 000 ГБ или пусто';
  }
  if (!draft.squads.length) {
    errors.squads = 'Отметьте хотя бы один сквад';
  }
  return body({ name, days, devices, traffic_gb: gb || null, traffic_reset: gb ? draft.reset : 'no_reset', squads: draft.squads });
}

export function planText(plan: string | null, days: number): string {
  return plan ? `«${plan}» на ${daysText(days)}` : `${daysText(days)} к подписке`;
}

export function giftText(gift: Gift): string {
  return planText(gift.kind === 'days' ? null : gift.name, gift.days);
}

export function giftTerms(terms: Terms): string {
  const promo = terms.skip_promo ? ' Если друг купил с промокодом или личной скидкой, подарка нет.' : '';
  return `Пригласившему ${giftText(terms.gift)} за первую оплату друга.${promo}`;
}

export function giftDetails(gift: Gift): string | null {
  if (gift.kind !== 'custom') {
    return null;
  }
  const devices = gift.devices ? count(gift.devices, 'устройство', 'устройства', 'устройств') : 'устройства без ограничения';
  const reset = GIFT_RESETS.find((r) => r.value === gift.traffic_reset)?.short;
  const traffic = gift.traffic_gb ? `${groupDigits(gift.traffic_gb)}${NBSP}ГБ трафика${reset ? `, ${reset}` : ''}` : 'трафик без лимита';
  return `${devices}, ${traffic}`;
}

export function giftNote(kind: GiftKind, several: boolean): string {
  if (kind === 'days') {
    return 'Если у пригласившего нет подписки, дни добавятся, когда она появится.';
  }
  return several
    ? 'Если у пригласившего уже есть платная подписка на другой тариф, подарок придёт отдельной подпиской.'
    : 'Если у пригласившего уже есть платная подписка на другой тариф, она не изменится: к ней добавятся те же дни.';
}

export function switchNote(model: Model): string {
  return model === 'gift'
    ? 'Подарки пойдут за оплаты, которые придут после включения. За прошлые оплаты подарков не будет, проценты начисляться перестанут.'
    : 'Проценты снова пойдут с оплат, которые придут после включения. Уже заработанные подарки будут выданы.';
}

export function giftTotals(s: Summary): string {
  if (!s.invited) {
    return 'По приглашениям пока никто не пришёл.';
  }
  const who = `${count(s.referrers, 'участник', 'участника', 'участников')} ${plural(s.referrers, 'пригласил', 'пригласили', 'пригласили')} ${count(s.invited, 'клиента', 'клиентов', 'клиентов')}.`;
  const given = `Подарков выдано: ${groupDigits(s.rewards?.issued ?? 0)}.`;
  const balance = s.balance.minor > 0 ? ` На реферальных балансах ${money(s.balance)}.` : '';
  return `${who} ${given}${balance}`;
}

export function countsText(counts: RewardCounts | undefined): string {
  if (!counts) {
    return '';
  }
  const parts: string[] = [];
  if (counts.issued) {
    parts.push(`выдано ${groupDigits(counts.issued)}`);
  }
  if (counts.waiting) {
    parts.push(`${plural(counts.waiting, 'ждёт', 'ждут', 'ждут')} ${groupDigits(counts.waiting)}`);
  }
  if (counts.failed) {
    parts.push(`с ошибкой ${groupDigits(counts.failed)}`);
  }
  const text = parts.join(', ');
  return text ? `${text.charAt(0).toUpperCase()}${text.slice(1)}` : '';
}

export function givenText(r: Reward): string {
  const replaced = r.status === 'issued' && r.gift.kind !== 'days' && r.order_id === null;
  return replaced ? planText(null, r.gift.days) : giftText(r.gift);
}

export function rewardState(r: Reward): { text: string; tone: 'ink' | 'warn' | 'bad' | 'muted' } {
  switch (r.status) {
    case 'issued':
      return { text: 'Выдан', tone: 'ink' };
    case 'issuing':
      return { text: 'Выдаётся', tone: 'warn' };
    case 'failed':
      return { text: 'Не выдан', tone: 'bad' };
    case 'canceled':
      return { text: 'Отменён', tone: 'muted' };
    default:
      return { text: 'Ждёт выдачи', tone: 'warn' };
  }
}

const REASONS: Record<string, string> = {
  promo: 'Друг купил с промокодом или личной скидкой',
  antibot: 'Антибот не засчитал друга',
  referrer_blocked: 'Пригласивший заблокирован или удалён',
  friend_blocked: 'Приглашённый заблокирован или удалён',
  refund: 'Оплату друга вернули',
  no_subscription: 'У пригласившего нет подписки: дни добавятся, когда она появится',
  subscription_off: 'Подписка пригласившего выключена',
  order_review: 'Заказ друга на проверке',
  busy: 'У пригласившего выдаётся другой заказ',
  unavailable: 'Remnawave не подключена',
  days_failed: 'Дни не добавились',
  interrupted: 'Выдача прервалась: проверьте, не добавились ли дни, потом повторите',
  tariff_missing: 'Тарифа больше нет. Когда у пригласившего появится подписка, повторите: к ней добавятся дни',
  no_squads: 'У тарифа нет сквадов',
  refused: 'Подписку выдать не получилось',
};

const FRIEND_REASONS: Record<string, string> = {
  refund: 'Оплату вернули',
  no_subscription: 'Подписки нет: дни добавятся, когда она появится',
  subscription_off: 'Подписка выключена',
  order_review: 'Заказ на проверке',
  busy: 'Заказ ещё выдаётся',
};

export function reasonText(r: Reward): string | null {
  const reason = r.reason ? ((r.for_friend ? FRIEND_REASONS[r.reason] : undefined) ?? REASONS[r.reason] ?? null) : null;
  if (r.status === 'failed' && r.error && (r.reason === 'days_failed' || r.reason === 'refused')) {
    return reason ? `${reason}: ${r.error}` : r.error;
  }
  return reason;
}

export function friendGift(r: Reward): string {
  if (r.status === 'issued') {
    return `подарок выдан: ${givenText(r)}`;
  }
  if (r.status === 'canceled') {
    const reason = reasonText(r);
    return reason ? `без подарка: ${reason.charAt(0).toLowerCase()}${reason.slice(1)}` : 'без подарка';
  }
  return r.status === 'failed' ? `подарок не выдан: ${givenText(r)}` : `подарок ждёт выдачи: ${givenText(r)}`;
}

export function rewardAt(r: Reward): string {
  return r.issued_at ?? r.created_at;
}

export function emptyRewards(filter: RewardFilter): string {
  switch (filter) {
    case 'waiting':
      return 'Подарков в ожидании нет';
    case 'issued':
      return 'Выданных подарков пока нет';
    case 'failed':
      return 'Подарков с ошибкой нет';
    case 'canceled':
      return 'Отменённых подарков нет';
    default:
      return 'Подарков пока нет: первый появится, когда приглашённый друг оплатит подписку';
  }
}
