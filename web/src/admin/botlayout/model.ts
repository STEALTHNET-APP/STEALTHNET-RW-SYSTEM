export type ClientState = 'new' | 'active' | 'ended';
export type Kind = 'callback' | 'link' | 'web_app' | 'copy';
export type Style = 'primary' | 'success' | 'danger';
export type Audience = 'all' | 'subscribed' | 'unsubscribed';
export type Rows = string[][];
export type ScreenKey = 'menu' | 'subscription' | 'connect' | 'referral';
export type Lang = 'ru' | 'en';
export type MenuMode = 'classic' | 'web';

export type Slot = {
  key: string;
  label: string;
  text: string;
  text_en: string;
  audience: Audience;
  show: Audience;
  when: string;
  off: string | null;
  hidden: boolean;
  hideable: boolean;
  style: Style | null;
  emoji: boolean;
  kind: Kind;
  web: string | null;
  web_note: string | null;
  shown: ClientState[];
  own?: boolean;
  url?: string;
  twin?: string;
  parts?: SlotPart[];
  part?: number;
};

export type SlotPart = { text: string; text_en: string };

export type LinkButton = {
  key: string;
  screen: ScreenKey;
  text: string;
  text_en: string;
  url: string;
  open_screen?: string;
  style: Style | null;
  hidden: boolean;
  show: Audience;
};

export type ScreenView = {
  key: ScreenKey;
  title: string;
  rows: Rows;
  standard: Rows;
  custom: boolean;
  packed: number | null;
  states: ClientState[];
  slots: Slot[];
  links: LinkButton[];
};

export type ModuleLabels = Record<string, { ru: string; en: string }>;

export type LayoutView = {
  trial_always_choose?: boolean;
  module_buttons?: Array<{ module: string; button: string }>;
  module_labels?: ModuleLabels;
  screens: ScreenView[];
  menu_mode: MenuMode;
  web_off: string | null;
  row_max: number;
  links_max: number;
  link_text_max: number;
  link_url_max: number;
  english: boolean;
  balance: boolean;
  brand: string;
  texts: Record<string, string>;
  texts_en: Record<string, string>;
  connect: ConnectView;
  buy: BuyView;
  commands: CommandsView;
  referral: ReferralView;
};

export type CommandsView = { on: boolean; off: string | null };

export type BuyView = { ask: boolean; off: string | null };

export type ReferralView = {
  withdraw_always: boolean;
  off: string | null;
  gift: string | null;
  skip_promo: boolean;
  levels: number[];
  minimum: string | null;
  minimum_en: string | null;
  site: boolean;
  first?: { percent: number; payments: string; payments_en: string } | null;
  friend?: string | null;
  friend_en?: string | null;
};

export type ConnectApp = { id: string; name: string; auto: boolean; stores: Array<{ ru: string; en: string }> };
export type ConnectPlatform = { platform: string; title: string; phone: boolean; apps: ConnectApp[] };
export type ConnectPicks = Record<string, string[]>;
export type ConnectState = { on: boolean; menu: boolean; other: boolean; picks: ConnectPicks | null };
export type ConnectView = Omit<ConnectState, 'other'> & { other_device?: boolean; off: string | null; platforms: ConnectPlatform[]; picks_max: number };

export type Draft = { rows: Rows; custom: boolean };

export const ROW_MAX = 3;

export const SCREEN_KEYS: ScreenKey[] = ['menu', 'subscription', 'connect', 'referral'];

export const STATE_LABEL: Record<ClientState, string> = {
  new: 'Новый клиент',
  active: 'С подпиской',
  ended: 'Подписка закончилась',
};

export const SHOW_OPTIONS: Array<{ value: Audience; label: string; hint: string }> = [
  { value: 'all', label: 'Всем', hint: 'Всем клиентам, с подпиской и без' },
  { value: 'unsubscribed', label: 'Без подписки', hint: 'Новым клиентам и тем, у кого подписки больше нет' },
  { value: 'subscribed', label: 'С подпиской', hint: 'С пробной, действующей или закончившейся подпиской' },
];

export function admits(show: Audience, state: ClientState): boolean {
  if (show === 'subscribed') {
    return state !== 'new';
  }
  if (show === 'unsubscribed') {
    return state === 'new';
  }
  return true;
}

export function canChoose(screen: ScreenKey, slot: Slot): boolean {
  return screen === 'menu' && slot.audience === 'all';
}

export function statesOf(slot: Slot, show: Audience): ClientState[] {
  return slot.shown.filter((state) => admits(show, state));
}

export function arrange<T>(rows: Rows, present: Array<[string, T]>): T[][] {
  const left = present.map((item) => ({ key: item[0], value: item[1], used: false }));
  const out: T[][] = [];
  for (const row of rows) {
    const line: T[] = [];
    for (const key of row) {
      const found = left.find((item) => !item.used && item.key === key);
      if (found) {
        found.used = true;
        line.push(found.value);
      }
    }
    for (let i = 0; i < line.length; i += ROW_MAX) {
      out.push(line.slice(i, i + ROW_MAX));
    }
  }
  for (const item of left) {
    if (!item.used) {
      out.push([item.value]);
    }
  }
  return out;
}

export function pack<T>(present: Array<[string, T]>, columns: number): T[][] {
  const size = Math.min(Math.max(columns, 1), ROW_MAX);
  const out: T[][] = [];
  for (let i = 0; i < present.length; i += size) {
    out.push(present.slice(i, i + size).map((item) => item[1]));
  }
  return out;
}

export const MENU_MODES: Array<{ mode: MenuMode; label: string; text: string }> = [
  {
    mode: 'classic',
    label: 'Классический',
    text: 'Кнопки главного меню открывают экраны бота прямо в чате.',
  },
  {
    mode: 'web',
    label: 'Веб',
    text: 'Кнопки главного меню открывают свои разделы мини-приложения: «Купить» — тарифы, «Баланс» — пополнение, «Пригласить друга» — профиль. Кнопки, у которых в мини-приложении нет раздела, работают в чате, как раньше.',
  },
];

export const LINK_PREFIX = 'link.';

export const LINK_STYLES: Array<{ value: Style | null; label: string }> = [
  { value: null, label: 'Обычная' },
  { value: 'primary', label: 'Синяя' },
  { value: 'success', label: 'Зелёная' },
  { value: 'danger', label: 'Красная' },
];

export function newLinkKey(taken: string[], random: () => number = Math.random): string {
  for (;;) {
    const key = `${LINK_PREFIX}${Math.floor(random() * 36 ** 8)
      .toString(36)
      .padStart(8, '0')}`;
    if (!taken.includes(key)) {
      return key;
    }
  }
}

export function blankLink(key: string, screen: ScreenKey): LinkButton {
  return { key, screen, text: '', text_en: '', url: '', style: null, hidden: false, show: 'all' };
}

export function filledView(view: LayoutView): LayoutView {
  return {
    ...view,
    screens: view.screens.map((screen) => ({
      ...screen,
      links: (screen.links ?? []).map((link) => ({ ...blankLink(link.key, link.screen), ...link })),
    })),
  };
}

export function linkSlot(link: LinkButton, states: ClientState[]): Slot {
  const text = link.text.trim() || 'Новая кнопка';
  return {
    key: link.key,
    label: 'Своя кнопка',
    text,
    text_en: link.text_en.trim() || text,
    audience: 'all',
    show: link.show,
    when: 'Всегда',
    off: null,
    hidden: link.hidden,
    hideable: true,
    style: link.style,
    emoji: false,
    kind: link.open_screen !== undefined ? 'callback' : 'link',
    web: null,
    web_note: null,
    shown: states,
    own: true,
    url: link.url.trim(),
  };
}

export function moduleChanges(saved: ModuleLabels = {}, draft: ModuleLabels): ModuleLabels {
  return Object.fromEntries(Object.entries(draft).filter(([id, label]) =>
    label.ru.trim() !== (saved[id]?.ru ?? '') || label.en.trim() !== (saved[id]?.en ?? ''),
  ));
}

export function withModuleLabels(screen: ScreenView, buttons: LayoutView['module_buttons'], labels: ModuleLabels): ScreenView {
  if (screen.key !== 'menu' || !buttons?.length) return screen;
  const parts = buttons.map(({ module, button }) => ({
    text: labels[module]?.ru.trim() || button,
    text_en: labels[module]?.en.trim() || button,
  }));
  const text = parts.map((part) => part.text).join(' · ');
  const text_en = parts.map((part) => part.text_en).join(' · ');
  return { ...screen, slots: screen.slots.map((slot) => slot.key === 'menu.btn.modules' ? { ...slot, text, text_en, parts } : slot) };
}

export function withLinks(screen: ScreenView, links: LinkButton[]): ScreenView {
  const own = links.filter((link) => link.screen === screen.key);
  return { ...screen, slots: [...screen.slots, ...own.map((link) => linkSlot(link, screen.states))], links: own };
}

const URL_START = /^(https:\/\/|tg:\/\/|t\.me\/|@)/i;

export function linkProblem(link: LinkButton, textMax: number): string | null {
  const text = link.text.trim();
  if (!text) {
    return 'Напишите надпись на кнопке';
  }
  if ([...text].length > textMax || [...link.text_en.trim()].length > textMax) {
    return `Надпись не длиннее ${textMax} символов`;
  }
  if (link.open_screen !== undefined) {
    return link.screen === 'menu' && link.open_screen && !link.url ? null : 'Выберите опубликованный экран';
  }
  const url = link.url.trim();
  if (!url) {
    return 'Укажите ссылку';
  }
  if (!URL_START.test(url) || /\s/.test(url)) {
    return 'Нужна ссылка https://… или tg://…, подойдут и t.me/… и @канал';
  }
  return null;
}

export function sameLinks(a: LinkButton[], b: LinkButton[]): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

export function linkChanges(before: LinkButton[], after: LinkButton[]): number {
  const keys = new Set([...before, ...after].map((link) => link.key));
  let count = 0;
  for (const key of keys) {
    const was = before.find((link) => link.key === key);
    const now = after.find((link) => link.key === key);
    if (!was || !now || JSON.stringify(was) !== JSON.stringify(now)) {
      count += 1;
    }
  }
  return count;
}

export function connectState(view: ConnectView): ConnectState {
  return { on: view.on, menu: view.menu, other: view.other_device === true, picks: view.picks };
}

export function sameConnect(a: ConnectState, b: ConnectState): boolean {
  return a.on === b.on && a.menu === b.menu && a.other === b.other && JSON.stringify(a.picks) === JSON.stringify(b.picks);
}

export function chosenApps(place: ConnectPlatform, picks: ConnectPicks | null, max: number): ConnectApp[] {
  if (picks === null) {
    return place.apps.slice(0, 1);
  }
  const ids = picks[place.platform];
  if (!ids) {
    return [];
  }
  const picked = place.apps.filter((app) => ids.includes(app.id)).slice(0, max);
  return picked.length > 0 ? picked : place.apps.slice(0, 1);
}

export function firstPicks(view: ConnectView): ConnectPicks {
  const out: ConnectPicks = {};
  for (const place of view.platforms) {
    const first = place.apps[0];
    if (first) {
      out[place.platform] = [first.id];
    }
  }
  return out;
}

export function togglePick(view: ConnectView, picks: ConnectPicks, platform: string, id: string): ConnectPicks {
  const out: ConnectPicks = {};
  for (const place of view.platforms) {
    const known = place.apps.map((app) => app.id);
    const ids = (picks[place.platform] ?? []).filter((item) => known.includes(item));
    const next = place.platform === platform ? known.filter((item) => (item === id ? !ids.includes(id) : ids.includes(item))) : ids;
    if (next.length > 0) {
      out[place.platform] = next.slice(0, view.picks_max);
    }
  }
  return out;
}

function storeNames(places: ConnectPlatform[], picks: ConnectPicks | null, max: number): SlotPart[] {
  return places.flatMap((place) =>
    chosenApps(place, picks, max).flatMap((app) =>
      app.stores.map((store) => {
        const several = app.stores.length > 1;
        const ru = store.ru || store.en;
        const en = store.en || store.ru;
        return { text: several ? `${app.name}, ${ru}` : app.name, text_en: several ? `${app.name}, ${en}` : app.name };
      }),
    ),
  );
}

function autoNames(places: ConnectPlatform[], picks: ConnectPicks | null, max: number): SlotPart[] {
  const seen = new Map<string, SlotPart>();
  for (const place of places) {
    for (const app of chosenApps(place, picks, max)) {
      if (app.auto) {
        seen.set(`${app.id} ${app.name}`, { text: app.name, text_en: app.name });
      }
    }
  }
  return [...seen.values()];
}

const NO_PARTS: Record<string, string> = {
  'connect.btn.auto': 'У приложений для iPhone и Android нет ссылки добавления',
  'connect.btn.ios': 'У приложения для iPhone нет кнопки установки',
  'connect.btn.android': 'У приложения для Android нет кнопки установки',
  'connect.btn.other': 'Нет приложений для компьютеров и телевизоров',
};

export const MENU_CONNECT = 'menu.btn.connect';

const MENU_CONNECT_OFF = 'Выключена «Кнопка в главном меню» на экране «Подключение»';

export const OTHER_DEVICE = 'sub.btn.other_device';

const OTHER_DEVICE_OFF = 'Выключена «Кнопка „Подключить другое устройство“» на экране «Подключение»';

const APP_PLACE = /\s*(\(\{app\}\)|\{app\})/g;

export function withConnect(screen: ScreenView, view: ConnectView, state: ConnectState): ScreenView {
  if (screen.key === 'menu' && screen.slots.some((slot) => slot.key === MENU_CONNECT)) {
    const on = state.on && state.menu && view.off === null;
    return {
      ...screen,
      slots: screen.slots.map((slot) => (slot.key === MENU_CONNECT ? { ...slot, off: on ? null : MENU_CONNECT_OFF, shown: on ? screen.states : [] } : slot)),
    };
  }
  if (screen.key === 'subscription' && screen.slots.some((slot) => slot.key === OTHER_DEVICE)) {
    const on = state.other && view.off === null;
    return {
      ...screen,
      slots: screen.slots.map((slot) => (slot.key === OTHER_DEVICE ? { ...slot, off: on ? null : OTHER_DEVICE_OFF, shown: on ? ['active'] : [] } : slot)),
    };
  }
  if (screen.key !== 'connect') {
    return screen;
  }
  const max = view.picks_max;
  const picks = state.picks && Object.keys(state.picks).length > 0 ? state.picks : null;
  const phones = view.platforms.filter((place) => place.phone);
  const others = view.platforms.filter((place) => !place.phone);
  const of = (platform: string) => storeNames(view.platforms.filter((place) => place.platform === platform), picks, max);
  const names: Record<string, SlotPart[]> = {
    'connect.btn.auto': autoNames(phones, picks, max),
    'connect.btn.ios': of('ios'),
    'connect.btn.android': of('android'),
    'connect.btn.other': [...autoNames(others, picks, max), ...storeNames(others, picks, max)],
  };
  return {
    ...screen,
    slots: screen.slots.map((slot) => {
      const found = names[slot.key];
      if (!found) {
        return slot;
      }
      const shown = found.length > 0;
      const parts =
        slot.key === 'connect.btn.other'
          ? [{ text: slot.text, text_en: slot.text_en }]
          : found.map((name) => ({ text: slot.text.replaceAll('{app}', name.text), text_en: slot.text_en.replaceAll('{app}', name.text_en) }));
      const first = parts[0] ?? { text: slot.text.replace(APP_PLACE, ''), text_en: slot.text_en.replace(APP_PLACE, '') };
      return { ...slot, ...first, parts, off: shown ? slot.off : (NO_PARTS[slot.key] ?? null), shown: shown ? slot.shown : [] };
    }),
  };
}

export const WITHDRAW = 'ref.btn.withdraw';

export function withReferral(screen: ScreenView, always: boolean): ScreenView {
  if (screen.key !== 'referral' || !always) {
    return screen;
  }
  return { ...screen, slots: screen.slots.map((slot) => (slot.key === WITHDRAW ? { ...slot, when: 'Если вывод включён, и при пустом балансе тоже' } : slot)) };
}

export function splitParts(rows: Slot[][], packed: number | null = null): Slot[][] {
  const expand = (slot: Slot): Slot[] => slot.parts && slot.parts.length > 1
    ? slot.parts.map((part, index) => ({ ...slot, ...part, part: index }))
    : [slot];
  if (packed !== null) {
    return pack<Slot>(rows.flat().flatMap(expand).map((slot) => [slot.key, slot]), packed);
  }
  return rows.flatMap((row) => {
    const line = row.flatMap(expand);
    if (row.length === 1 && row[0]?.key !== 'menu.btn.modules') {
      return line.map((slot) => [slot]);
    }
    const out: Slot[][] = [];
    for (let i = 0; i < line.length; i += ROW_MAX) {
      out.push(line.slice(i, i + ROW_MAX));
    }
    return out;
  });
}

export function removeKey(rows: Rows, key: string): Rows {
  return rows.map((row) => row.filter((k) => k !== key)).filter((row) => row.length > 0);
}

export function webOn(view: LayoutView, mode: MenuMode): boolean {
  return mode === 'web' && view.web_off === null;
}

export function kindIn(slot: Slot, web: boolean): Kind {
  return web && slot.web !== null ? 'web_app' : slot.kind;
}

const SPECIAL_OPENS: Record<string, string> = {
  'connect.btn.auto': 'Страницу, которая сразу запускает приложение и добавляет в него подписку',
  'connect.btn.ios': 'Магазин приложений',
  'connect.btn.android': 'Магазин приложений',
  'connect.btn.other': 'Второй экран: приложения для компьютеров и телевизоров',
  'connect.btn.page': 'Страницу подписки в браузере',
  'ref.btn.share': 'Список чатов в Telegram: клиент выбирает, кому отправить ссылку',
  'ref.btn.buy': 'Покупку или продление подписки',
};

export function opensText(slot: Slot, web: boolean): string {
  const special = SPECIAL_OPENS[slot.key];
  if (special) {
    return special;
  }
  const kind = kindIn(slot, web);
  if (kind === 'web_app') {
    return slot.web ? `Мини-приложение, раздел «${slot.web}»` : 'Мини-приложение';
  }
  if (kind === 'link') {
    return 'Ссылку';
  }
  if (kind === 'copy') {
    return 'Ничего: копирует ссылку подписки';
  }
  return 'Экран бота в чате';
}

export function visibleIn(slot: Slot, state: ClientState, hidden: Record<string, boolean>, shows: Record<string, Audience> = {}): boolean {
  return slot.shown.includes(state) && !(hidden[slot.key] ?? slot.hidden) && admits(shows[slot.key] ?? slot.show, state);
}

export function keyboardFor(
  screen: ScreenView,
  draft: Draft,
  state: ClientState,
  hidden: Record<string, boolean>,
  shows: Record<string, Audience> = {},
): Slot[][] {
  const present: Array<[string, Slot]> = screen.slots.filter((slot) => visibleIn(slot, state, hidden, shows)).map((slot) => [slot.key, slot]);
  if (!draft.custom && screen.packed !== null) {
    return pack(present, screen.packed);
  }
  return arrange(draft.rows, present);
}

export function sameRows(a: Rows, b: Rows): boolean {
  return a.length === b.length && a.every((row, i) => row.length === b[i]?.length && row.every((key, j) => key === b[i]?.[j]));
}

export function spread(rows: Rows, columns: number): Rows {
  const flat = rows.flat();
  const size = Math.min(Math.max(columns, 1), ROW_MAX);
  const out: Rows = [];
  for (let i = 0; i < flat.length; i += size) {
    out.push(flat.slice(i, i + size));
  }
  return out;
}

export function locate(rows: Rows, key: string): { row: number; at: number } | null {
  for (let row = 0; row < rows.length; row += 1) {
    const at = rows[row]?.indexOf(key) ?? -1;
    if (at >= 0) {
      return { row, at };
    }
  }
  return null;
}

function cleanRows(rows: Rows): Rows {
  return rows.filter((row) => row.length > 0);
}

export type Target = { row: number; at: number } | { gap: number };

export function place(rows: Rows, key: string, target: Target): Rows {
  const spot = locate(rows, key);
  if (!spot) {
    return rows;
  }
  if ('gap' in target) {
    const out: Rows = rows.map((row) => row.filter((k) => k !== key));
    out.splice(target.gap, 0, [key]);
    return cleanRows(out);
  }
  const same = spot.row === target.row;
  const line = rows[target.row] ?? [];
  if (!same && line.length >= ROW_MAX) {
    return rows;
  }
  const out: Rows = rows.map((row) => [...row]);
  out[spot.row]?.splice(spot.at, 1);
  const at = same && target.at > spot.at ? target.at - 1 : target.at;
  out[target.row]?.splice(Math.min(at, out[target.row]?.length ?? 0), 0, key);
  return cleanRows(out);
}

export type Projection = { rows: Rows; full: number[] };

export function project(rows: Rows, visible: (key: string) => boolean): Projection {
  const out: Projection = { rows: [], full: [] };
  rows.forEach((row, index) => {
    const line = row.filter(visible);
    if (line.length > 0) {
      out.rows.push(line);
      out.full.push(index);
    }
  });
  return out;
}

export type Move = 'left' | 'right' | 'up' | 'down' | 'own';

export function moveTarget(rows: Rows, shown: Projection, key: string, move: Move): Target | null {
  const d = shown.rows.findIndex((row) => row.includes(key));
  const line = shown.rows[d];
  const f = shown.full[d];
  const full = f === undefined ? undefined : rows[f];
  if (!line || f === undefined || !full) {
    return null;
  }
  const i = line.indexOf(key);
  if (move === 'left') {
    const neighbor = line[i - 1];
    return neighbor === undefined ? null : { row: f, at: full.indexOf(neighbor) };
  }
  if (move === 'right') {
    const neighbor = line[i + 1];
    return neighbor === undefined ? null : { row: f, at: full.indexOf(neighbor) + 1 };
  }
  const alone = full.length === 1;
  if (move === 'own') {
    return alone ? null : { gap: f + 1 };
  }
  const dir = move === 'up' ? -1 : 1;
  const td = d + dir;
  const tf = shown.full[td];
  const target = tf === undefined ? undefined : rows[tf];
  if (tf === undefined || !target) {
    return alone ? null : { gap: dir < 0 ? f : f + 1 };
  }
  if (target.length < ROW_MAX) {
    return { row: tf, at: dir < 0 ? target.length : 0 };
  }
  if (alone) {
    return { gap: dir < 0 ? tf : tf + 1 };
  }
  return { gap: dir < 0 ? f : f + 1 };
}

export function applyMove(rows: Rows, shown: Projection, key: string, move: Move): Rows {
  const target = moveTarget(rows, shown, key, move);
  return target ? place(rows, key, target) : rows;
}

export function dropTarget(rows: Rows, key: string, over: string, after: boolean): Target | null {
  const from = locate(rows, key);
  const spot = locate(rows, over);
  const line = spot ? rows[spot.row] : undefined;
  if (!from || !spot || !line || over === key) {
    return null;
  }
  if (from.row !== spot.row && line.length >= ROW_MAX) {
    return null;
  }
  return { row: spot.row, at: spot.at + (after ? 1 : 0) };
}

export function gapTarget(rows: Rows, shown: Rows, gap: number): Target | null {
  const before = shown[gap]?.[0];
  if (before !== undefined) {
    const spot = locate(rows, before);
    return spot ? { gap: spot.row } : null;
  }
  const last = shown[shown.length - 1];
  const tail = last?.[last.length - 1];
  const spot = tail === undefined ? null : locate(rows, tail);
  return spot ? { gap: spot.row + 1 } : { gap: rows.length };
}

const ORDINAL = ['первая', 'вторая', 'третья'];
const OF = ['', '', 'двух', 'трёх'];

export function placeText(shown: Rows, key: string): string | null {
  const row = shown.findIndex((line) => line.includes(key));
  const line = shown[row];
  if (!line) {
    return null;
  }
  if (line.length === 1) {
    return `Ряд ${row + 1}, одна в ряду`;
  }
  return `Ряд ${row + 1}, ${ORDINAL[line.indexOf(key)] ?? ''} из ${OF[line.length] ?? line.length}`;
}

export type Samples = Record<string, string>;

export const SAMPLES: Record<Lang, Samples> = {
  ru: {
    tariff: 'Стандарт',
    date: '14 февраля 2027',
    ended: '2 ноября 2026',
    days: '87 дней',
    used: '12 ГБ',
    used_ended: '48 ГБ',
    limit: '100 ГБ',
    count: '2',
    devices: '3',
    balance: '150 ₽',
    name: 'Алексей',
    id: '5093118422',
    user: '@morozov_a',
    url: 'https://sub.example.com/s/9f3c4a',
  },
  en: {
    tariff: 'Standard',
    date: '14 February 2027',
    ended: '2 November 2026',
    days: '87 days',
    used: '12 GB',
    used_ended: '48 GB',
    limit: '100 GB',
    count: '2',
    devices: '3',
    balance: '$1.50',
    name: 'Ann',
    id: '5093118422',
    user: '@ann_w',
    url: 'https://sub.example.com/s/9f3c4a',
  },
};

function escapeHtml(value: string): string {
  return value.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}

export function fillTemplate(template: string, text: Record<string, string>, html: Record<string, string> = {}): string {
  return template.replace(/\{([a-z0-9_]{1,32})\}/g, (whole, name: string) => {
    if (name in html) {
      return html[name] ?? '';
    }
    if (name in text) {
      return escapeHtml(text[name] ?? '');
    }
    return whole;
  });
}

function looseTags(line: string): { closing: string; opening: string } {
  let closing = '';
  const open: Array<{ name: string; raw: string }> = [];
  for (const [raw] of line.matchAll(/<[^>]*>/g)) {
    const name = raw.replace(/^[</]+/, '').split(/[ >]/)[0] ?? '';
    if (!raw.startsWith('</')) {
      open.push({ name, raw });
    } else if (open.at(-1)?.name === name) {
      open.pop();
    } else {
      closing += raw;
    }
  }
  return { closing, opening: open.map((tag) => tag.raw).join('') };
}

export function fillLines(template: string, values: Record<string, string | null>): string {
  const known = Object.fromEntries(Object.entries(values).filter((item): item is [string, string] => item[1] !== null));
  const out: string[] = [];
  let opening = '';
  let gap = false;
  for (const line of template.split('\n')) {
    if ([...line.matchAll(/\{([a-z0-9_]{1,32})\}/g)].some((found) => values[found[1] ?? ''] === null)) {
      const loose = looseTags(opening + line);
      opening = loose.opening;
      const last = out.map((item) => item.trim() !== '').lastIndexOf(true);
      if (last >= 0) {
        out[last] = `${out[last]}${loose.closing}`;
      }
      gap = true;
      continue;
    }
    const blank = line.trim() === '';
    if (gap && blank && !out.at(-1)?.trim()) {
      continue;
    }
    gap = gap && blank;
    out.push((blank ? '' : opening) + fillTemplate(line, known));
    opening = blank ? opening : '';
  }
  while (out.length > 0 && !out.at(-1)?.trim()) {
    out.pop();
  }
  return out.join('\n');
}

export const REFERRAL_SAMPLES: Record<Lang, Samples> = {
  ru: {
    percent1: '30',
    invited1: '12',
    buyers: '5',
    income1: '1\u00a0200\u00a0₽',
    percent2: '10',
    invited2: '7',
    income2: '300\u00a0₽',
    percent3: '10',
    invited3: '3',
    income3: '100\u00a0₽',
    earned: '1\u00a0600\u00a0₽',
    withdrawn: '1\u00a0000\u00a0₽',
    transferred: '500\u00a0₽',
    balance: '100\u00a0₽',
    min_withdrawal: '500\u00a0₽',
    bot_link: 'https://t.me/your_bot?start=ref_ABC',
    site_link: 'https://example.com/?ref=ABC',
  },
  en: {
    percent1: '30',
    invited1: '12',
    buyers: '5',
    income1: '$12.00',
    percent2: '10',
    invited2: '7',
    income2: '$3.00',
    percent3: '10',
    invited3: '3',
    income3: '$1.00',
    earned: '$16.00',
    withdrawn: '$10.00',
    transferred: '$5.00',
    balance: '$1.00',
    min_withdrawal: '$5.00',
    bot_link: 'https://t.me/your_bot?start=ref_ABC',
    site_link: 'https://example.com/?ref=ABC',
  },
};

export function savedReferral(view: LayoutView, lang: Lang): boolean {
  return Boolean((lang === 'en' ? view.texts_en : view.texts)['ref.screen']?.trim());
}

export function ownReferral(view: LayoutView, lang: Lang): boolean {
  return view.referral.gift === null && savedReferral(view, lang);
}

function referralMessage(view: LayoutView, lang: Lang): string {
  const texts = lang === 'en' ? view.texts_en : view.texts;
  const { gift, skip_promo, levels, minimum, minimum_en, site } = view.referral;
  const who = { id: SAMPLES[lang].id ?? '', user: SAMPLES[lang].user ?? '' };
  const s = REFERRAL_SAMPLES[lang];
  const sample = (name: string) => s[name] ?? '';
  const first = view.referral.first ?? null;
  const firstVars = first ? { first_percent: String(first.percent), first_payments: lang === 'en' ? first.payments_en : first.payments } : null;
  const friend = (lang === 'en' ? view.referral.friend_en : view.referral.friend) ?? null;
  if (ownReferral(view, lang)) {
    const payouts = view.screens.find((item) => item.key === 'referral')?.slots.find((slot) => slot.key === WITHDRAW)?.off === null;
    const values: Record<string, string | null> = { ...s, ...who };
    levels.forEach((percent, index) => {
      const on = index === 0 || percent > 0;
      values[`percent${index + 1}`] = on ? String(percent) : null;
      for (const name of [`invited${index + 1}`, `income${index + 1}`]) {
        values[name] = on ? sample(name) : null;
      }
    });
    return fillLines(texts['ref.screen'] ?? '', {
      ...values,
      first_percent: firstVars?.first_percent ?? null,
      first_payments: firstVars?.first_payments ?? null,
      friend_bonus: friend,
      friend_discount: null,
      withdrawn: payouts ? sample('withdrawn') : null,
      min_withdrawal: payouts ? (lang === 'en' ? minimum_en : minimum) : null,
      site_link: site ? sample('site_link') : null,
    });
  }
  const t = (key: string, vars: Record<string, string> = {}) => fillTemplate(texts[key] ?? '', { ...who, ...vars });
  const terms = gift
    ? [t('ref.gift', { gift }), skip_promo ? t('ref.gift_promo') : '']
    : [firstVars ? 'ref.next' : 'ref.percent', 'ref.level2', 'ref.level3'].map((key, index) => (index === 0 || (levels[index] ?? 0) > 0 ? t(key, { percent: String(levels[index] ?? 0) }) : ''));
  const money = gift ? [t('ref.gifts', { count: sample('buyers') })] : [t('ref.earned', { amount: sample('earned') }), t('ref.balance', { amount: sample('balance') })];
  const start = firstVars && !gift ? [t('ref.first', firstVars)] : [];
  const bonus = friend ? [t('ref.friend', { friend_bonus: friend })] : [];
  return [t('ref.title'), ...start, ...terms, ...bonus, t('ref.link', { link: sample('bot_link') }), t('ref.invited', { count: sample('invited1') }), ...money].filter((line) => line !== '').join('\n');
}

export type HiddenTwin = { slot: Slot; screen: string };

export function hiddenTwin(view: LayoutView, slot: Slot, isHidden: (slot: Slot) => boolean): HiddenTwin | null {
  if (!slot.twin) {
    return null;
  }
  for (const screen of view.screens) {
    const other = screen.slots.find((item) => item.key === slot.twin);
    if (other) {
      return isHidden(other) ? { slot: other, screen: screen.title } : null;
    }
  }
  return null;
}

export function messageFor(view: LayoutView, screen: ScreenKey, state: ClientState, lang: Lang): string {
  if (screen === 'referral') {
    return referralMessage(view, lang);
  }
  const texts = lang === 'en' ? view.texts_en : view.texts;
  const s = SAMPLES[lang];
  const who = { id: s.id ?? '', user: s.user ?? '' };
  const t = (key: string, vars: Record<string, string> = {}, html: Record<string, string> = {}) => fillTemplate(texts[key] ?? '', { ...who, ...vars }, html);
  const ended = state === 'ended';
  const status = t(ended ? 'status.expired' : 'status.active');
  const lines: string[] = [];
  if (screen === 'menu') {
    const common = { brand: view.brand, name: s.name ?? '', balance: s.balance ?? '' };
    const m = (key: string, vars: Record<string, string> = {}, html: Record<string, string> = {}) => t(key, { ...common, ...vars }, html);
    lines.push(m('menu.title'), m('menu.greeting'));
    if (state === 'new') {
      lines.push(m('menu.no_subscription'));
    } else {
      lines.push(
        m('menu.single', { tariff: s.tariff ?? '' }, { status }),
        ended ? m('menu.single_ended', { date: s.ended ?? '' }) : m('menu.single_until', { date: s.date ?? '', days: s.days ?? '' }),
        m('menu.single_traffic', { used: (ended ? s.used_ended : s.used) ?? '', limit: s.limit ?? '' }),
        m('menu.single_devices', { count: s.count ?? '', limit: s.devices ?? '' }),
      );
      if (view.balance) {
        lines.push(m('menu.balance'));
      }
    }
  } else if (screen === 'connect') {
    const auto = view.screens.find((item) => item.key === 'connect')?.slots.find((slot) => slot.key === 'connect.btn.auto');
    lines.push(t(auto && auto.shown.length > 0 && !auto.hidden ? 'connect.title' : 'connect.manual'));
  } else {
    lines.push(
      t('sub.title', { tariff: s.tariff ?? '' }, { status }),
      ended ? t('sub.ended', { date: s.ended ?? '' }) : t('sub.until', { date: s.date ?? '', days: s.days ?? '' }),
      t('sub.traffic', { used: (ended ? s.used_ended : s.used) ?? '', limit: s.limit ?? '' }, { reset: '' }),
      t('sub.devices', { count: s.count ?? '', limit: s.devices ?? '' }),
      t(ended ? 'sub.autorenew_off' : 'sub.autorenew_on'),
      t('sub.link', { url: s.url ?? '' }),
    );
  }
  return lines.filter((line) => line !== '').join('\n');
}
