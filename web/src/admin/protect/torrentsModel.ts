import { count, dateLong, dateTime, NBSP, plural, timeHM } from '../../lib/format';
import type { Person } from '../home/model';

export const TORRENTS = '/api/admin/m/torrents';
export const PLUGIN_DOCS = 'https://docs.rw/learn/node-plugins';
export const REPORTS_MAX = 1000;
export const HOURS_MAX = 720;

export type AddressState = 'blocked' | 'over' | 'lifted' | 'never';

export type TorrentAddress = { address: string; state: AddressState; until: string | null; last_at: string };

export type TorrentClient = {
  client_id: number;
  client: Person | null;
  reports: number;
  last_at: string | null;
  nodes: Array<{ uuid: string; name: string }>;
  blocked: boolean;
  addresses: TorrentAddress[];
  paused: { id: number; until: string | null } | null;
};

export type TorrentPage = { items: TorrentClient[]; total: number; next: number | null; days: number };

export type Trouble = 'no_plugin' | 'blocker_off' | 'unknown' | 'offline' | 'old_node' | 'old_xray' | 'old_kernel' | 'no_sniffing';

export type PluginNode = { uuid: string; name: string; plugin: string | null; trouble: Trouble | null; version: string | null };

export type PluginNodes = { supported: boolean; nodes: PluginNode[] };

export type WarnRule = { on: boolean; reports: number; days: number; since: string | null };

export type RestrictRule = WarnRule & { hours: number };

export type Measures = { warn: WarnRule; restrict: RestrictRule };

export type TorrentSummary = {
  days: number;
  measures: Measures;
  over: { warn: number; restrict: number };
  restricted: number;
  alert: { on: boolean; ready: boolean };
  poll: { at: string; ok: boolean; supported: boolean } | null;
};

export type MeasureKind = keyof Measures;

export type Threshold = { reports: number; days: number; hours: number };

export const TORRENTS_LEAD =
  `Отчёты плагина Torrent Blocker из Remnawave: у кого из клиентов ноды заметили торренты. Плагин узнаёт примерно 10–30${NBSP}% такого трафика, поэтому пустой список ещё не значит, что торрентов нет.`;

export function spans(keep: number): number[] {
  return [1, 7, keep].filter((days, at, all) => days <= keep && all.indexOf(days) === at);
}

export function spanText(days: number): string {
  return days === 1 ? 'Сутки' : count(days, 'день', 'дня', 'дней');
}

export function overText(days: number): string {
  return days === 1 ? 'за сутки' : `за ${count(days, 'день', 'дня', 'дней')}`;
}

export function reportsText(reports: number): string {
  return reports === 0 ? 'нет отчётов' : count(reports, 'отчёт', 'отчёта', 'отчётов');
}

function lower(text: string): string {
  return text.charAt(0).toLowerCase() + text.slice(1);
}

export function lastText(at: string | null): string | null {
  return at ? `последний ${lower(dateTime(at))}` : null;
}

export function untilText(until: string, now = Date.now()): string {
  const date = new Date(until);
  const today = new Date(now);
  const midnight = (value: Date) => new Date(value.getFullYear(), value.getMonth(), value.getDate()).getTime();
  const ahead = Math.round((midnight(date) - midnight(today)) / 86_400_000);
  if (ahead === 0) {
    return timeHM(until);
  }
  return ahead === 1 ? `завтра, ${timeHM(until)}` : `${dateLong(until)}, ${timeHM(until)}`;
}

export function addressText(address: TorrentAddress, now = Date.now()): string {
  switch (address.state) {
    case 'blocked':
      return address.until ? `заблокирован до ${untilText(address.until, now)}` : 'заблокирован до перезапуска ноды';
    case 'over':
      return 'блокировка закончилась';
    case 'lifted':
      return 'блокировка снята';
    default:
      return 'плагин не блокирует, только сообщает';
  }
}

export function pausedText(paused: { until: string | null }, now = Date.now()): string {
  return paused.until ? `подписка выключена до ${untilText(paused.until, now)}` : 'подписка выключена';
}

const NODES_SHOWN = 4;

export function nodesText(nodes: Array<{ name: string }>): string {
  const names = nodes.map((node) => node.name);
  if (names.length <= NODES_SHOWN) {
    return names.join(', ');
  }
  return `${names.slice(0, NODES_SHOWN - 1).join(', ')} и ещё ${names.length - NODES_SHOWN + 1}`;
}

export function emptyText(summary: TorrentSummary | null, days: number): string {
  if (summary && !summary.poll) {
    return 'Отчётов пока нет. Панель спрашивает их у Remnawave каждые 5 минут';
  }
  return `Отчётов о торрентах ${overText(days)} нет`;
}

export function pollTrouble(summary: TorrentSummary | null): string | null {
  const poll = summary?.poll;
  if (!poll || poll.ok) {
    return null;
  }
  return `Remnawave не ответила на проверку: ${lower(dateTime(poll.at))}. Новые отчёты появятся, когда она снова заработает`;
}

export const OLD_REMNAWAVE =
  'Эта Remnawave не умеет плагины нод: они появились в версии 2.7.0. Обновите Remnawave и ноды, и отчёты появятся сами. До этого модуль ничего не делает.';

type TroubleText = { title: string; note: string; steps: string[] | null };

const SERVER_STEP =
  'На сервере ноды в docker-compose.yml нужна строка cap_add с NET_ADMIN, а в системе — nftables и ядро Linux 5.7 или новее. Без NET_ADMIN нода молча ничего не блокирует, проверить это из панели нельзя.';

const UPDATE_STEP = 'На сервере ноды в папке с docker-compose.yml выполните docker compose pull, потом docker compose up -d.';

export function troubleText(node: PluginNode): TroubleText | null {
  const plugin = node.plugin ? `«${node.plugin}»` : 'плагин';
  const now = node.version ? `Сейчас ${node.version}, ` : '';
  switch (node.trouble) {
    case null:
      return null;
    case 'no_plugin':
      return {
        title: 'Нет плагина',
        note: 'Создайте плагин в Remnawave и назначьте его ноде',
        steps: [
          'В Remnawave откройте «Ноды → Плагины» и создайте плагин или откройте готовый.',
          'В блоке torrentBlocker поставьте "enabled": true и сохраните.',
          `Откройте ноду «${node.name}», в поле «Плагин» выберите его и сохраните.`,
          SERVER_STEP,
        ],
      };
    case 'blocker_off':
      return {
        title: 'Torrent Blocker выключен',
        note: `Плагин ${plugin} назначен, но блокировка торрентов в нём не включена`,
        steps: [
          `В Remnawave откройте «Ноды → Плагины», там — ${plugin}.`,
          'В блоке torrentBlocker поставьте "enabled": true и сохраните.',
          SERVER_STEP,
        ],
      };
    case 'unknown':
      return {
        title: 'Проверить не удалось',
        note: `Remnawave не отдала настройки плагина${node.plugin ? ` ${plugin}` : ''}`,
        steps: [
          'Откройте «Торренты» ещё раз через минуту: Remnawave могла не успеть ответить.',
          `Включён ли Torrent Blocker, видно в Remnawave: «Ноды → Плагины», там — ${plugin}, в блоке torrentBlocker должно стоять "enabled": true.`,
          'Если так каждый раз, проверьте права API-токена панели в Remnawave: ему нужно чтение node-plugins.',
        ],
      };
    case 'offline':
      return { title: 'Не в сети', note: 'Плагин включён, но нода не отвечает Remnawave', steps: null };
    case 'old_node':
      return {
        title: 'Старая версия ноды',
        note: `${now}плагинам нужна 2.7.0 или новее`,
        steps: [UPDATE_STEP, 'Сама Remnawave тоже должна быть не старше 2.7.0.'],
      };
    case 'old_xray':
      return {
        title: 'Старая версия Xray',
        note: `${now}для Torrent Blocker нужна 26.3.27 или новее`,
        steps: [UPDATE_STEP, 'Если к ноде подключён свой файл Xray, замените его на свежий.'],
      };
    case 'old_kernel':
      return {
        title: 'Старое ядро Linux',
        note: `${now}плагинам нужно 5.7 или новее`,
        steps: ['Обновите систему на сервере ноды и перезагрузите его. На ядре старше 5.7 плагин не работает.'],
      };
    default:
      return {
        title: 'Не включён sniffing',
        note: 'Без него нода не узнаёт торренты',
        steps: [
          'В Remnawave откройте «Профили» и профиль этой ноды.',
          'В каждом инбаунде добавьте "sniffing": {"enabled": true, "destOverride": ["http", "tls", "quic"]} и сохраните.',
        ],
      };
  }
}

export function nodesLead(nodes: PluginNode[]): string {
  if (nodes.length === 0) {
    return 'В Remnawave нет включённых нод';
  }
  const tail = 'Включается в Remnawave, панель его настройки не меняет';
  const working = nodes.filter((node) => !node.trouble).length;
  const unknown = nodes.filter((node) => node.trouble === 'unknown').length;
  if (unknown && !working) {
    return `Проверить плагин не удалось${unknown === nodes.length ? '' : ` на ${unknown} из ${nodes.length}`}. ${tail}`;
  }
  const where = working === nodes.length ? 'на всех нодах' : `на ${working} из ${nodes.length}`;
  const rest = unknown ? `, ещё на ${unknown} проверить не удалось` : '';
  return `Плагин работает ${where}${rest}. ${tail}`;
}

function afterText(rule: { reports: number; days: number }): string {
  return `После ${rule.reports}${NBSP}${plural(rule.reports, 'отчёта', 'отчётов', 'отчётов')} ${overText(rule.days)}`;
}

function sinceText(since: string | null): string {
  return since ? ` Считаются отчёты с ${dateLong(since)}, ${timeHM(since)}.` : '';
}

const clients = (n: number) => count(n, 'клиент', 'клиента', 'клиентов');

export function warnText(summary: TorrentSummary): string {
  const rule = summary.measures.warn;
  const head = `${afterText(rule)}, в бот или на почту.`;
  if (rule.on) {
    return `${head}${sinceText(rule.since)}`;
  }
  const n = summary.over.warn;
  return n === 0 ? `${head} Сейчас не получил бы никто` : `${head} Сейчас ${plural(n, 'получил', 'получили', 'получили')} бы ${clients(n)}`;
}

export function restrictText(summary: TorrentSummary): string {
  const rule = summary.measures.restrict;
  const head = `${afterText(rule)}, на ${count(rule.hours, 'час', 'часа', 'часов')}.`;
  if (rule.on) {
    const off = summary.restricted > 0 ? ` Сейчас выключено: ${count(summary.restricted, 'подписка', 'подписки', 'подписок')}.` : '';
    return `${head}${sinceText(rule.since)}${off}`;
  }
  const n = summary.over.restrict;
  return n === 0 ? `${head} Сейчас под меру не попал бы никто` : `${head} Сейчас под меру ${plural(n, 'попал', 'попали', 'попали')} бы ${clients(n)}`;
}

export function measuresLead(summary: TorrentSummary): string {
  const { warn, restrict } = summary.measures;
  const on = [warn.on ? 'пишет клиентам' : null, restrict.on ? 'выключает подписки' : null, summary.alert.on ? 'пишет администраторам' : null].filter(Boolean);
  if (on.length === 0) {
    return 'Сейчас панель только показывает список и клиентов не трогает';
  }
  const text = on.length > 1 ? `${on.slice(0, -1).join(', ')} и ${on[on.length - 1]}` : on[0];
  return warn.on || restrict.on ? `Сейчас панель ${text}` : `Сейчас панель ${text}, а клиентов не трогает`;
}

export function turnOnText(kind: MeasureKind, summary: TorrentSummary): string {
  const rule = summary.measures[kind];
  const n = summary.over[kind];
  const past = rule.days === 1 ? 'за последние сутки' : `за последние ${count(rule.days, 'день', 'дня', 'дней')}`;
  if (kind === 'warn') {
    const who = n === 0 ? 'сообщение не получил бы никто' : `сообщение ${plural(n, 'получил', 'получили', 'получили')} бы ${clients(n)}`;
    return `По отчётам ${past} ${who}. Считаться будут только новые отчёты, прямо сейчас никто ничего не получит.`;
  }
  const who = n === 0 ? 'под меру не попал бы никто' : `под меру ${plural(n, 'попал', 'попали', 'попали')} бы ${clients(n)}`;
  return `По отчётам ${past} ${who}. Считаться будут только новые отчёты, прямо сейчас ни одна подписка не выключится.`;
}

export function turnOffText(summary: TorrentSummary): string {
  const n = summary.restricted;
  return `${count(n, 'подписка', 'подписки', 'подписок')}, ${plural(n, 'выключенная', 'выключенные', 'выключенных')} за торренты, снова ${plural(n, 'заработает', 'заработают', 'заработают')} через пару минут.`;
}

export function previewText(kind: MeasureKind, n: number): string {
  if (n === 0) {
    return 'Сейчас столько отчётов нет ни у кого';
  }
  const who = clients(n);
  return kind === 'warn' ? `Сейчас ${plural(n, 'получил', 'получили', 'получили')} бы ${who}` : `Сейчас под меру ${plural(n, 'попал', 'попали', 'попали')} бы ${who}`;
}

export function thresholdOf(text: string): number | null {
  return /^\d{1,6}$/.test(text.trim()) ? Number(text.trim()) : null;
}

export function thresholdProblem(kind: MeasureKind, value: { reports: number | null; days: number | null; hours: number | null }, keep: number): string | null {
  if (value.reports === null || value.reports < 1 || value.reports > REPORTS_MAX) {
    return `Число отчётов — от 1 до ${REPORTS_MAX}`;
  }
  if (value.days === null || value.days < 1 || value.days > keep) {
    return `Срок — от 1 до ${count(keep, 'дня', 'дней', 'дней')}: дольше панель отчёты не хранит`;
  }
  if (kind === 'restrict' && (value.hours === null || value.hours < 1 || value.hours > HOURS_MAX)) {
    return `Выключить можно на срок от 1 до ${HOURS_MAX} часов`;
  }
  return null;
}

export function measuresBody(measures: Measures, change: { warn?: Partial<WarnRule>; restrict?: Partial<RestrictRule> }) {
  const warn = { ...measures.warn, ...change.warn };
  const restrict = { ...measures.restrict, ...change.restrict };
  return {
    warn: { on: warn.on, reports: warn.reports, days: warn.days },
    restrict: { on: restrict.on, reports: restrict.reports, days: restrict.days, hours: restrict.hours },
  };
}

export function unblockedText(n: number): string {
  return n === 1 ? 'Блокировка снята' : `Блокировка снята с ${count(n, 'адреса', 'адресов', 'адресов')}`;
}

export function unblockAsk(item: TorrentClient): string {
  const blocked = item.addresses.filter((address) => address.state === 'blocked');
  const only = blocked.length === 1 ? blocked[0] : undefined;
  return only ? `Снять блокировку с адреса ${only.address}?` : `Снять блокировку с ${count(blocked.length, 'адреса', 'адресов', 'адресов')}?`;
}

export const ADDRESSES_SHOWN = 3;

export function shownAddresses(addresses: TorrentAddress[], open: boolean): TorrentAddress[] {
  return open || addresses.length <= ADDRESSES_SHOWN ? addresses : addresses.slice(0, ADDRESSES_SHOWN - 1);
}

export function hiddenText(addresses: TorrentAddress[]): string {
  return `ещё ${count(addresses.length - ADDRESSES_SHOWN + 1, 'адрес', 'адреса', 'адресов')}`;
}
