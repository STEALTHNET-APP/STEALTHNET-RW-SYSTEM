import { count, NBSP, plural, timeHM } from '../../lib/format';
import { minutesSince, spanText } from '../home/model';

export type Trouble = { kind: 'attack' | 'cpu' | 'steal' | 'memory' | 'disk'; since: string; value: number; usual: number | null; signs: Sign[] };
export type Sign = 'cookies' | 'queue' | 'drops' | 'conntrack';

export type Reading = {
  at: string;
  cpu: number | null;
  steal: number | null;
  mem_used: number | null;
  mem_total: number | null;
  disk_used: number | null;
  disk_total: number | null;
  rx: number | null;
  tx: number | null;
  rx_peak: number | null;
  tx_peak: number | null;
  packets: number | null;
  lost: number | null;
  tcp: number | null;
  conntrack: number | null;
  conntrack_max: number | null;
  uptime: number | null;
};

export type ServerSystem = { os: string | null; kernel: string | null; arch: string | null; cores: number | null; agent: string | null };

export type Limits = { offline: number; cpu: number; steal: number; memory: number; disk: number; ratio: number; packets: number };

export type ServerView = {
  id: number;
  name: string;
  node: string | null;
  node_name: string | null;
  state: 'waiting' | 'ok' | 'lost' | 'revoked';
  lost_since: string | null;
  enrolled: boolean;
  code_until: string | null;
  muted: boolean;
  troubles: Trouble[];
  system: ServerSystem | null;
  last: Reading | null;
  line: Array<number | null>;
  limits: Partial<Limits>;
  ports: number[];
  node_ports: number[];
};

export type ServersStatus = {
  now: string;
  address: string | null;
  ready: boolean;
  agent: string;
  quality: boolean;
  limits: Limits;
  servers: ServerView[];
};

export type NodeChoice = { uuid: string; name: string; country: string };

export type Install = { id: number; command: string; expires_at: string };

export type DaySeries = {
  from: string;
  step: number;
  cpu: Array<number | null>;
  cpu_peak: Array<number | null>;
  steal: Array<number | null>;
  memory: Array<number | null>;
  rx: Array<number | null>;
  tx: Array<number | null>;
  rx_peak: Array<number | null>;
  packets: Array<number | null>;
  spans: Array<{ kind: 'attack' | 'lost'; from: string; to: string | null }>;
};

export type Tone = 'ok' | 'bad' | 'warn' | 'muted';

const GB = 1024 ** 3;

function decimal(value: number): string {
  return value.toFixed(1).replace('.', ',');
}

function short(value: number): string {
  return value < 10 && Math.round(value * 10) % 10 !== 0 ? decimal(value) : String(Math.round(value));
}

export function speedParts(bytes: number): [string, string] {
  const mbit = (bytes * 8) / 1e6;
  return mbit >= 1000 ? [decimal(mbit / 1000), 'Гбит/с'] : [short(mbit), 'Мбит/с'];
}

export function speed(bytes: number): string {
  const [value, unit] = speedParts(bytes);
  return `${value}${NBSP}${unit}`;
}

export function speedPair(rx: number, tx: number): string {
  const unit = (Math.max(rx, tx) * 8) / 1e6 >= 1000 ? 1000 : 1;
  const show = (bytes: number) => (unit === 1000 ? decimal((bytes * 8) / 1e9) : short((bytes * 8) / 1e6));
  return `↓${NBSP}${show(rx)} ↑${NBSP}${show(tx)}${NBSP}${unit === 1000 ? 'Гбит/с' : 'Мбит/с'}`;
}

export function percent(value: number): string {
  return `${Math.round(value)}${NBSP}%`;
}

export function packetsText(value: number): string {
  if (value >= 1_000_000) {
    return `${decimal(value / 1_000_000)}${NBSP}млн`;
  }
  if (value >= 1000) {
    return `${short(value / 1000)}${NBSP}тыс.`;
  }
  return String(Math.round(value));
}

export function gigabytes(used: number, total: number): string {
  const show = (bytes: number) => (total >= 20 * GB ? String(Math.round(bytes / GB)) : decimal(bytes / GB).replace(',0', ''));
  return `${show(used)} из ${show(total)}${NBSP}ГБ`;
}

export function share(used: number | null, total: number | null): number | null {
  return used === null || !total ? null : (used / total) * 100;
}

const ORDER: Record<Trouble['kind'], number> = { attack: 0, memory: 1, disk: 2, cpu: 3, steal: 4 };

export function worst(server: ServerView): Trouble | null {
  return [...server.troubles].sort((a, b) => ORDER[a.kind] - ORDER[b.kind])[0] ?? null;
}

export function troubleText(trouble: Trouble): string {
  switch (trouble.kind) {
    case 'attack':
      return `${packetsText(trouble.value)} пакетов/с${trouble.usual === null ? '' : `, обычно ${packetsText(trouble.usual)}`}`;
    case 'cpu':
      return `процессор занят на ${percent(trouble.value)}`;
    case 'steal':
      return `хостер забирает ${percent(trouble.value)} процессора`;
    case 'memory':
      return `память занята на ${percent(trouble.value)}`;
    case 'disk':
      return `диск заполнен на ${percent(trouble.value)}`;
  }
}

export type StateText = { text: string; note: string; tone: Tone };

export function stateOf(server: ServerView, now = Date.now()): StateText {
  if (server.state === 'waiting' && server.enrolled) {
    return { text: 'ждёт первых данных', note: 'агент установлен', tone: 'muted' };
  }
  if (server.state === 'waiting' || server.state === 'revoked') {
    const until = server.code_until ? Date.parse(server.code_until) : 0;
    const note = until > now ? `команда действует до ${timeHM(server.code_until)}` : 'нужна новая команда установки';
    return { text: server.state === 'waiting' ? 'ждёт установки' : 'доступ отозван', note, tone: 'muted' };
  }
  if (server.state === 'lost') {
    const minutes = minutesSince(server.lost_since, now);
    return { text: minutes === null ? 'не на связи' : `не на связи ${spanText(minutes)}`, note: server.last ? `последние данные в ${timeHM(server.last.at)}` : '', tone: 'bad' };
  }
  const trouble = worst(server);
  if (trouble?.kind === 'attack') {
    const minutes = minutesSince(trouble.since, now) ?? 0;
    return { text: `под атакой ${spanText(Math.max(1, minutes))}`, note: troubleText(trouble), tone: 'bad' };
  }
  if (trouble) {
    return { text: 'на связи', note: troubleText(trouble), tone: 'warn' };
  }
  return { text: 'на связи', note: server.last?.uptime ? `без перезагрузки ${daysText(server.last.uptime)}` : '', tone: 'ok' };
}

export function daysText(seconds: number): string {
  const days = Math.floor(seconds / 86_400);
  return days > 0 ? count(days, 'день', 'дня', 'дней') : spanText(Math.floor(seconds / 60));
}

export function placeOf(server: ServerView): string {
  if (!server.node) {
    return 'свой сервер';
  }
  return !server.node_name || server.node_name === server.name ? 'нода Remnawave' : `нода ${server.node_name}`;
}

export function summaryText(status: ServersStatus | null): string {
  if (!status) {
    return 'Загружаем серверы…';
  }
  const { servers } = status;
  if (servers.length === 0) {
    return 'Серверов пока нет';
  }
  const live = servers.filter((s) => s.state === 'ok' || s.state === 'lost');
  const ok = live.filter((s) => s.state === 'ok').length;
  const attacked = servers.filter((s) => s.troubles.some((t) => t.kind === 'attack')).length;
  const strained = servers.filter((s) => s.state === 'ok' && s.troubles.some((t) => t.kind !== 'attack')).length;
  const waiting = servers.filter((s) => s.state === 'waiting' && !s.enrolled).length;
  const parts = [live.length === 0 ? null : `${ok} из ${live.length} ${plural(live.length, 'сервера', 'серверов', 'серверов')} на связи`];
  if (attacked) {
    parts.push(`${attacked} под атакой`);
  }
  if (strained) {
    parts.push(`${strained} ${plural(strained, 'перегружен', 'перегружены', 'перегружены')}`);
  }
  if (waiting) {
    parts.push(`${waiting} ${plural(waiting, 'ждёт', 'ждут', 'ждут')} установки`);
  }
  return parts.filter(Boolean).join(' · ');
}

const SIGNS: Record<Sign, string> = {
  cookies: 'сервер отбивает поддельные подключения (SYN cookies)',
  queue: 'очередь подключений переполнена',
  drops: 'сетевая карта теряет пакеты',
  conntrack: 'таблица соединений почти заполнена',
};

export function signsText(signs: Sign[]): string {
  return signs.map((s) => SIGNS[s]).join(', ');
}

export function urgency(server: ServerView): number {
  if (server.troubles.some((t) => t.kind === 'attack')) {
    return 0;
  }
  if (server.state === 'lost') {
    return 1;
  }
  if (server.state === 'ok' && server.troubles.length) {
    return 2;
  }
  return server.state === 'ok' ? 3 : 4;
}

export function ordered(servers: ServerView[]): ServerView[] {
  return [...servers].sort((a, b) => urgency(a) - urgency(b) || a.name.localeCompare(b.name, 'ru'));
}

export const REMOVE_COMMAND =
  'systemctl disable --now stealthnet-agent; rm -rf /etc/systemd/system/stealthnet-agent.service /usr/local/bin/stealthnet-agent /etc/stealthnet-agent; systemctl daemon-reload';

export function updateCommand(address: string): string {
  return `curl -fsSL ${address}/api/public/m/servers/install | sh`;
}

export function installText(install: Install, again: boolean): string {
  const until = timeHM(install.expires_at);
  return again
    ? `Переустановка: выполните команду на сервере от имени root до ${until}. Прежний токен перестанет действовать, история сохранится.`
    : `Выполните команду на сервере от имени root до ${until}. Код в ней одноразовый.`;
}

type LimitField = { key: keyof Limits; label: string; min: number; max: number };

export const limitFields: LimitField[] = [
  { key: 'offline', label: 'Не на связи, минут', min: 2, max: 1440 },
  { key: 'cpu', label: 'Процессор занят, %', min: 1, max: 100 },
  { key: 'steal', label: 'Steal, %', min: 1, max: 100 },
  { key: 'memory', label: 'Память занята, %', min: 1, max: 100 },
  { key: 'disk', label: 'Диск заполнен, %', min: 1, max: 100 },
  { key: 'ratio', label: 'Атака: во сколько раз больше обычного', min: 2, max: 100 },
  { key: 'packets', label: 'Атака: не меньше пакетов в секунду', min: 1000, max: 100_000_000 },
];

export function limitsFrom(values: Record<string, string>): Partial<Limits> | string {
  const out: Partial<Limits> = {};
  for (const field of limitFields) {
    const raw = (values[field.key] ?? '').replace(/[\s\u00a0]/g, '');
    if (raw === '') {
      continue;
    }
    const value = /^\d+$/.test(raw) ? Number(raw) : NaN;
    if (Number.isNaN(value) || (value !== 0 && (value < field.min || value > field.max))) {
      return `${field.label}: от ${field.min} до ${field.max} или 0`;
    }
    out[field.key] = value;
  }
  return out;
}
