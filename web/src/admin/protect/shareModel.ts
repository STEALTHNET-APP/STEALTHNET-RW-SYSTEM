import { ago, count, dateLong, dateTime, dayLabel, days, NBSP, plural, timeHM } from '../../lib/format';
import { countryName, joinAnd } from '../../lib/geo';
import type { Person } from '../home/model';
import { lasting, ranges, sameDay, type Forecast } from './shareTime';
import { trip } from './shareTrip';

export const ANTISHARE = '/api/admin/m/antishare';
export const ANTISHARE_PAGE = '/admin/clients/antishare';
export const GEOGRAPHY_PAGE = '/admin/clients/geography';
export const ANTISHARE_LEAD = 'Подписки, которыми, похоже, пользуются посторонние.';

export type Reason = {
  kind: 'networks' | 'countries' | 'device' | 'travel' | 'hosting' | 'repeats' | string;
  points: number;
  text: string;
  details: {
    places?: number;
    limit?: number;
    countries?: string[];
    over?: boolean;
    minutes?: number;
    model?: string;
    clients?: number;
  };
};

export type Decision = 'warned' | 'dismissed' | 'skipped' | 'measured';

export type CaseMeasure = {
  id: number;
  step: 'warn' | 'drop' | 'suspend';
  at: string;
  done: boolean;
  until: string | null;
  closed_at: string | null;
  close_reason: string | null;
};

export type Case = {
  subscription_id: number;
  client_id: number;
  client: Person | null;
  score: number;
  reasons: Reason[];
  first_at: string;
  last_at: string;
  last_from: string | null;
  current_since: string | null;
  times: number;
  decision: Decision | null;
  decided_at: string | null;
  quiet_until: string | null;
  warned_at: string | null;
  dropped_at: string | null;
  kind: string;
  status: string | null;
  expire_at: string | null;
  tariff: string | null;
  limit: number | null;
  measure: CaseMeasure | null;
};

export type CasePage = { items: Case[]; next: number | null };

export type ShareSummary = {
  since: string | null;
  started_at: string | null;
  checked_at: string | null;
  nodes: number;
  silent: number;
  online: number;
  problem: string | null;
  devices_problem: string | null;
  networks: { ready: boolean; problem: string | null };
  threshold: number;
  interval_minutes: number;
  keep_days: number;
  open: number;
  done: number;
  skipped: number;
};

export type Preview = { since: string | null; week: Forecast[]; month: Forecast[] };

export type NetKind = 'unknown' | 'home' | 'mobile' | 'hosting' | 'cdn' | 'private';

export type Mark = 'counted' | 'mobile' | 'shared' | 'hosting' | 'cdn';

export type Lane = {
  name: string | null;
  country: string | null;
  kind: NetKind;
  mark: Mark;
  counted: boolean;
  ips: string[];
  bars: Array<{ from: string; to: string; counted: boolean }>;
};

export type Address = {
  ips: string[];
  name: string | null;
  country: string | null;
  kind: NetKind;
  nodes: string[];
  first_at: string;
  last_at: string;
  now: boolean;
  counted: boolean;
  mark: Mark;
  clients: number;
};

export type Evidence = {
  from: string;
  to: string;
  lanes: Lane[];
  more_lanes: number;
  hot: Array<{ from: string; to: string; kind: string }>;
  addresses: Address[];
  more_addresses: number;
};

export type DeviceUse = { name: string | null; hwid: string | null; owners: Array<{ client_id: number; client: Person | null; active: boolean }> };

export type CaseDetails = Case & {
  evidence: Evidence;
  devices: DeviceUse[];
  networks_ready: boolean;
  keep_days: number;
};

export type Skip = { client_id: number; client: Person | null; created_at: string };

export type Suspended = { id: number; subscription_id: number; until: string | null };

export type ClientShare = { skipped: boolean; cases: Case[]; suspended: Suspended[] };

const DECADE_MS = 30 * 365 * 86_400_000;
const HOUR_MS = 3_600_000;
const KEEP_FALLBACK = 14;

export const DAY_HOURS = 24;

function lower(text: string): string {
  return text.charAt(0).toLowerCase() + text.slice(1);
}

export function upper(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export function headline(item: Case): Reason | null {
  return item.reasons.find((r) => r.kind === 'networks') ?? item.reasons[0] ?? null;
}

export function limitOf(item: Case): number {
  return headline(item)?.details.limit ?? item.limit ?? 1;
}

function named(codes: string[] | undefined): string[] {
  return (codes ?? []).map(countryName).filter(Boolean);
}

export function reasonText(reason: Reason): string {
  if (reason.kind === 'countries') {
    const names = named(reason.details.countries);
    return names.length > 1 ? `${joinAnd(names)} в одно время` : reason.text;
  }
  if (reason.kind === 'travel') {
    const { countries = [], minutes } = reason.details;
    const took = minutes ? `за ${count(minutes, 'минуту', 'минуты', 'минут')}` : 'слишком быстро';
    const way = trip(countries);
    if (way) {
      return `${way} ${took}`;
    }
    const names = named(countries);
    return names.length === 2 ? `Смена страны ${took}: ${names[0]}, потом ${names[1]}` : reason.text;
  }
  return reason.text;
}

export function pointsText(reason: Reason): string {
  if (reason.kind === 'networks') {
    const over = (reason.details.places ?? 0) - (reason.details.limit ?? 0);
    return over > 0 ? `Сетей на ${over} больше, чем устройств` : reason.text;
  }
  if (reason.kind === 'countries') {
    const names = named(reason.details.countries);
    return names.length > 1 ? `${names.length === 2 ? 'Две страны' : 'Страны'} в одно время: ${joinAnd(names)}` : reason.text;
  }
  return reasonText(reason);
}

export function spansOf(item: CaseDetails): Array<{ hours: number; days: number }> {
  return ranges(item.keep_days || KEEP_FALLBACK);
}

export function closeHours(item: CaseDetails, now = Date.now()): number | null {
  if (!item.reasons.some((reason) => reason.kind === 'networks' || reason.kind === 'countries')) {
    return null;
  }
  const since = item.current_since ? now : Date.parse(item.last_from ?? item.last_at);
  return spansOf(item).find((choice) => now - since < choice.hours * HOUR_MS)?.hours ?? null;
}

export function mainReason(item: Case): string {
  const reason = headline(item);
  return reason ? reasonText(reason) : 'Признаков больше нет';
}

export function otherReasons(item: Case): string {
  const main = headline(item);
  return item.reasons
    .filter((r) => r !== main)
    .map(reasonText)
    .join('. ');
}

export function whenText(item: Case, now = Date.now()): { text: string; now: boolean } {
  if (item.current_since) {
    return { text: `сейчас, уже ${lasting(now - Date.parse(item.current_since))}`, now: true };
  }
  const end = Date.parse(item.last_at);
  const start = item.last_from ? Date.parse(item.last_from) : end;
  if (end - start >= 60_000 && sameDay(start, end)) {
    return { text: `${lower(dateTime(item.last_from))}–${timeHM(item.last_at)}`, now: false };
  }
  return { text: lower(dateTime(item.last_at)), now: false };
}

export function dayText(iso: string): string {
  return lower(dayLabel(iso));
}

export function firstText(item: Case): string {
  return `впервые ${dayText(item.first_at)}`;
}

const KINDS: Record<string, string> = {
  gift: 'Подарок',
  promo: 'По промокоду',
  manual: 'Выдана вручную',
};

export function planName(item: Case): string {
  return item.kind === 'trial' ? 'Пробный период' : (item.tariff ?? KINDS[item.kind] ?? 'Без тарифа');
}

export function devicesText(limit: number | null): string {
  return limit === null ? 'без лимита устройств' : count(limit, 'устройство', 'устройства', 'устройств');
}

function until(item: Case, words: { off: string; over: string; paid: string }): string {
  if (item.status === 'disabled') {
    return words.off;
  }
  if (!item.expire_at) {
    return 'без срока';
  }
  if (item.status === 'expired') {
    return `${words.over} ${dateLong(item.expire_at)}`;
  }
  if (Date.parse(item.expire_at) - Date.now() > DECADE_MS) {
    return 'без срока';
  }
  const day = `до ${dateLong(item.expire_at)}`;
  if (item.status === 'limited') {
    return `трафик закончился, ${day}`;
  }
  return item.kind === 'paid' ? `${words.paid} ${day}` : day;
}

export function untilText(item: Case): string {
  return until(item, { off: 'отключена', over: 'закончилась', paid: 'оплачена' });
}

const PLAIN: Record<string, string> = {
  gift: 'подписка в подарок',
  promo: 'подписка по промокоду',
  manual: 'подписка выдана вручную',
};

export function subscriptionLine(item: Case): string {
  const devices = item.limit === null ? 'без лимита устройств' : `на ${count(item.limit, 'устройство', 'устройства', 'устройств')}`;
  const named = item.kind === 'trial' ? 'пробный период' : item.tariff ? `тариф «${item.tariff}»` : null;
  return named
    ? `${named} ${devices}, ${until(item, { off: 'отключён', over: 'закончился', paid: 'оплачен' })}`
    : `${PLAIN[item.kind] ?? 'подписка без тарифа'}, ${devices}, ${untilText(item)}`;
}

export function caseBrief(item: Case, now = Date.now()): string {
  const when = whenText(item, now);
  return when.now ? `Идёт сейчас, уже ${lasting(now - Date.parse(item.current_since ?? ''))}.` : `Последний раз ${when.text}.`;
}

export function caseLine(item: Case, now = Date.now()): string {
  const again = item.times - 1;
  const first = `Впервые замечено ${dayText(item.first_at)}`;
  return `${caseBrief(item, now)} ${first}${again > 0 ? `, с тех пор повторялось ${count(again, 'раз', 'раза', 'раз')}` : ''}.`;
}

export function doneLine(item: Case): string | null {
  const parts: string[] = [];
  if (item.warned_at) {
    parts.push(`Клиенту писали: ${lower(dateTime(item.warned_at))}.`);
  }
  if (item.dropped_at) {
    parts.push(`Подключения сбрасывали: ${lower(dateTime(item.dropped_at))}.`);
  }
  return parts.length ? parts.join(' ') : null;
}

const LIFTED: Record<string, string> = {
  changed: 'её уже меняли вручную',
  blocked: 'клиент заблокирован',
  ended: 'за это время она закончилась',
};

export function heldUntil(item: Case): string | null {
  return item.measure?.step === 'suspend' ? item.measure.until : null;
}

export function heldText(until: string): string {
  return Date.parse(until) > Date.now() ? `доступ вернётся ${lower(dateTime(until))}` : 'доступ вернётся через пару минут';
}

function measuredText(measure: CaseMeasure | null, again: string): { title: string; note: string } {
  if (measure?.step === 'suspend') {
    if (measure.until) {
      return { title: 'Панель выключила подписку', note: heldText(measure.until) };
    }
    const back = LIFTED[measure.close_reason ?? ''] ?? (measure.closed_at ? `доступ вернулся ${lower(dateTime(measure.closed_at))}` : '');
    return { title: 'Панель выключала подписку', note: back };
  }
  return { title: measure?.step === 'drop' ? 'Панель сбросила подключения' : 'Панель предупредила клиента', note: again };
}

export function decisionText(item: Case): { title: string; note: string } {
  const until = item.quiet_until && Date.parse(item.quiet_until) > Date.now() ? item.quiet_until : null;
  const again = until ? `вернётся ${lower(dateTime(until))}, если не прекратится` : 'вернётся, если не прекратится';
  if (item.decision === 'measured') {
    return measuredText(item.measure, again);
  }
  if (item.decision === 'warned') {
    return { title: 'Клиенту написали', note: again };
  }
  if (item.decision === 'skipped') {
    return { title: 'Клиент не проверяется', note: item.decided_at ? `с ${dateLong(item.decided_at)}` : '' };
  }
  return { title: 'Не нарушение', note: until ? `не показывать до ${dateLong(until)}` : '' };
}

export function checkedText(summary: ShareSummary): string {
  if (!summary.checked_at) {
    return summary.started_at ? 'Идёт первая проверка' : 'Первая проверка начнётся в течение минуты';
  }
  const when = `Проверено ${ago(summary.checked_at)}`;
  if (summary.nodes === 0) {
    return `${when}: подключённых нод нет`;
  }
  const silent = summary.silent > 0 ? `, не ${plural(summary.silent, 'ответила', 'ответили', 'ответили')} ${summary.silent}` : '';
  return `${when}: ${count(summary.nodes, 'нода', 'ноды', 'нод')}${silent}, ${count(summary.online, 'клиент', 'клиента', 'клиентов')} в сети`;
}

export function troubles(summary: ShareSummary): string[] {
  const out: string[] = [];
  if (summary.problem) {
    out.push(summary.problem);
  }
  if (summary.devices_problem) {
    out.push(summary.devices_problem);
  }
  if (!summary.networks.ready) {
    out.push(summary.networks.problem ?? 'Справочник сетей ещё загружается: пока не видно страну и оператора, поэтому признаков меньше.');
  }
  return out;
}

export function networkName(name: string | null, kind: NetKind): string {
  return name ?? (kind === 'private' ? 'Внутренняя сеть' : 'Неизвестная сеть');
}

export function laneName(lane: Lane): string {
  const name = networkName(lane.name, lane.kind);
  return lane.kind === 'mobile' ? `${name}, мобильная` : name;
}

export function laneSub(lane: Lane): string {
  return [countryText(lane.country), ipsText(lane.ips)].filter(Boolean).join(', ');
}

export function laneKey(lane: Lane): string {
  return `${lane.name ?? ''}${lane.country ?? ''}${lane.kind}${lane.mark}${lane.ips[0] ?? ''}`;
}

export function ipsText(ips: string[]): string {
  return ips.length === 1 ? (ips[0] ?? '') : count(ips.length, 'адрес', 'адреса', 'адресов');
}

export function countryText(code: string | null): string {
  return code ? countryName(code) : '';
}

const NET: Record<NetKind, string> = {
  unknown: '',
  home: 'домашняя',
  mobile: 'мобильная',
  hosting: 'хостинг',
  cdn: 'CDN',
  private: '',
};

export function networkNote(address: Address): string {
  return upper([countryText(address.country), NET[address.kind]].filter(Boolean).join(', '));
}

export function unusedNote(address: Address): string {
  switch (address.mark) {
    case 'mobile':
      return address.ips.length > 1 ? 'один телефон на ходу' : 'мобильный интернет';
    case 'shared':
      return `общий, у ${address.clients}${NBSP}${plural(address.clients, 'клиента', 'клиентов', 'клиентов')}`;
    case 'hosting':
      return 'хостинг или другой VPN';
    case 'cdn':
      return 'служебный адрес';
    default:
      return '';
  }
}

export function addressWhen(address: Address): string {
  if (!address.now) {
    return lower(dateTime(address.last_at));
  }
  const today = sameDay(Date.parse(address.first_at), Date.now());
  return `сейчас, с ${today ? timeHM(address.first_at) : dateLong(address.first_at)}`;
}

export function rangeLabel(daysCount: number): string {
  return daysCount === 1 ? 'Сутки' : days(daysCount);
}

export const WARN_TEXT =
  'Здравствуйте! Похоже, вашей подпиской пользуются сразу несколько человек: одновременных подключений больше, чем устройств в тарифе. Если ссылка попала к посторонним, напишите в поддержку, её можно заменить.';
