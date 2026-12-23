import type { Style } from './model';

export type ShowWhen = 'always' | 'subscribed' | 'unsubscribed' | 'active' | 'inactive' | 'trial' | 'module';
export type Show = { when: Exclude<ShowWhen, 'module'> } | { when: 'module'; module: string };

export type Action =
  | { kind: 'screen'; screen: string }
  | { kind: 'url'; url: string }
  | { kind: 'document'; document: string }
  | { kind: 'support_contact' }
  | { kind: 'support_ticket' }
  | { kind: 'documents' }
  | { kind: 'standard'; button: string }
  | { kind: 'back' }
  | { kind: 'menu' };

export type ActionKind = Action['kind'];

export type ButtonDef = {
  id: string;
  text: string;
  text_en?: string;
  emoji_id?: string | null;
  style?: Style | null;
  show?: Show;
  action: Action;
};

export type ScreenDef = {
  id: string;
  name: string;
  text: string;
  text_en?: string;
  image?: string | null;
  rows: ButtonDef[][];
};

export type Schema = { screens: ScreenDef[]; entries: { support?: string | null } };

export type Problem = { screen?: string; button?: string; blocking: boolean; message: string };

export type Variable = { name: string; hint: string; sample: string };

export type VariantId = 'new' | 'one' | 'several' | 'expired' | 'no_username' | 'modules_off';

export type StandardOption = { key: string; text: string; text_en: string; when: string; off: string | null };

export type Environment = {
  documents: Array<{ id: string; title: string; url: string | null }>;
  images: Array<{ slot: string; title: string }>;
  modules: Array<{ id: string; title: string; enabled: boolean }>;
  english: boolean;
  support_link: string | null;
  tickets: boolean;
  variables: Variable[];
  variants: Array<{ id: VariantId; title: string }>;
  command: string;
  standard: StandardOption[];
};

export type ScreensView = {
  published_screens?: Array<[string, string]>;
  bot_id: number;
  bots: Array<{ bot_id: number; title: string; primary: boolean }>;
  off: boolean;
  live: { rev: number; enabled: boolean; at: string; schema: Schema } | null;
  draft: { version: number; at: string | null; schema: Schema; changed: boolean };
  history: Array<{ rev: number; at: string; screens: number }>;
  next_number: number;
  problems: Problem[];
  environment: Environment;
};

export type Shown = {
  button: string;
  text: string;
  emoji_id?: string;
  style?: Style;
  target: { kind: 'callback' | 'url' | 'web_app'; value: string };
};

export type Hidden = { button: string; text: string; reason: string; why: string };

export type PreviewScreen = {
  id: string;
  name: string;
  back: string[];
  rendered: { text: string; image?: string; rows: Shown[][]; hidden: Hidden[] };
  photo: boolean;
};

export type PreviewView = { variant: VariantId; problems: Problem[]; screens: PreviewScreen[] };

export const SCREENS_MAX = 30;
export const BUTTONS_MAX = 24;
export const NAME_MAX = 48;
export const LABEL_MAX = 64;
export const EMOJI_ID_MAX = 32;
export const TEXT_MAX = 4096;
export const NEW_BUTTON = 'Новая кнопка';

export const ACTIONS: Array<{ kind: ActionKind; label: string }> = [
  { kind: 'screen', label: 'Открывает свой экран' },
  { kind: 'url', label: 'Открывает ссылку' },
  { kind: 'document', label: 'Открывает документ' },
  { kind: 'documents', label: 'Открывает экран документов бота' },
  { kind: 'support_contact', label: 'Открывает ссылку поддержки' },
  { kind: 'support_ticket', label: 'Начинает обращение в боте' },
  { kind: 'standard', label: 'Штатная кнопка бота' },
  { kind: 'back', label: 'Назад' },
  { kind: 'menu', label: 'Главное меню' },
];

export const SHOWS: Array<{ when: ShowWhen; label: string; hint: string }> = [
  { when: 'always', label: 'Всем', hint: '' },
  { when: 'subscribed', label: 'Есть подписка', hint: 'Видна, если в боте есть хотя бы одна подписка клиента, даже истёкшая' },
  { when: 'unsubscribed', label: 'Нет подписки', hint: 'Видна, пока у клиента нет ни одной подписки' },
  { when: 'active', label: 'Есть действующая подписка', hint: 'Срок не вышел и подписка не заблокирована' },
  { when: 'inactive', label: 'Нет действующей подписки', hint: 'Подписок нет или все закончились' },
  { when: 'trial', label: 'Можно взять пробную', hint: 'Видна, пока клиенту доступен пробный период' },
  { when: 'module', label: 'Модуль включён', hint: 'Видна, пока выбранный модуль включён' },
];

function numberOf(id: string, letter: 's' | 'b'): number {
  const found = new RegExp(`^${letter}([1-9][0-9]{0,5})$`).exec(id);
  return found ? Number(found[1]) : 0;
}

export function topNumber(schema: Schema): number {
  let top = 0;
  for (const screen of schema.screens) {
    top = Math.max(top, numberOf(screen.id, 's'));
    for (const row of screen.rows) {
      for (const button of row) {
        top = Math.max(top, numberOf(button.id, 'b'));
      }
    }
  }
  return top;
}

export function firstFree(next: number, schema: Schema): number {
  return Math.max(next, topNumber(schema) + 1);
}

export function buttonCount(screen: ScreenDef): number {
  return screen.rows.reduce((sum, row) => sum + row.length, 0);
}

function trimName(name: string): string {
  return [...name].slice(0, NAME_MAX).join('').trim();
}

export function uniqueName(schema: Schema, base: string): string {
  const taken = new Set(schema.screens.map((s) => s.name.trim().toLowerCase()));
  const first = trimName(base);
  if (!taken.has(first.toLowerCase())) {
    return first;
  }
  for (let i = 2; i < 100; i += 1) {
    const tail = ` ${i}`;
    const name = trimName([...base].slice(0, NAME_MAX - tail.length).join('')) + tail;
    if (!taken.has(name.toLowerCase())) {
      return name;
    }
  }
  return first;
}

export type Made = { schema: Schema; next: number; id: string };

export function addScreen(schema: Schema, next: number): Made {
  const n = firstFree(next, schema);
  const id = `s${n}`;
  const screen: ScreenDef = {
    id,
    name: uniqueName(schema, 'Новый экран'),
    text: '',
    rows: [[{ id: `b${n + 1}`, text: 'В главное меню', action: { kind: 'menu' } }]],
  };
  return { schema: { ...schema, screens: [...schema.screens, screen] }, next: n + 2, id };
}

export function copyScreen(schema: Schema, id: string, next: number): Made | null {
  const index = schema.screens.findIndex((s) => s.id === id);
  const source = schema.screens[index];
  if (!source) {
    return null;
  }
  let n = firstFree(next, schema);
  const copyId = `s${n}`;
  n += 1;
  const rows = source.rows.map((row) =>
    row.map((button) => {
      const made = { ...button, id: `b${n}` };
      n += 1;
      return made;
    }),
  );
  const copy: ScreenDef = { ...source, id: copyId, name: uniqueName(schema, `${source.name.trim() || 'Экран'} (копия)`), rows };
  const screens = [...schema.screens];
  screens.splice(index + 1, 0, copy);
  return { schema: { ...schema, screens }, next: n, id: copyId };
}

export function removeScreen(schema: Schema, id: string): Schema {
  const entries = schema.entries.support === id ? { ...schema.entries, support: null } : schema.entries;
  return { screens: schema.screens.filter((s) => s.id !== id), entries };
}

export function patchScreen(schema: Schema, id: string, patch: Partial<Omit<ScreenDef, 'id' | 'rows'>>): Schema {
  return { ...schema, screens: schema.screens.map((s) => (s.id === id ? { ...s, ...patch } : s)) };
}

export function patchButton(schema: Schema, screenId: string, buttonId: string, patch: Partial<Omit<ButtonDef, 'id'>>): Schema {
  return {
    ...schema,
    screens: schema.screens.map((s) =>
      s.id === screenId ? { ...s, rows: s.rows.map((row) => row.map((b) => (b.id === buttonId ? { ...b, ...patch } : b))) } : s,
    ),
  };
}

export function addButton(schema: Schema, screenId: string, next: number): Made | null {
  const screen = schema.screens.find((s) => s.id === screenId);
  if (!screen || buttonCount(screen) >= BUTTONS_MAX) {
    return null;
  }
  const n = firstFree(next, schema);
  const id = `b${n}`;
  const button: ButtonDef = { id, text: NEW_BUTTON, action: { kind: 'menu' } };
  return {
    schema: { ...schema, screens: schema.screens.map((s) => (s.id === screenId ? { ...s, rows: [...s.rows, [button]] } : s)) },
    next: n + 1,
    id,
  };
}

export function removeButton(schema: Schema, screenId: string, buttonId: string): Schema {
  return {
    ...schema,
    screens: schema.screens.map((s) =>
      s.id === screenId ? { ...s, rows: s.rows.map((row) => row.filter((b) => b.id !== buttonId)).filter((row) => row.length > 0) } : s,
    ),
  };
}

export function keyRows(screen: ScreenDef): string[][] {
  return screen.rows.map((row) => row.map((b) => b.id));
}

export function withKeyRows(schema: Schema, screenId: string, rows: string[][]): Schema {
  return {
    ...schema,
    screens: schema.screens.map((s) => {
      if (s.id !== screenId) {
        return s;
      }
      const byId = new Map(s.rows.flat().map((b) => [b.id, b]));
      const next = rows
        .map((row) => row.map((id) => byId.get(id)).filter((b): b is ButtonDef => b !== undefined))
        .filter((row) => row.length > 0);
      return { ...s, rows: next };
    }),
  };
}

export function setSupport(schema: Schema, id: string | null): Schema {
  return { ...schema, entries: { ...schema.entries, support: id } };
}

export function defaultAction(kind: ActionKind, schema: Schema, screenId: string, env: Environment): Action {
  switch (kind) {
    case 'screen':
      return { kind, screen: schema.screens.find((s) => s.id !== screenId)?.id ?? '' };
    case 'url':
      return { kind, url: '' };
    case 'document':
      return { kind, document: env.documents[0]?.id ?? '' };
    case 'standard':
      return { kind, button: '' };
    default:
      return { kind } as Action;
  }
}

export function standardOf(action: Action, env: Environment): StandardOption | undefined {
  return action.kind === 'standard' ? env.standard.find((item) => item.key === action.button) : undefined;
}

export function actionPatch(kind: ActionKind, button: ButtonDef, schema: Schema, screenId: string, env: Environment): Partial<ButtonDef> {
  const action = defaultAction(kind, schema, screenId, env);
  return kind === 'standard' && button.text.trim() === NEW_BUTTON ? { action, text: '' } : { action };
}

function showOut(show: Show | undefined): Show | undefined {
  if (!show || show.when === 'always') {
    return undefined;
  }
  return show.when === 'module' ? { when: 'module', module: show.module } : { when: show.when };
}

function actionOut(action: Action): Action {
  switch (action.kind) {
    case 'screen':
      return { kind: 'screen', screen: action.screen };
    case 'url':
      return { kind: 'url', url: action.url };
    case 'document':
      return { kind: 'document', document: action.document };
    case 'standard':
      return { kind: 'standard', button: action.button };
    default:
      return { kind: action.kind } as Action;
  }
}

function buttonOut(button: ButtonDef): ButtonDef {
  const out: ButtonDef = { id: button.id, text: button.text, action: actionOut(button.action) };
  if (button.text_en) {
    out.text_en = button.text_en;
  }
  if (button.emoji_id) {
    out.emoji_id = button.emoji_id;
  }
  if (button.style) {
    out.style = button.style;
  }
  const show = showOut(button.show);
  if (show) {
    out.show = show;
  }
  return out;
}

export function cleanSchema(schema: Schema): Schema {
  const screens = schema.screens.map((screen) => {
    const out: ScreenDef = { id: screen.id, name: screen.name, text: screen.text, rows: [] };
    if (screen.text_en) {
      out.text_en = screen.text_en;
    }
    if (screen.image) {
      out.image = screen.image;
    }
    out.rows = screen.rows.filter((row) => row.length > 0).map((row) => row.map(buttonOut));
    return out;
  });
  return schema.entries.support ? { screens, entries: { support: schema.entries.support } } : { screens, entries: {} };
}

export function sameSchema(a: Schema, b: Schema): boolean {
  return JSON.stringify(cleanSchema(a)) === JSON.stringify(cleanSchema(b));
}

export function screenName(screen: ScreenDef | undefined): string {
  return screen?.name.trim() || 'Без названия';
}

export function actionText(action: Action, schema: Schema, env: Environment): string {
  switch (action.kind) {
    case 'screen': {
      const target = schema.screens.find((s) => s.id === action.screen);
      return target ? `Открывает экран «${screenName(target)}»` : 'Экран не выбран';
    }
    case 'url':
      return action.url.trim() ? `Открывает ${action.url.trim()}` : 'Ссылка не указана';
    case 'document': {
      const doc = env.documents.find((d) => d.id === action.document);
      return doc ? `Открывает документ «${doc.title}»` : 'Документ не выбран';
    }
    case 'standard': {
      const own = standardOf(action, env);
      return own ? `Штатная кнопка «${own.text}»` : 'Штатная кнопка не выбрана';
    }
    default:
      return ACTIONS.find((a) => a.kind === action.kind)?.label ?? '';
  }
}

export function sources(schema: Schema, id: string): string[] {
  const out: string[] = [];
  if (schema.entries.support === id) {
    out.push('кнопкой «Поддержка» в главном меню и командой /support');
  }
  for (const screen of schema.screens) {
    if (screen.id === id) {
      continue;
    }
    for (const button of screen.rows.flat()) {
      if (button.action.kind === 'screen' && button.action.screen === id) {
        out.push(`с экрана «${screenName(screen)}» кнопкой «${button.text.trim() || 'без подписи'}»`);
      }
    }
  }
  return out;
}

export function problemsOf(problems: Problem[], screenId: string): Problem[] {
  return problems.filter((p) => p.screen === screenId || p.screen === undefined);
}

export function supportScreenName(view: ScreensView | null): string | null {
  if (!view || view.off || !view.live?.enabled) {
    return null;
  }
  const id = view.live.schema.entries.support;
  const screen = view.live.schema.screens.find((s) => s.id === id);
  return screen ? screenName(screen) : null;
}
