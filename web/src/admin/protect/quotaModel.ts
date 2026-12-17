import { count, dateTime, traffic } from '../../lib/format';
import type { Person } from '../home/model';
import { SAMPLE_PLAN, fillText, type CommonText, type Lang } from './limitMessage';
import type { RuleTariff } from './limitTariffs';
import { GB, LIMITS, type Audience, type Squad, type TrafficScope } from './model';

export const QUOTAS = `${LIMITS}/quotas`;

export type QuotaPeriod = 'day' | 'week' | 'month' | 'billing';

export type QuotaInput = {
  enabled: boolean;
  title: string;
  title_en: string | null;
  nodes: string[];
  squad: string | null;
  audience: Audience;
  traffic: TrafficScope;
  tariff_ids: number[];
  devices_min: number | null;
  period: QuotaPeriod;
  limit_gb: number;
  per_device: boolean;
  warn: boolean;
  alert: boolean;
  cut_squad: string | null;
  fallback_squad: string | null;
  message: string | null;
  message_en: string | null;
  sell: boolean;
  carry: boolean;
  show_client: boolean;
  early_percent: number | null;
  early_message: string | null;
  early_message_en: string | null;
  note: string | null;
};

export type Quota = Omit<QuotaInput, 'limit_gb'> & {
  id: number;
  limit_bytes: number;
  problem: string | null;
  scanned_at: string | null;
  tariffs: RuleTariff[];
  description: string;
};

export type QuotaNode = { uuid: string; name: string };

export type QuotaOptions = { nodes: QuotaNode[] | null; counting: boolean | null; minutes: number; warning: CommonText; cut: CommonText; early: CommonText };

export type QuotaEvent = {
  id: number;
  rule_id: number;
  subscription_id: number;
  client_id: number;
  period: QuotaPeriod;
  window_start: string;
  window_end: string;
  limit_bytes: number;
  used_bytes: number;
  cut_squad: string | null;
  fallback_squad: string | null;
  note: string | null;
  exceeded_at: string;
  warned_at: string | null;
  cut_started_at: string | null;
  cut_at: string | null;
  gave_fallback: boolean;
  lifted_at: string | null;
  lift_reason: string | null;
  client: Person | null;
  tariff: string | null;
  title: string;
};

export type ClientQuota = {
  rule_id: number;
  title: string;
  subscription_id: number;
  period: QuotaPeriod;
  used_bytes: number;
  limit_bytes: number;
  extra_bytes: number;
  window_end: string;
  free: boolean;
  event_id: number | null;
  cut_at: string | null;
};

export const QUOTA_PERIODS: Array<[QuotaPeriod, string]> = [
  ['day', 'Сутки'],
  ['week', 'Неделя'],
  ['month', 'Месяц'],
  ['billing', 'Месяц со дня оплаты'],
];

export const PERIOD_HINTS: Record<QuotaPeriod, string> = {
  day: 'Новый период начинается в полночь по часам панели Remnawave',
  week: 'Новый период начинается в понедельник по часам панели Remnawave',
  month: 'Новый период начинается первого числа по часам панели Remnawave',
  billing: 'У каждой подписки свой месяц: от дня оплаты, при продлении он начинается заново',
};

const SPENT: Record<QuotaPeriod, string> = {
  day: 'за сутки',
  week: 'за неделю',
  month: 'за месяц',
  billing: 'за месяц со дня оплаты',
};

export function emptyQuota(): QuotaInput {
  return {
    enabled: true,
    title: '',
    title_en: null,
    nodes: [],
    squad: null,
    audience: 'all',
    traffic: 'any',
    tariff_ids: [],
    devices_min: null,
    period: 'month',
    limit_gb: 50,
    per_device: false,
    warn: true,
    alert: false,
    cut_squad: null,
    fallback_squad: null,
    message: null,
    message_en: null,
    sell: false,
    carry: false,
    show_client: false,
    early_percent: null,
    early_message: null,
    early_message_en: null,
    note: null,
  };
}

export function quotaInput(rule: Quota): QuotaInput {
  return {
    enabled: rule.enabled,
    title: rule.title,
    title_en: rule.title_en,
    nodes: rule.nodes,
    squad: rule.squad,
    audience: rule.audience,
    traffic: rule.traffic,
    tariff_ids: rule.tariff_ids,
    devices_min: rule.devices_min,
    period: rule.period,
    limit_gb: Math.round((rule.limit_bytes / GB) * 100) / 100,
    per_device: rule.per_device,
    warn: rule.warn,
    alert: rule.alert,
    cut_squad: rule.cut_squad,
    fallback_squad: rule.fallback_squad,
    message: rule.message,
    message_en: rule.message_en,
    sell: rule.sell,
    carry: rule.carry,
    show_client: rule.show_client,
    early_percent: rule.early_percent,
    early_message: rule.early_message,
    early_message_en: rule.early_message_en,
    note: rule.note,
  };
}

function nameOf(list: Array<{ uuid: string; name: string }>, uuid: string | null): string | null {
  return list.find((item) => item.uuid === uuid)?.name ?? null;
}

export function sourceText(rule: Pick<Quota, 'nodes' | 'squad'>, nodes: QuotaNode[], squads: Squad[]): string {
  if (rule.squad) {
    const name = nameOf(squads, rule.squad);
    return name ? `ноды сквада «${name}»` : 'ноды выбранного сквада';
  }
  const names = rule.nodes.map((uuid) => nameOf(nodes, uuid)).filter((name): name is string => name !== null);
  if (names.length === rule.nodes.length && names.length <= 3) {
    return names.join(', ');
  }
  return count(rule.nodes.length, 'нода', 'ноды', 'нод');
}

export function quotaActions(rule: Quota, squads: Squad[]): string {
  const parts: string[] = [];
  if (rule.cut_squad) {
    const cut = nameOf(squads, rule.cut_squad);
    parts.push(cut ? `снять сквад «${cut}»` : 'снять выбранный сквад');
    if (rule.fallback_squad) {
      const other = nameOf(squads, rule.fallback_squad);
      parts.push(other ? `выдать «${other}»` : 'выдать сквад-заглушку');
    }
  }
  if (rule.warn) {
    parts.push(rule.message ? 'написать клиенту своим текстом' : 'написать клиенту');
  }
  if (rule.alert) {
    parts.push('сообщить админам');
  }
  if (rule.early_percent) {
    parts.push(`предупредить на ${rule.early_percent}%`);
  }
  if (rule.show_client) {
    parts.push('показывать остаток клиенту');
  }
  if (rule.sell && rule.cut_squad) {
    parts.push('продавать гигабайты');
  }
  if (rule.carry) {
    parts.push('переносить докупленное');
  }
  const text = parts.join(', ');
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export function quotaUsage(e: Pick<QuotaEvent, 'used_bytes' | 'limit_bytes' | 'period'>): string {
  return `${traffic(e.used_bytes)} ${SPENT[e.period]} при квоте ${traffic(e.limit_bytes)}`;
}

const RETURNED: Record<string, string> = {
  window: 'начался новый период',
  renewal: 'подписка продлена',
  topup: 'трафика снова хватает',
  admin: 'вернули вручную',
  rule: 'правило изменили или выключили',
  off: 'модуль выключили',
  changed: 'сквады клиента поменяли другим действием',
  gone: 'сквада больше нет в Remnawave',
  ended: 'подписка закончилась',
};

export function quotaState(e: QuotaEvent): { text: string; sub: string | null; tone: string; active: boolean } {
  if (e.cut_started_at && !e.cut_at && !e.lifted_at) {
    return { text: 'Снимаем сквад', sub: e.note ?? 'ждём ответа Remnawave', tone: 'muted', active: true };
  }
  if (e.cut_at && !e.lifted_at) {
    return {
      text: `Сквад снят до ${dateTime(e.window_end).toLowerCase()}`,
      sub: e.gave_fallback ? 'вместо него выдана заглушка' : 'остальные серверы работают',
      tone: 'warn',
      active: true,
    };
  }
  if (e.lifted_at) {
    const reason = e.lift_reason ?? '';
    const kept = reason === 'changed' || reason === 'gone' || reason === 'ended';
    return { text: kept ? 'Снятие закрыто' : 'Сквад возвращён', sub: RETURNED[reason] ?? null, tone: 'ink', active: false };
  }
  if (e.cut_squad) {
    return { text: 'Сквад не снят', sub: e.note, tone: 'muted', active: false };
  }
  return { text: e.warned_at ? 'Клиент предупреждён' : 'Квота израсходована', sub: null, tone: 'ink', active: false };
}

export function quotaLine(q: ClientQuota): { text: string; note: string } {
  const limit = q.limit_bytes + q.extra_bytes;
  const until = dateTime(q.window_end).toLowerCase();
  const text = `${traffic(q.used_bytes)} из ${traffic(limit)}`;
  if (q.cut_at !== null) {
    return { text, note: `сквад снят до ${until}` };
  }
  return { text, note: q.free ? `до ${until} квота не действует` : `новый период ${until}` };
}

const SAMPLE_GB = 50;

export function quotaEnd(period: QuotaPeriod, offset: number, now: Date): Date {
  const local = new Date(now.getTime() + offset * 60_000);
  const [year, month, day] = [local.getUTCFullYear(), local.getUTCMonth(), local.getUTCDate()];
  switch (period) {
    case 'day':
      return new Date(Date.UTC(year, month, day + 1));
    case 'week':
      return new Date(Date.UTC(year, month, day + 7 - ((local.getUTCDay() + 6) % 7)));
    case 'month':
      return new Date(Date.UTC(year, month + 1, 1));
    default:
      return new Date(Date.UTC(year, month, day + 12));
  }
}

export type QuotaLook = { title: string; titleEn: string; period: QuotaPeriod; gb: number; offset: number; now: Date };

export function quotaSample(template: string, look: QuotaLook, lang: Lang, percent?: number): string {
  const gb = Number.isFinite(look.gb) && look.gb > 0 ? look.gb : SAMPLE_GB;
  const size = (value: number) => {
    const text = traffic(value * GB);
    return lang === 'en' ? text.replace('ТБ', 'TB').replace('ГБ', 'GB').replace(',', '.') : text;
  };
  const end = quotaEnd(look.period, look.offset, look.now);
  const two = (value: number) => String(value).padStart(2, '0');
  const per: Record<Lang, Record<QuotaPeriod, string>> = {
    ru: { day: 'в сутки', week: 'в неделю', month: 'в месяц', billing: 'в месяц' },
    en: { day: 'per day', week: 'per week', month: 'per month', billing: 'per month' },
  };
  return fillText(template, {
    id: '42',
    user: '@morozov_a',
    ...SAMPLE_PLAN[lang],
    title: (lang === 'en' && look.titleEn.trim()) || look.title.trim() || 'Игровые серверы',
    used: size(percent ? (gb * percent) / 100 : gb * 1.02),
    left: size(percent ? (gb * (100 - percent)) / 100 : 0),
    limit: size(gb),
    per: per[lang][look.period],
    until:
      lang === 'en'
        ? `${end.toLocaleDateString('en-GB', { day: 'numeric', month: 'long', timeZone: 'UTC' })}, 00:00`
        : `${two(end.getUTCDate())}.${two(end.getUTCMonth() + 1)} в 00:00`,
  });
}

export function quotaProblem(form: QuotaInput, source: 'nodes' | 'squad', cut: boolean): string | null {
  if (!form.title.trim()) {
    return 'Напишите, как назвать эти серверы для клиента';
  }
  if (source === 'nodes' && form.nodes.length === 0) {
    return 'Отметьте хотя бы одну ноду';
  }
  if (source === 'squad' && !form.squad) {
    return 'Выберите сквад, по нодам которого считать трафик';
  }
  if (cut && !form.cut_squad) {
    return 'Выберите сквад, который снимать';
  }
  if (cut && form.fallback_squad === form.cut_squad) {
    return 'Сквад-заглушка должен отличаться от сквада, который снимается';
  }
  if (!cut && !form.warn && !form.alert) {
    return 'Выберите хотя бы одно действие';
  }
  return null;
}

export const PACES: Array<[string, string]> = [
  ['10', '10 минут'],
  ['5', '5 минут'],
  ['2', '2 минуты'],
];

export const PACE_HINT = 'Чем чаще, тем меньше клиент скачает сверх квоты. Remnawave сама записывает расход примерно раз в две минуты, поэтому чаще проверять нет смысла. Каждая проверка — один запрос к Remnawave за расходом всех клиентов: около 2 МБ на 50 000 подписок. Обычных правил это не касается';
