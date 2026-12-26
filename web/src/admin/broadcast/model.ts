import { ApiError } from '../../lib/api';
import { dateLong, groupDigits, plural, timeHM } from '../../lib/format';
import { EMPTY, fromAudience, type Conditions, type FilterAudience, type FilterOptions } from '../clients/filters';
import type { Currency } from '../../lib/types';
import type { MediaKind } from './files';
import type { RulePromo } from './promo';
import type { BotRef } from './remote';
import type { ListAudience } from './listFile';

export const BASE = '/api/admin/m/broadcast';
export const ROOT = '/admin/m/broadcast';

export type Status = 'draft' | 'scheduled' | 'sending' | 'done' | 'canceled';

export type Channel = 'bot' | 'email' | 'both' | 'site';

export type Lane = 'bot' | 'email';

export const CHANNELS: Array<{ key: Channel; title: string }> = [
  { key: 'bot', title: 'В бот' },
  { key: 'email', title: 'На почту' },
  { key: 'both', title: 'В бот и на почту' },
  { key: 'site', title: 'Только на сайте' },
];

export function hasBot(channel: Channel): boolean {
  return channel === 'bot' || channel === 'both';
}

export function hasEmail(channel: Channel): boolean {
  return channel === 'email' || channel === 'both';
}

export function channelLabel(channel: Channel): string {
  return { bot: 'в бот', email: 'на почту', both: 'в бот и на почту', site: 'только на сайте' }[channel];
}

export type SiteShow = { shown: boolean; card: boolean; until: string | null };

export type SiteView = SiteShow & { total: number; seen: number; closed: number; clicked: number };

export type SiteSetting = { enabled: boolean; since: string | null };

export type Section =
  | 'menu'
  | 'subscriptions'
  | 'buy'
  | 'trial'
  | 'balance'
  | 'support'
  | 'promo'
  | 'referral'
  | 'options'
  | 'gifts'
  | 'contests'
  | 'documents'
  | `xm:${string}`
  | `scr:go:${number}:s${number}`
  | `survey:${number}`;

export function surveyOf(buttons: ButtonSpec[]): number | null {
  const found = buttons.map((button) => /^survey:(\d+)$/.exec(button.section ?? '')).find(Boolean);
  return found ? Number(found[1]) : null;
}

export function withoutSurveys(options: Options): Options {
  return { ...options, sections: options.sections.filter((s) => !s.key.startsWith('survey:')) };
}

export function isBotOnlySection(section?: Section): boolean {
  return !!section && (section.startsWith('xm:') || section.startsWith('scr:go:'));
}

export type Audience =
  | { kind: 'all' }
  | { kind: 'active' }
  | { kind: 'expiring'; days: number }
  | { kind: 'expired' }
  | { kind: 'never_connected' }
  | { kind: 'trial' }
  | { kind: 'no_subscription' }
  | { kind: 'tariff'; tariff_id: number }
  | { kind: 'leaving'; answer: string; title: string }
  | { kind: 'survey'; survey_id: number; question: string; option: string | null; title: string }
  | ListAudience
  | FilterAudience;

export type AudienceKind = Audience['kind'];

export type ButtonSpec = { text: string; url?: string; section?: Section; style?: 'primary' | 'success' | 'danger'; emoji_id?: string };

export type { MediaKind } from './files';

export type Image = {
  id: number;
  kind: MediaKind;
  content_type: string;
  width: number;
  height: number;
  size: number;
  duration: number | null;
  telegram: boolean;
  poster: boolean;
  bots: number[];
  disk?: boolean;
  missing?: boolean;
};

export type Poster = { id: number; key: string; at: number | null };

export type Progress = { total: number; sent: number; failed: number; blocked: number; skipped: number; pending: number };

export type Left = { clients: number; recipients: number; emails: number };

export type Problem = { channel: Lane; error: string; count: number };

export type ChannelProgress = { channel: Lane; progress: Progress };

export type FailedEmail = { email: string; error: string };

export type Broadcast = {
  id: number;
  status: Status;
  channel: Channel;
  subject: string | null;
  text: string;
  image: Image | null;
  poster?: Poster | null;
  buttons: ButtonSpec[];
  audience: Audience;
  audience_label: string;
  send_at: string | null;
  started_at: string | null;
  finished_at: string | null;
  created_at: string;
  updated_at: string;
  notice: string | null;
  mail_notice: string | null;
  progress: Progress;
  channels: ChannelProgress[];
  problems: Problem[];
  failed_emails: FailedEmail[];
  queued_behind: number | null;
  template: string | null;
  site: SiteView | null;
  left: Left | null;
};

export type TemplateItem = {
  id: number;
  name: string;
  channel: Channel;
  subject: string | null;
  text: string;
  preview: string;
  image: Image | null;
  poster?: Poster | null;
  buttons: ButtonSpec[];
  audience: Audience;
  audience_label: string;
  created_at: string;
  updated_at: string;
};

export type ListItem = {
  id: number;
  status: Status;
  channel: Channel;
  preview: string;
  has_image: boolean;
  media: MediaKind | null;
  buttons: number;
  audience: Audience;
  audience_label: string;
  send_at: string | null;
  started_at: string | null;
  finished_at: string | null;
  created_at: string;
  notice: string | null;
  mail_notice: string | null;
  progress: Progress;
  site: number | null;
};

export type Limits = {
  text: number;
  caption: number;
  raw: number;
  buttons: number;
  button_text: number;
  url: number;
  days: number;
  schedule_days: number;
  site_days: number;
  feed_days: number;
  card_days: number;
  image_bytes: number;
  video_bytes: number;
  subject: number;
  template_name: number;
  templates: number;
  list_rows: number;
  list_bytes: number;
};

export type Trigger =
  | 'no_subscription'
  | 'trial_not_connected'
  | 'trial_expiring'
  | 'expiring'
  | 'traffic_low'
  | 'trial_ended'
  | 'expired'
  | 'no_purchase'
  | 'lapsed'
  | 'not_connected'
  | 'unpaid_order'
  | 'first_purchase'
  | 'idle'
  | 'devices_full';

export type Unit = 'minutes' | 'hours' | 'days';

export type PromoOptions = {
  enabled: boolean;
  currency: Currency;
  percent_max: number;
  amount_max: number;
  days_max: number;
  repeat_max: number;
  start: RulePromo;
  gift_skips: boolean;
};

export type AutoOptions = {
  every_minutes: number;
  catch_up_hours: number;
  rules_max: number;
  days_max: number;
  hours_max: number;
  minutes_min: number;
  minutes_max: number;
  percent_min: number;
  percent_max: number;
  percent_default: number;
  english: boolean;
  promo: PromoOptions;
  triggers: Array<{
    key: Trigger;
    title: string;
    min: number;
    days_max: number;
    percent: boolean;
    fixed: boolean;
    tariff: boolean;
    autorenew: boolean;
    connections: boolean;
    catch_up: boolean;
    minutes: boolean;
  }>;
};

export type Options = {
  bot: boolean;
  bot_username: string | null;
  bots: BotRef[];
  mail: { ready: boolean; reason: string | null; site?: boolean };
  sections: Array<{ key: Section; title: string; available: boolean }>;
  tariffs: Array<{ id: number; name: string }>;
  filter: FilterOptions;
  limits: Limits;
  auto: AutoOptions;
  site: SiteSetting;
  disk?: DiskState;
};

export type DiskState = { ready: boolean; max: number; part: number; small: number; hint: string | null };

export const AUTO_ROOT = `${ROOT}/auto`;

export const TEMPLATES_ROOT = `${ROOT}/templates`;

export const SITE_ROOT = `${ROOT}/site`;

export type RuleStats = { cases: number; unreachable: number; progress: Progress; last_sent_at: string | null };

export type PromoCount = { issued: number; used: number };

export type CatchUp = {
  state: 'running' | 'done' | 'stopped';
  total: number;
  queued: number;
  minutes_left: number;
  started_at: string;
  finished_at: string | null;
};

export type Earlier = { clients: number; minutes: number };

export type Localized = { subject: string | null; text: string; buttons: ButtonSpec[] };

export type RuleSite = { shown: boolean; card: boolean; days: number };

export type RuleMarks = { seen: number; closed: number; clicked: number };

export type Rule = {
  id: number;
  trigger: Trigger;
  amount: number;
  unit: Unit;
  percent: number | null;
  with_autorenew: boolean;
  title: string;
  timing: string;
  channel: Channel;
  subject: string | null;
  text: string;
  image: Image | null;
  poster?: Poster | null;
  buttons: ButtonSpec[];
  en: Localized | null;
  audience: Omit<FilterAudience, 'kind'> | null;
  audience_label: string | null;
  promo: RulePromo | null;
  preset: string | null;
  enabled: boolean;
  notice: string | null;
  sending_notices: string[];
  checked_at: string | null;
  created_at: string;
  updated_at: string;
  site: RuleSite;
  site_marks: RuleMarks;
  stats: RuleStats;
  promo_count: PromoCount;
  catch_up: CatchUp | null;
  problems: Problem[];
};

export type RuleItem = {
  id: number;
  trigger: Trigger;
  amount: number;
  unit: Unit;
  percent: number | null;
  with_autorenew: boolean;
  title: string;
  timing: string;
  channel: Channel;
  preview: string;
  has_image: boolean;
  buttons: number;
  english: boolean;
  audience_label: string | null;
  promo: RulePromo | null;
  site: RuleSite;
  preset: string | null;
  bulk: boolean;
  enabled: boolean;
  notice: string | null;
  stats: RuleStats;
  promo_count: PromoCount;
  catch_up: CatchUp | null;
};

export type AutoReach = { cases: number; recipients: number; stopped: number; emails: number; unsubscribed: number };

export const TRIGGER_HINTS: Record<Trigger, string> = {
  no_subscription: 'Прошло столько времени с регистрации, а подписок у клиента нет — ни пробной, ни платной',
  trial_not_connected: 'Пробный период действует, но с выдачи ни одного подключения. Купившим подписку не пишет. Один раз на пробный период',
  trial_expiring: 'До конца пробного периода осталось столько времени. Тем, кто уже купил подписку, не пишет',
  expiring: 'Подписка действует, до конца осталось столько времени. Пробные — отдельным событием',
  traffic_low: 'У подписки с лимитом израсходована указанная доля трафика. Один раз до сброса или докупки трафика',
  trial_ended: 'Пробный период закончился, оплаченных покупок у клиента нет',
  expired: 'Подписку не продлили, другой действующей нет. Пробные — отдельным событием',
  no_purchase: 'Прошло столько времени с регистрации, оплаченных покупок нет. Пробный период — не покупка',
  lapsed:
    'Действующей подписки нет, ни платной, ни пробной: столько времени прошло с окончания последней, а если её не было — с регистрации. Один раз на каждый перерыв. Перенесённым из старой панели без покупок не пишет',
  not_connected: 'Оплаченная подписка действует, но с покупки ни одного подключения',
  unpaid_order: 'Клиент начал оплату подписки и не оплатил. Пишет по последней попытке и только если после неё оплат не было',
  first_purchase: 'Прошло столько времени с первой оплаченной покупки подписки. Перенесённым из старой панели не пишет',
  idle: 'Подписка действует, но столько времени ни одного подключения. Один раз на каждый перерыв',
  devices_full: 'Подключено столько устройств, сколько позволяет подписка. Только если тариф продаёт дополнительные устройства',
};

export const TRIGGER_WHEN: Record<Trigger, { before: string; after: string; amount: number; unit: Unit }> = {
  no_subscription: { before: 'Через', after: 'после регистрации', amount: 1, unit: 'days' },
  trial_not_connected: { before: 'Через', after: 'после выдачи пробного периода', amount: 3, unit: 'hours' },
  trial_expiring: { before: 'За', after: 'до окончания пробного периода', amount: 6, unit: 'hours' },
  expiring: { before: 'За', after: 'до окончания подписки', amount: 3, unit: 'days' },
  traffic_low: { before: 'Когда израсходовано', after: 'трафика', amount: 0, unit: 'days' },
  trial_ended: { before: 'Через', after: 'после окончания пробного периода', amount: 0, unit: 'days' },
  expired: { before: 'Через', after: 'после окончания подписки', amount: 1, unit: 'days' },
  no_purchase: { before: 'Через', after: 'после регистрации', amount: 3, unit: 'days' },
  lapsed: { before: 'Когда прошло', after: 'без подписки', amount: 30, unit: 'days' },
  not_connected: { before: 'Через', after: 'после покупки', amount: 2, unit: 'days' },
  unpaid_order: { before: 'Через', after: 'после создания счёта', amount: 1, unit: 'hours' },
  first_purchase: { before: 'Через', after: 'после первой покупки', amount: 24, unit: 'hours' },
  idle: { before: 'Когда прошло', after: 'без подключений', amount: 7, unit: 'days' },
  devices_full: { before: '', after: '', amount: 0, unit: 'days' },
};

export function unitWord(n: number, unit: Unit): string {
  switch (unit) {
    case 'minutes':
      return plural(n, 'минуту', 'минуты', 'минут');
    case 'hours':
      return plural(n, 'час', 'часа', 'часов');
    case 'days':
      return plural(n, 'день', 'дня', 'дней');
  }
}

export function timing(trigger: Trigger, amount: number, unit: Unit, percent: number | null): string {
  if (trigger === 'traffic_low') {
    return `когда израсходовано ${percent ?? 80}% трафика`;
  }
  const span = `${amount}${'\u00a0'}${unitWord(amount, unit)}`;
  switch (trigger) {
    case 'expiring':
    case 'trial_expiring':
      return `за ${span} до окончания`;
    case 'expired':
    case 'trial_ended':
      return amount === 0 ? 'сразу после окончания' : `через ${span} после окончания`;
    case 'no_purchase':
    case 'no_subscription':
      return `через ${span} после регистрации`;
    case 'lapsed':
      return `через ${span} без подписки`;
    case 'not_connected':
      return `через ${span} после покупки`;
    case 'trial_not_connected':
      return `через ${span} после выдачи пробного периода`;
    case 'unpaid_order':
      return `через ${span} после создания счёта`;
    case 'first_purchase':
      return `через ${span} после первой покупки`;
    case 'idle':
      return `после ${span} без подключений`;
    case 'devices_full':
      return 'когда заняты все устройства';
  }
}

export type Reach = { recipients: number; stopped: number; emails: number; unsubscribed: number; site: number | null };

export function reachTotal(reach: Reach, channel: Channel): number {
  return channel === 'site' ? (reach.site ?? 0) : (hasBot(channel) ? reach.recipients : 0) + (hasEmail(channel) ? reach.emails : 0);
}

export function conditionsOf(audience: Audience): Conditions {
  switch (audience.kind) {
    case 'filter':
      return fromAudience(audience);
    case 'active':
      return { ...EMPTY, status: 'active' };
    case 'expiring':
      return { ...EMPTY, ends: audience.days };
    case 'expired':
      return { ...EMPTY, status: 'expired' };
    case 'never_connected':
      return { ...EMPTY, status: 'never_connected' };
    case 'trial':
      return { ...EMPTY, status: 'trial' };
    case 'no_subscription':
      return { ...EMPTY, status: 'no_subscription' };
    case 'tariff':
      return { ...EMPTY, tariff: [audience.tariff_id], status: 'active' };
    default:
      return { ...EMPTY };
  }
}

export function isLegacy(audience: Audience): boolean {
  return audience.kind !== 'filter' && audience.kind !== 'all' && audience.kind !== 'list';
}

export function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function count(n: number): string {
  return groupDigits(n);
}

export function clients(n: number): string {
  return `${groupDigits(n)}${' '}${plural(n, 'клиенту', 'клиентам', 'клиентам')}`;
}

export function addresses(n: number): string {
  return `${groupDigits(n)}${' '}${plural(n, 'адрес', 'адреса', 'адресов')}`;
}

export function stopReason(notice: string | null): string {
  return notice ?? 'Остановлена вручную';
}

export function leftText(left: Left, channel: Channel): string {
  const parts = [
    hasBot(channel) && left.recipients > 0 ? `${clients(left.recipients)} в${'\u00a0'}бот` : null,
    hasEmail(channel) && left.emails > 0 ? `письмом на${'\u00a0'}${addresses(left.emails)}` : null,
  ].filter((part): part is string => part !== null);
  return parts.join(' и ');
}

export function reachText(reach: Reach, channel: Channel): string | null {
  const parts = [
    hasBot(channel) && (reach.recipients > 0 || channel === 'bot') ? `${clients(reach.recipients)} в${'\u00a0'}бот` : null,
    hasEmail(channel) && (reach.emails > 0 || channel === 'email') ? `письмом на${'\u00a0'}${addresses(reach.emails)}` : null,
  ].filter((part): part is string => part !== null);
  return parts.length ? parts.join(' и ') : null;
}

export function at(iso: string | null): string {
  if (!iso) {
    return '';
  }
  return `${dateLong(iso)} в${' '}${timeHM(iso)}`;
}

export function eta(channels: ChannelProgress[]): string {
  const seconds = Math.max(
    0,
    ...channels.map((c) => Math.ceil(c.progress.pending / (c.channel === 'email' ? 2 : 25))),
  );
  if (seconds < 60) {
    return 'осталось меньше минуты';
  }
  const minutes = Math.round(seconds / 60);
  return `осталось около ${minutes}${'\u00a0'}мин`;
}

export function done(p: Progress): number {
  return p.sent + p.failed + p.blocked;
}

export function percent(p: Progress): number {
  if (p.total <= 0) {
    return 0;
  }
  return Math.min(100, Math.round((done(p) / p.total) * 100));
}

export type StatusLine = { text: string; tone: 'ink' | 'muted' | 'warn' | 'ok' };

export function statusLine(b: {
  status: Status;
  send_at: string | null;
  finished_at: string | null;
  started_at: string | null;
  progress: Progress;
  notice: string | null;
  mail_notice: string | null;
  site: SiteView | number | null;
}): StatusLine {
  switch (b.status) {
    case 'draft':
      return { text: 'Черновик', tone: 'muted' };
    case 'scheduled':
      return { text: `Запланирована на ${at(b.send_at)}`, tone: 'ink' };
    case 'sending':
      return {
        text: b.progress.total > 0 ? `Идёт отправка: ${count(done(b.progress))} из ${count(b.progress.total)}` : 'Готовится к отправке',
        tone: b.notice || b.mail_notice ? 'warn' : 'ink',
      };
    case 'done':
      if (b.progress.total > 0) {
        return { text: `Отправлена ${at(b.finished_at)}`, tone: 'ok' };
      }
      return (typeof b.site === 'number' ? b.site : (b.site?.total ?? 0)) > 0
        ? { text: `Опубликована ${at(b.finished_at)}`, tone: 'ok' }
        : { text: 'Получателей не нашлось', tone: 'muted' };
    case 'canceled':
      return { text: `Остановлена ${at(b.finished_at)}`, tone: 'warn' };
  }
}

export function outcome(p: Progress, kind: Channel | Lane = 'bot'): string {
  const parts = [`${kind === 'bot' ? 'доставлено' : 'отправлено'} ${count(p.sent)}`];
  if (p.failed > 0) {
    parts.push(`не${' '}доставлено ${count(p.failed)}`);
  }
  if (p.blocked > 0) {
    parts.push(`бот остановлен у${' '}${count(p.blocked)}`);
  }
  if (p.skipped > 0) {
    parts.push(`не${' '}отправлено ${count(p.skipped)}`);
  }
  return parts.join(' · ');
}

export function imageUrl(id: number): string {
  return `${BASE}/images/${id}`;
}

export function posterUrl(id: number): string {
  return `${BASE}/images/${id}/poster`;
}

export function coverUrl(poster: Poster): string {
  return `/api/public/m/broadcast/posters/${encodeURIComponent(poster.key)}`;
}

export function isVideo(image: Image | null | undefined): boolean {
  return image?.kind === 'video';
}

export function videoProblem(channel: Channel, image: Image | null): string | null {
  if (!image || !isVideo(image)) {
    return null;
  }
  if (image.missing) {
    return 'Файл ролика пропал с диска панели. Загрузите ролик заново.';
  }
  if (channel === 'site') {
    return image.telegram ? 'Для показа только на сайте загрузите MP4 с компьютера. У видео из Telegram на сайте доступна только обложка.' : null;
  }
  if (!hasBot(channel)) {
    return 'Для отправки только на почту уберите видео или загрузите картинку.';
  }
  return image.disk ? 'Этот ролик можно показать только на сайте. Для бота загрузите файл поменьше или добавьте видео через Telegram.' : null;
}

export function localInput(date: Date): string {
  const pad = (n: number) => n.toString().padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

export function zoneLabel(): string {
  const minutes = -new Date().getTimezoneOffset();
  const sign = minutes >= 0 ? '+' : '−';
  const abs = Math.abs(minutes);
  const hours = Math.floor(abs / 60);
  const rest = abs % 60;
  return `UTC${sign}${hours}${rest ? `:${rest.toString().padStart(2, '0')}` : ''}`;
}
