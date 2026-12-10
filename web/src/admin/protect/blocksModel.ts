import { count, dateLong, dateTime, NBSP, plural, timeHM } from '../../lib/format';
import { personName, type Person } from '../home/model';

export const BLOCKS = '/api/admin/m/blocks';
export const REASON_MAX = 300;
export const HWID_MAX = 256;

export type Sources = { history: boolean; torrents: boolean; covered: number };

export type Block = {
  id: number;
  address: string;
  reason: string;
  by: string | null;
  created_at: string;
  until: string | null;
  nodes: string[] | null;
  clients: number | null;
};

export type BlockList = { items: Block[]; sources: Sources; sent?: boolean };

export type BlockNode = {
  uuid: string;
  name: string;
  connected: boolean;
  trouble: 'old_node' | 'old_kernel' | null;
  version: string | null;
  synced_at: string | null;
};

export type BlockNodes = { supported: boolean; nodes: BlockNode[] };

export type Seen = { client_id: number; client: Person | null; seen_at: string };

export type AddressCheck = {
  address: string | null;
  refusal: string | null;
  kind: 'unknown' | 'home' | 'mobile' | 'hosting' | 'cdn' | 'private';
  clients: number;
  people: Seen[];
  sources: Sources;
  days: number;
};

export type BlockBody = { address: string; reason: string; hours: number | null; nodes: string[] | null };

export type DeviceAction = 'notify' | 'unlink' | 'disable';

export type Holder = {
  client_id: number;
  client: Person | null;
  present: boolean;
  state: 'new' | 'done' | 'off' | 'lifted' | 'failed';
  times: number;
  last_at: string;
  note: string | null;
};

export type BannedDevice = {
  id: number;
  hwid: string;
  title: string;
  action: DeviceAction;
  reason: string;
  by: string | null;
  created_at: string;
  checked_at: string | null;
  holders: Holder[];
};

export type DeviceList = { items: BannedDevice[]; alert: { on: boolean; ready: boolean } };

export type ClientDevice = { subscription_id: number; hwid: string; title: string; added_at: string };

export type DeviceCheck = {
  title: string | null;
  owners: Array<{ client_id: number; client: Person | null }>;
  strangers: number;
  listed: boolean;
};

export type DeviceBody = { hwid: string; action: DeviceAction; reason: string };

export type Term = 'hour' | 'day' | 'week' | 'month' | 'forever';

export const TERMS: Array<[Term, string, number | null]> = [
  ['hour', '1 час', 1],
  ['day', 'Сутки', 24],
  ['week', '7 дней', 168],
  ['month', '30 дней', 720],
  ['forever', 'Без срока', null],
];

export function termHours(term: Term): number | null {
  return TERMS.find(([key]) => key === term)?.[2] ?? null;
}

export const ACTIONS: Array<[DeviceAction, string]> = [
  ['notify', 'Только сообщить'],
  ['unlink', 'Отвязать'],
  ['disable', 'Выключить подписку'],
];

export function actionText(action: DeviceAction): string {
  return ACTIONS.find(([key]) => key === action)?.[1] ?? action;
}

const clients = (n: number) => count(n, 'клиент', 'клиента', 'клиентов');

const ofClients = (n: number) => count(n, 'клиента', 'клиентов', 'клиентов');

function lower(text: string): string {
  return /^[А-ЯЁ]/.test(text) ? text.charAt(0).toLowerCase() + text.slice(1) : text;
}

function lowerDate(at: string): string {
  return lower(dateTime(at));
}

export function liveText(n: number): string {
  return `${n}${NBSP}${plural(n, 'действует', 'действуют', 'действуют')}`;
}

export function authorText(by: string | null, at: string): string {
  const when = lowerDate(at).split(', ')[0];
  return [by, when].filter(Boolean).join(' · ');
}

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

export function leftText(until: string, now = Date.now()): string {
  const left = new Date(until).getTime() - now;
  if (left < MINUTE) {
    return 'меньше минуты';
  }
  const minutes = Math.ceil(left / MINUTE);
  if (minutes < 60) {
    return `ещё ${count(minutes, 'минута', 'минуты', 'минут')}`;
  }
  const hours = Math.round(left / HOUR);
  return hours < 48 ? `ещё ${count(hours, 'час', 'часа', 'часов')}` : `ещё ${count(Math.round(left / DAY), 'день', 'дня', 'дней')}`;
}

export function termText(until: string | null, now = Date.now()): { main: string; note: string } {
  return until ? { main: `До ${dateLong(until)}, ${timeHM(until)}`, note: leftText(until, now) } : { main: 'Без срока', note: 'пока не снимете' };
}

function shortList(names: string[]): string {
  return names.length > 3 ? `${names.slice(0, 2).join(', ')} и ещё ${names.length - 2}` : names.join(', ');
}

export function placeText(block: Pick<Block, 'nodes'>, nodes: BlockNode[] | null): string {
  if (!block.nodes) {
    return 'Все ноды';
  }
  if (!nodes) {
    return count(block.nodes.length, 'нода', 'ноды', 'нод');
  }
  const wanted = block.nodes;
  const names = nodes.filter((node) => wanted.includes(node.uuid)).map((node) => node.name);
  return names.length ? shortList(names) : 'Этих нод больше нет в Remnawave';
}

export function waitingText(block: Pick<Block, 'nodes' | 'created_at'>, nodes: BlockNode[] | null): string | null {
  const here = (nodes ?? []).filter((node) => !block.nodes || block.nodes.includes(node.uuid));
  const names = (list: BlockNode[]) => shortList(list.map((node) => node.name));
  const offline = here.filter((node) => !node.connected);
  if (offline.length) {
    return `${names(offline)} не в сети, отправим, когда ${offline.length === 1 ? 'вернётся' : 'вернутся'}`;
  }
  const old = here.filter((node) => node.trouble);
  if (old.length) {
    return `${names(old)}: ${old.every((node) => node.trouble === 'old_kernel') ? 'нужно ядро Linux 5.7 или новее' : 'нужна нода 2.7.0 или новее'}`;
  }
  const created = new Date(block.created_at).getTime();
  const late = here.filter((node) => !node.synced_at || new Date(node.synced_at).getTime() < created);
  return late.length ? `${names(late)}: ещё не отправлено` : null;
}

export function clientsText(n: number | null, sources: Sources): string {
  if (n === null || (n === 0 && sources.covered < 1)) {
    return 'Неизвестно';
  }
  return n === 0 ? 'Никого' : clients(n);
}

function peopleText(check: AddressCheck): string {
  const shown = check.people.map((person) => `${personName(person.client, person.client_id)} (${lowerDate(person.seen_at)})`);
  const rest = check.clients - shown.length;
  if (rest > 0) {
    return `${shown.join(', ')} и ещё ${rest}`;
  }
  return shown.length > 1 ? `${shown.slice(0, -1).join(', ')} и ${shown[shown.length - 1]}` : shown.join('');
}

export type Hit = { strong: string; rest: string; note: string | null };

export function hitText(check: AddressCheck): Hit {
  const n = check.clients;
  const past = (days: number) => `за ${count(days, 'день', 'дня', 'дней')}`;
  if (n > 0) {
    const who = n === 1 ? 'У клиента' : n === 2 ? 'У обоих' : 'У всех';
    return {
      strong: `Кого заденет: ${clients(n)}`,
      rest: ` ${plural(n, 'заходил', 'заходили', 'заходили')} с этого адреса ${past(check.days)}`,
      note: `${peopleText(check)}. ${who} перестанет работать VPN через этот адрес`,
    };
  }
  if (check.sources.covered > 0) {
    return { strong: 'Никого не заденет:', rest: ` ${past(check.sources.covered)} с этого адреса никто не заходил`, note: null };
  }
  return {
    strong: 'Кого заденет, неизвестно.',
    rest: check.sources.history ? ' «Анти-шаринг» ещё не собрал адреса клиентов хотя бы за сутки' : ' Адреса клиентов собирает модуль «Анти-шаринг», он выключен',
    note: check.sources.torrents ? 'В отчётах о торрентах этого адреса нет' : null,
  };
}

export function kindText(kind: AddressCheck['kind']): string | null {
  if (kind === 'mobile') {
    return 'Это адрес мобильного оператора: с него могут выходить сотни людей';
  }
  if (kind === 'cdn') {
    return 'Это адрес CDN: через него могут идти сразу все клиенты';
  }
  return null;
}

export function looksLikeAddress(text: string): boolean {
  const value = text.trim();
  return /^\d{1,3}(\.\d{1,3}){3}(\/\d{1,3})?$/.test(value) || (/^[0-9a-f:.]{3,45}(\/\d{1,3})?$/i.test(value) && (value.match(/:/g) ?? []).length >= 2);
}

export function doneText(list: BlockList, was: 'block' | 'lift'): string {
  if (list.sent === false) {
    return was === 'block' ? 'Адрес в списке. Ноды получат блокировку, как только Remnawave ответит' : 'Блокировка снята. Ноды узнают об этом, как только Remnawave ответит';
  }
  return was === 'block' ? 'Адрес заблокирован' : 'Блокировка снята';
}

export const OLD_REMNAWAVE = 'Эта Remnawave не умеет блокировать адреса: плагины нод появились в версии 2.7.0. Обновите Remnawave и ноды, и здесь появится кнопка «Заблокировать адрес».';

export const NET_ADMIN = 'На сервере ноды в docker-compose.yml нужна строка cap_add с NET_ADMIN: без неё нода молча никого не блокирует';

export function shortHwid(hwid: string): string {
  return hwid.length <= 12 ? hwid : `${hwid.slice(0, 4)}…${hwid.slice(-4)}`;
}

export function deviceName(title: string | null): string {
  return title || 'Неизвестное устройство';
}

export function hwidText(text: string): string | null {
  const value = text.trim();
  return value && value.length <= HWID_MAX && !/\s/.test(value) ? value : null;
}

const HOLDERS_SHOWN = 3;

export function holdersOf(device: Pick<BannedDevice, 'holders'>): { names: Holder[]; more: number } {
  const now = device.holders.filter((holder) => holder.present);
  return { names: now.slice(0, HOLDERS_SHOWN), more: Math.max(0, now.length - HOLDERS_SHOWN) };
}

export function nobodyText(device: Pick<BannedDevice, 'holders' | 'checked_at'>): string {
  return device.checked_at || device.holders.length ? 'Ни у кого' : 'Ещё не проверяли';
}

export function holdersNote(device: Pick<BannedDevice, 'holders' | 'action' | 'checked_at'>): { text: string; bad: boolean } | null {
  const failed = device.holders.find((holder) => holder.state === 'failed');
  if (failed) {
    const what = device.action === 'disable' ? 'Выключить подписку' : 'Отвязать';
    return { text: `${what} не получилось${failed.note ? `: ${lower(failed.note)}` : ''}`, bad: true };
  }
  const off = device.holders.filter((holder) => holder.state === 'off').length;
  if (off > 0) {
    const text = device.holders.length === 1 ? 'подписка выключена' : `${plural(off, 'выключена', 'выключены', 'выключено')} ${count(off, 'подписка', 'подписки', 'подписок')}`;
    return { text, bad: false };
  }
  if (device.holders.length === 0) {
    return null;
  }
  const only = device.holders.length === 1 ? device.holders[0]?.note : null;
  if (only) {
    return { text: lower(only), bad: false };
  }
  const last = device.holders.reduce((at, holder) => (new Date(holder.last_at) > new Date(at) ? holder.last_at : at), device.holders[0]?.last_at ?? '');
  if (device.holders.some((holder) => holder.present)) {
    return { text: `заметили ${lowerDate(last)}`, bad: false };
  }
  const times = device.holders.reduce((sum, holder) => sum + holder.times, 0);
  return { text: `срабатывало ${count(times, 'раз', 'раза', 'раз')}, последний ${lowerDate(last)}`, bad: false };
}

export function actionNote(action: DeviceAction): string {
  if (action === 'notify') {
    return 'Клиента панель не трогает, вы только увидите его в списке';
  }
  if (action === 'unlink') {
    return 'Панель будет отвязывать устройство у каждого, у кого его увидит. Клиенту она ничего не пишет';
  }
  return 'Панель будет выключать подписку каждому, у кого увидит это устройство. Уберёте его из списка, и подписки снова включатся';
}

export function actionAsk(action: DeviceAction, owners: number): { title: string; text: string; yes: string } {
  if (action === 'unlink') {
    return {
      title: owners ? `Отвязать устройство у ${ofClients(owners)}?` : 'Отвязывать это устройство у клиентов?',
      text: owners ? 'И у каждого, у кого панель увидит его потом.' : 'Сейчас его нет ни у кого. Панель отвяжет его, когда увидит.',
      yes: 'Отвязать',
    };
  }
  return {
    title: owners ? `Выключить подписку у ${ofClients(owners)}?` : 'Выключать подписку за это устройство?',
    text: owners ? 'И у каждого, у кого панель увидит это устройство потом.' : 'Сейчас его нет ни у кого. Панель выключит подписку, когда увидит.',
    yes: 'Выключать',
  };
}

function backText(n: number): string {
  return n === 1 ? 'Выключенная подписка снова включится.' : `Выключенные подписки (${n}) снова включатся.`;
}

export function changeText(device: Pick<BannedDevice, 'holders' | 'action'>, action: DeviceAction): { title: string | null; text: string; yes: string } {
  if (action === device.action) {
    return { title: null, text: `${actionNote(action)}.`, yes: 'Сохранить' };
  }
  const off = device.holders.filter((holder) => holder.state === 'off').length;
  const back = off > 0 ? ` ${backText(off)}` : '';
  if (action === 'notify') {
    return { title: null, text: `${actionNote(action)}.${back}`, yes: 'Сохранить' };
  }
  const ask = actionAsk(action, device.holders.filter((holder) => holder.present).length);
  return { ...ask, text: `${ask.text}${back}` };
}

export function uniqueDevices(list: ClientDevice[]): ClientDevice[] {
  const seen = new Set<string>();
  return list.filter((device) => !seen.has(device.hwid) && seen.add(device.hwid));
}

export function nodeNote(node: BlockNode): string | null {
  if (node.trouble === 'old_kernel') {
    return 'нужно ядро Linux 5.7 или новее';
  }
  if (node.trouble === 'old_node') {
    return 'нужна нода 2.7.0 или новее';
  }
  return node.connected ? null : 'не в сети';
}

export function ownersText(check: DeviceCheck): { strong: string; rest: string } {
  const strangers = check.strangers > 0 ? `${count(check.strangers, 'пользователь', 'пользователя', 'пользователей')} Remnawave не из этой панели` : '';
  const n = check.owners.length;
  if (n === 0) {
    return { strong: 'Сейчас устройства нет ни у кого из клиентов', rest: strangers ? `. С ним ${strangers}` : '' };
  }
  const names = shortList(check.owners.map((owner) => personName(owner.client, owner.client_id)));
  return { strong: `Сейчас у ${ofClients(n)}: `, rest: strangers ? `${names}, и ещё ${strangers}` : names };
}

export function removeText(device: Pick<BannedDevice, 'holders'>): string {
  const off = device.holders.filter((holder) => holder.state === 'off').length;
  return off > 0
    ? `Панель перестанет за ним следить и снова включит ${count(off, 'подписку', 'подписки', 'подписок')}.`
    : 'Панель перестанет за ним следить.';
}
