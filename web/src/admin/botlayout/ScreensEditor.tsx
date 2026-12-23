import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import { Link } from 'react-router';
import { Icon } from '../../lib/icons';
import { dateTime } from '../../lib/format';
import { Switch } from '../ui';
import { applyMove, LINK_STYLES, moveTarget, placeText, project, type Lang, type Move, type Slot } from './model';
import {
  actionPatch,
  ACTIONS,
  buttonCount,
  BUTTONS_MAX,
  EMOJI_ID_MAX,
  keyRows,
  LABEL_MAX,
  NAME_MAX,
  patchButton,
  patchScreen,
  removeButton,
  SCREENS_MAX,
  screenName,
  setSupport,
  SHOWS,
  sources,
  standardOf,
  TEXT_MAX,
  withKeyRows,
  type ActionKind,
  type ButtonDef,
  type Environment,
  type Hidden,
  type Problem,
  type Schema,
  type ScreenDef,
  type ScreensView,
  type Shown,
  type ShowWhen,
} from './screens';
import { TgPreview } from './TgPreview';
import type { ScreensEditor } from './useScreensEditor';

const CAPTION_MAX = 1024;

const MOVES: Array<Array<{ move: Move; label: string }>> = [
  [
    { move: 'left', label: 'Левее' },
    { move: 'right', label: 'Правее' },
  ],
  [
    { move: 'up', label: 'В ряд выше' },
    { move: 'down', label: 'В ряд ниже' },
  ],
  [{ move: 'own', label: 'Отдельным рядом' }],
];

const KEY_MOVES: Record<string, Move> = { ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'up', ArrowDown: 'down' };

const LINKS: ActionKind[] = ['url', 'document', 'support_contact'];

function liveText(view: ScreensView, dirty: boolean): string {
  const parts: string[] = [];
  if (!view.live) {
    parts.push('Ещё ничего не опубликовано: клиенты видят обычного бота.');
  } else {
    const at = dateTime(view.live.at);
    parts.push(`Опубликована версия ${view.live.rev}, ${at.charAt(0).toLowerCase()}${at.slice(1)}.`);
    if (!view.live.enabled) {
      parts.push('Сейчас выключена: клиенты видят обычного бота.');
    } else if (view.off) {
      parts.push('Пока включено «Выключить у всех ботов», клиенты видят обычного бота.');
    }
  }
  if (dirty || (view.live && view.draft.changed)) {
    parts.push('В черновике есть изменения, клиенты их пока не видят.');
  }
  return parts.join(' ');
}

export function ScreensSection({ editor }: { editor: ScreensEditor }) {
  const { view } = editor;
  return (
    <section className="sec" aria-labelledby="sc-h">
      <div className="sec-head">
        <h2 id="sc-h" className="section-title">
          Свои экраны
        </h2>
        <span className="muted">После публикации экран можно добавить в главное меню через «Кнопка на свой экран» и в рассылку через «Раздел бота».</span>
      </div>
      {!view ? (
        <div className="row">
          <span className={editor.error ? 'err' : 'cap'}>{editor.error ?? 'Загружаем…'}</span>
        </div>
      ) : (
        <>
          {view.bots.length > 1 ? (
            <div className="row">
              <span className="rl">Бот</span>
              <div className="rc">
                <span className="segs" role="group" aria-label="Чьи экраны править">
                  {view.bots.map((bot) => (
                    <button
                      key={bot.bot_id}
                      type="button"
                      aria-pressed={bot.bot_id === view.bot_id}
                      disabled={editor.busy || (editor.dirty && bot.bot_id !== view.bot_id)}
                      onClick={() => editor.switchBot(bot.bot_id)}
                    >
                      {bot.primary && bot.title.startsWith('@') ? `${bot.title}, основной` : bot.title}
                    </button>
                  ))}
                </span>
                <span className="cap">{editor.dirty ? 'Сохраните или отмените изменения, чтобы перейти к другому боту.' : 'У каждого бота свои экраны и версии.'}</span>
              </div>
            </div>
          ) : null}
          <div className="toggle-row">
            <Switch
              on={view.live?.enabled ?? false}
              onToggle={() => void editor.setEnabled(!(view.live?.enabled ?? false))}
              label="Показывать свои экраны клиентам"
              disabled={editor.busy || !view.live}
            />
            <div>
              <b>Показывать клиентам</b>
              <span className="cap">{liveText(view, editor.dirty)}</span>
            </div>
          </div>
          <div className="toggle-row">
            <Switch on={view.off} onToggle={() => void editor.setOff(!view.off)} label="Выключить свои экраны у всех ботов" disabled={editor.busy} />
            <div>
              <b>Выключить у всех ботов</b>
              <span className={view.off ? 'warn-line' : 'cap'}>
                {view.off
                  ? 'Сейчас все боты показывают обычные экраны. Черновики и версии целы.'
                  : 'На случай ошибки: все боты сразу вернутся к обычным экранам, черновики и версии останутся.'}
              </span>
            </div>
          </div>
        </>
      )}
    </section>
  );
}

function labelFor(button: ButtonDef, lang: Lang, shown: Shown | undefined, hidden: Hidden | undefined): string {
  const own = (lang === 'en' && button.text_en?.trim() ? button.text_en : button.text).trim();
  return shown?.text || own || hidden?.text || 'Без подписи';
}

function kindOf(button: ButtonDef, shown: Shown | undefined): Slot['kind'] {
  if (shown?.target.kind === 'web_app') {
    return 'web_app';
  }
  return LINKS.includes(button.action.kind) || shown?.target.kind === 'url' ? 'link' : 'callback';
}

function slotOf(button: ButtonDef, label: string, shown: Shown | undefined): Slot {
  return {
    key: button.id,
    label,
    text: label,
    text_en: label,
    audience: 'all',
    show: 'all',
    when: '',
    off: null,
    hidden: false,
    hideable: true,
    style: button.style ?? null,
    emoji: Boolean(button.emoji_id),
    kind: kindOf(button, shown),
    web: null,
    web_note: null,
    shown: [],
  };
}

function actionNote(button: ButtonDef, env: Environment): { text: string; warn: boolean } | null {
  switch (button.action.kind) {
    case 'url':
      return { text: 'Сайт, канал или документ. Подойдут и t.me/… и @канал', warn: false };
    case 'document':
      return env.documents.length
        ? { text: 'Чтобы дать свой адрес вместо документа из настроек, выберите «Открывает ссылку»', warn: false }
        : { text: 'Документов нет: добавьте их в «Документы», иначе кнопка будет скрыта', warn: true };
    case 'support_contact':
      return env.support_link
        ? { text: `Ведёт на ${env.support_link}`, warn: false }
        : { text: 'Ссылка поддержки не указана в «Общих» настройках: кнопка будет скрыта', warn: true };
    case 'support_ticket':
      return env.tickets
        ? { text: 'Клиент напишет вопрос, ответ придёт сюда же, в бот', warn: false }
        : { text: 'Обращения в боте выключены: кнопка будет скрыта', warn: true };
    case 'documents':
      return env.documents.length
        ? { text: 'Обычный экран бота со списком документов', warn: false }
        : { text: 'Документов нет: кнопка будет скрыта', warn: true };
    case 'standard': {
      const own = standardOf(button.action, env);
      if (!own) {
        return { text: 'Например, «Язык» или «Вход по почте». Работает так же, как в главном меню', warn: false };
      }
      return own.off ? { text: `Кнопка будет скрыта. ${own.off}`, warn: true } : { text: `Видна: ${own.when.charAt(0).toLowerCase()}${own.when.slice(1)}`, warn: false };
    }
    case 'back':
      return { text: 'Вернёт на экран, с которого пришли, а если его нет — в главное меню', warn: false };
    case 'menu':
      return { text: 'Откроет главное меню бота', warn: false };
    default:
      return null;
  }
}

type CardProps = {
  editor: ScreensEditor;
  schema: Schema;
  screen: ScreenDef;
  button: ButtonDef;
  label: string;
  english: boolean;
  env: Environment;
  where: string | null;
  can: (move: Move) => boolean;
  onMove: (move: Move) => void;
  onClose: () => void;
};

function ButtonCard({ editor, schema, screen, button, label, english, env, where, can, onMove, onClose }: CardProps) {
  const change = (patch: Partial<Omit<ButtonDef, 'id'>>) => editor.edit((s) => patchButton(s, screen.id, button.id, patch));
  const action = button.action;
  const when: ShowWhen = button.show?.when ?? 'always';
  const showInfo = SHOWS.find((item) => item.when === when);
  const note = actionNote(button, env);
  const standard = standardOf(action, env);
  const others = schema.screens.filter((s) => s.id !== screen.id);
  const setWhen = (value: ShowWhen) => {
    if (value === 'module') {
      change({ show: { when: 'module', module: env.modules[0]?.id ?? '' } });
    } else {
      change({ show: { when: value } });
    }
  };
  return (
    <>
      <div className="kb-card-head">
        <span className="cap kb-kind">Кнопка</span>
        <span className="kb-card-title">
          <strong>{label}</strong>
          <button type="button" className="bt-reset hov" onClick={onClose}>
            Готово
          </button>
        </span>
        {where ? <span className="cap">{where}</span> : null}
      </div>
      <label className="kb-field">
        <span className="cap">Подпись</span>
        <input
          className="field"
          value={button.text}
          maxLength={LABEL_MAX}
          placeholder={action.kind === 'document' ? 'Пусто — название документа' : standard ? `Пусто — «${standard.text}»` : 'Например, Правила сервиса'}
          onChange={(e) => change({ text: e.target.value })}
        />
      </label>
      {english ? (
        <label className="kb-field">
          <span className="cap">Подпись на английском</span>
          <input
            className="field"
            value={button.text_en ?? ''}
            maxLength={LABEL_MAX}
            placeholder={button.text.trim() ? `Пусто — «${button.text.trim()}»` : standard ? `Пусто — «${standard.text_en}»` : 'Пусто — как по-русски'}
            onChange={(e) => change({ text_en: e.target.value })}
          />
        </label>
      ) : null}
      <label className="kb-field">
        <span className="cap">Код премиум-эмодзи</span>
        <input
          className="field mono"
          inputMode="numeric"
          value={button.emoji_id ?? ''}
          maxLength={EMOJI_ID_MAX}
          placeholder="Пусто — без эмодзи"
          onChange={(e) => change({ emoji_id: e.target.value.replace(/\s+/g, '') || null })}
        />
        <span className="cap">Только цифры: код присылает бот по команде /emoji</span>
      </label>
      <div className="kb-field">
        <span className="cap">Цвет</span>
        <span className="segs" role="group" aria-label={`Цвет кнопки «${label}»`}>
          {LINK_STYLES.map((style) => (
            <button key={style.label} type="button" aria-pressed={(button.style ?? null) === style.value} onClick={() => change({ style: style.value })}>
              {style.label}
            </button>
          ))}
        </span>
      </div>
      <label className="kb-field">
        <span className="cap">Что делает</span>
        <select
          className="field"
          value={action.kind}
          onChange={(e) => change(actionPatch(e.target.value as ActionKind, button, schema, screen.id, env))}
        >
          {ACTIONS.map((item) => (
            <option key={item.kind} value={item.kind}>
              {item.label}
            </option>
          ))}
        </select>
      </label>
      {action.kind === 'screen' ? (
        <label className="kb-field">
          <span className="cap">Какой экран</span>
          {others.length ? (
            <select className="field" value={action.screen} onChange={(e) => change({ action: { kind: 'screen', screen: e.target.value } })}>
              {action.screen === '' || !others.some((s) => s.id === action.screen) ? <option value="">Выберите экран</option> : null}
              {others.map((s) => (
                <option key={s.id} value={s.id}>
                  {screenName(s)}
                </option>
              ))}
            </select>
          ) : (
            <span className="warn-line">Других экранов пока нет: создайте новый кнопкой «+ Экран»</span>
          )}
        </label>
      ) : null}
      {action.kind === 'url' ? (
        <label className="kb-field">
          <span className="cap">Ссылка</span>
          <input
            className="field mono"
            inputMode="url"
            value={action.url}
            placeholder="https://… или @канал"
            onChange={(e) => change({ action: { kind: 'url', url: e.target.value } })}
          />
        </label>
      ) : null}
      {action.kind === 'document' && env.documents.length ? (
        <label className="kb-field">
          <span className="cap">Какой документ</span>
          <select className="field" value={action.document} onChange={(e) => change({ action: { kind: 'document', document: e.target.value } })}>
            {!env.documents.some((d) => d.id === action.document) ? <option value="">Выберите документ</option> : null}
            {env.documents.map((doc) => (
              <option key={doc.id} value={doc.id}>
                {doc.title}
              </option>
            ))}
          </select>
        </label>
      ) : null}
      {action.kind === 'standard' ? (
        <label className="kb-field">
          <span className="cap">Какая кнопка</span>
          <select className="field" value={action.button} onChange={(e) => change({ action: { kind: 'standard', button: e.target.value } })}>
            {standard ? null : <option value={action.button}>Выберите кнопку</option>}
            {env.standard.map((item) => (
              <option key={item.key} value={item.key}>
                {item.off ? `${item.text} — сейчас скрыта` : item.text}
              </option>
            ))}
          </select>
        </label>
      ) : null}
      {note ? <span className={note.warn ? 'warn-line' : 'cap'}>{note.text}</span> : null}
      <label className="kb-field">
        <span className="cap">Кому видна</span>
        <select className="field" value={when} onChange={(e) => setWhen(e.target.value as ShowWhen)}>
          {SHOWS.map((item) => (
            <option key={item.when} value={item.when} disabled={item.when === 'module' && env.modules.length === 0}>
              {item.label}
            </option>
          ))}
        </select>
        {showInfo?.hint ? <span className="cap">{showInfo.hint}</span> : null}
      </label>
      {button.show?.when === 'module' ? (
        <label className="kb-field">
          <span className="cap">Какой модуль</span>
          <select className="field" value={button.show.module} onChange={(e) => change({ show: { when: 'module', module: e.target.value } })}>
            {env.modules.map((module) => (
              <option key={module.id} value={module.id}>
                {module.enabled ? module.title : `${module.title} — выключен`}
              </option>
            ))}
          </select>
        </label>
      ) : null}
      <div className="kb-moves" role="group" aria-label={`Переставить «${label}»`}>
        {MOVES.map((pair, index) => (
          <div key={index} className={pair.length > 1 ? 'kb-pair' : 'kb-pair wide'}>
            {pair.map((item) => (
              <button key={item.move} type="button" className="b40 hov" disabled={!can(item.move)} onClick={() => onMove(item.move)}>
                {item.label}
              </button>
            ))}
          </div>
        ))}
      </div>
      <button
        type="button"
        className="bt-reset hov kb-remove"
        onClick={() => {
          editor.edit((s) => removeButton(s, screen.id, button.id));
          onClose();
        }}
      >
        Удалить кнопку
      </button>
    </>
  );
}

type ChecksProps = {
  problems: Problem[];
  hidden: Hidden[];
  schema: Schema;
  screenId: string;
  labelOf: (id: string) => string;
  onOpen: (id: string) => void;
  onPick: (id: string) => void;
};

type Group = { problem: Problem; buttons: string[] };

const SHOWN_NAMES = 3;

function groupProblems(problems: Problem[]): Group[] {
  const sorted = [...problems].sort((a, b) => Number(b.blocking) - Number(a.blocking));
  const groups: Group[] = [];
  for (const problem of sorted) {
    const same = problem.button
      ? groups.find((g) => g.buttons.length > 0 && g.problem.screen === problem.screen && g.problem.message === problem.message && g.problem.blocking === problem.blocking)
      : undefined;
    if (same && problem.button) {
      same.buttons.push(problem.button);
    } else {
      groups.push({ problem, buttons: problem.button ? [problem.button] : [] });
    }
  }
  return groups;
}

function Checks({ problems, hidden, schema, screenId, labelOf, onOpen, onPick }: ChecksProps) {
  const groups = groupProblems(problems);
  const names = (screen: ScreenDef, ids: string[], own: boolean) => {
    const shown = ids.slice(0, SHOWN_NAMES);
    const rest = ids.length - shown.length;
    return (
      <>
        {shown.map((id, index) => {
          const name = own ? labelOf(id) : screen.rows.flat().find((b) => b.id === id)?.text.trim() || 'Без подписи';
          return (
            <span key={id}>
              {index > 0 ? ', ' : ''}
              {own ? (
                <button type="button" className="sc-goto hov" onClick={() => onPick(id)}>
                  «{name}»
                </button>
              ) : (
                `«${name}»`
              )}
            </span>
          );
        })}
        {rest > 0 ? ` и ещё ${rest}` : ''}
      </>
    );
  };
  const where = ({ problem, buttons }: Group) => {
    const screen = problem.screen ? schema.screens.find((s) => s.id === problem.screen) : undefined;
    if (!screen) {
      return null;
    }
    const own = screen.id === screenId;
    const many = buttons.length > 1;
    if (own && !buttons.length) {
      return null;
    }
    return (
      <>
        {own ? null : (
          <button type="button" className="sc-goto hov" onClick={() => onOpen(screen.id)}>
            Экран «{screenName(screen)}»
          </button>
        )}
        {buttons.length ? (
          <>
            {own ? (many ? 'Кнопки ' : '') : many ? ', кнопки ' : ', кнопка '}
            {names(screen, buttons, own)}
          </>
        ) : null}
        {': '}
      </>
    );
  };
  return (
    <section className="sec" aria-labelledby="sc-check-h">
      <div className="sec-head">
        <h3 id="sc-check-h" className="section-title">
          Проверка черновика
        </h3>
      </div>
      <div className="sc-checks">
        {groups.length === 0 ? (
          <div className="sc-check">
            <span className="sc-mark ok">Готово</span>
            <span>Ошибок нет, черновик можно публиковать</span>
          </div>
        ) : null}
        {groups.map((group, index) => {
          const prefix = where(group);
          const message = group.problem.message;
          return (
            <div key={index} className="sc-check">
              <span className={group.problem.blocking ? 'sc-mark bad' : 'sc-mark warn'}>{group.problem.blocking ? 'Ошибка' : 'Заметка'}</span>
              <span>
                {prefix}
                {prefix ? message.charAt(0).toLowerCase() + message.slice(1) : message}
              </span>
            </div>
          );
        })}
        {hidden.map((item) => (
          <div key={item.button} className="sc-check">
            <span className="sc-mark warn">Скрыта</span>
            <span>
              <button type="button" className="sc-goto hov" onClick={() => onPick(item.button)}>
                «{item.text || labelOf(item.button)}»
              </button>
              {' — '}
              {item.why}
            </span>
          </div>
        ))}
      </div>
    </section>
  );
}

type EditorProps = {
  menuLabels: string[];
  editor: ScreensEditor;
  screenId: string;
  brand: string;
  phone: boolean;
  onOpen: (id: string | null) => void;
};

export function ScreenEditor({ editor, screenId, menuLabels, brand, phone, onOpen }: EditorProps) {
  const [selected, setSelected] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const [said, setSaid] = useState('');
  const area = useRef<HTMLTextAreaElement>(null);
  const stage = useRef<HTMLDivElement>(null);
  const sheet = useRef<HTMLDivElement>(null);
  const refocus = useRef<string | null>(null);
  const { view, schema, preview } = editor;

  useEffect(() => {
    if (!phone || !selected || !stage.current || !sheet.current) {
      return;
    }
    const key = stage.current.querySelector(`[data-key="${CSS.escape(selected)}"]`);
    if (!key) {
      return;
    }
    const box = key.getBoundingClientRect();
    const room = sheet.current.getBoundingClientRect().top - 16;
    if (box.bottom > room || box.top < 16) {
      window.scrollBy({ top: box.bottom - room + Math.max(0, (room - 16 - box.height) / 2) });
    }
  }, [phone, selected, schema]);

  useEffect(() => {
    const key = refocus.current;
    if (!key || !stage.current) {
      return;
    }
    refocus.current = null;
    stage.current.querySelector<HTMLButtonElement>(`[data-key="${CSS.escape(key)}"]`)?.focus();
  });

  if (!view || !schema) {
    return null;
  }
  const screen = schema.screens.find((s) => s.id === screenId);
  if (!screen) {
    return null;
  }
  const env = view.environment;
  const english = env.english;
  const lang: Lang = english ? editor.locale : 'ru';
  const shown = preview?.screens.find((s) => s.id === screenId);
  const shownById = new Map((shown?.rendered.rows ?? []).flat().map((b) => [b.button, b]));
  const hiddenList = shown?.rendered.hidden ?? [];
  const hiddenById = new Map(hiddenList.map((h) => [h.button, h]));
  const labels = new Map(screen.rows.flat().map((b) => [b.id, labelFor(b, lang, shownById.get(b.id), hiddenById.get(b.id))]));
  const slots = screen.rows.map((row) => row.map((b) => slotOf(b, labels.get(b.id) ?? '', shownById.get(b.id))));
  const keys = keyRows(screen);
  const projection = project(keys, () => true);
  const pick = selected ? screen.rows.flat().find((b) => b.id === selected) : undefined;
  const from = [...menuLabels.map((label) => `кнопкой «${label}» в главном меню`), ...sources(schema, screen.id)];
  const bound = schema.entries.support === screen.id;
  const boundOther = !bound && schema.entries.support ? schema.screens.find((s) => s.id === schema.entries.support) : undefined;
  const text = lang === 'en' ? (screen.text_en ?? '') : screen.text;
  const max = screen.image ? CAPTION_MAX : TEXT_MAX;
  const problems = preview?.problems ?? view.problems;
  const blocking = problems.some((p) => p.blocking);
  const canPublish = !blocking && (editor.dirty || view.draft.changed || !view.live) && schema.screens.length > 0;
  const past = view.history[0];
  const image = env.images.find((item) => item.slot === screen.image);

  const setRows = (rows: string[][], key: string) => {
    editor.edit((s) => withKeyRows(s, screen.id, rows));
    const where = placeText(rows, key);
    if (where) {
      setSaid(`«${labels.get(key) ?? ''}»: ${where.toLowerCase()}`);
    }
  };
  const move = (key: string, how: Move) => {
    const rows = applyMove(keys, projection, key, how);
    if (JSON.stringify(rows) !== JSON.stringify(keys)) {
      setRows(rows, key);
    }
  };
  const can = (how: Move) => pick !== undefined && moveTarget(keys, projection, pick.id, how) !== null;
  const onKey = (key: string, event: KeyboardEvent<HTMLButtonElement>) => {
    if (event.key === 'Escape') {
      setSelected(null);
      return;
    }
    const how = KEY_MOVES[event.key];
    if (!how || selected !== key) {
      return;
    }
    event.preventDefault();
    refocus.current = key;
    move(key, how);
  };
  const setText = (value: string) => editor.edit((s) => patchScreen(s, screen.id, lang === 'en' ? { text_en: value } : { text: value }));
  const insert = (name: string) => {
    const token = `{${name}}`;
    const box = area.current;
    if (!box) {
      setText(text + token);
      return;
    }
    const start = box.selectionStart ?? text.length;
    const end = box.selectionEnd ?? text.length;
    setText(text.slice(0, start) + token + text.slice(end));
    window.requestAnimationFrame(() => {
      box.focus();
      box.setSelectionRange(start + token.length, start + token.length);
    });
  };
  const addButton = () => {
    const id = editor.newButton(screen.id);
    if (id) {
      setSelected(id);
      setSaid('Кнопка добавлена отдельным рядом в конец экрана');
    }
  };
  const copyScreen = () => {
    const id = editor.copy(screen.id);
    if (id) {
      onOpen(id);
    }
  };
  const card = pick ? (
    <ButtonCard
      key={pick.id}
      editor={editor}
      schema={schema}
      screen={screen}
      button={pick}
      label={labels.get(pick.id) ?? ''}
      english={english}
      env={env}
      where={placeText(keys, pick.id)}
      can={can}
      onMove={(how) => move(pick.id, how)}
      onClose={() => setSelected(null)}
    />
  ) : null;
  const removeScreen = () => {
    const index = schema.screens.findIndex((s) => s.id === screen.id);
    const neighbour = schema.screens[index + 1] ?? schema.screens[index - 1];
    editor.remove(screen.id);
    onOpen(neighbour && neighbour.id !== screen.id ? neighbour.id : null);
  };

  return (
    <>
      <section className="sec" aria-labelledby="sc-screen-h">
        <div className="sc-head">
          <div>
            <h2 id="sc-screen-h" className="section-title">
              Экран «{screenName(screen)}»
            </h2>
            <span className="muted">{from.length ? `Открывается ${from.join('; ')}` : 'После публикации можно выбрать в главном меню или рассылке. Кнопки внутри других экранов добавляются отдельно.'}</span>
          </div>
          <div className="sc-actions">
            <button type="button" className="btn-line hov b40" onClick={copyScreen} disabled={schema.screens.length >= SCREENS_MAX}>
              Копировать
            </button>
            <button type="button" className="bt-reset hov" onClick={removeScreen}>
              Удалить
            </button>
          </div>
        </div>
        <div className="row">
          <label className="rl" htmlFor="sc-name">
            Название для себя
          </label>
          <div className="rc">
            <input id="sc-name" className="field" value={screen.name} maxLength={NAME_MAX} onChange={(e) => editor.edit((s) => patchScreen(s, screen.id, { name: e.target.value }))} />
            <span className="cap">Клиенты его не видят, оно нужно, чтобы различать экраны</span>
          </div>
        </div>
        <div className="toggle-row">
          <Switch
            on={bound}
            onToggle={() => editor.edit((s) => setSupport(s, bound ? null : screen.id))}
            label={`Открывать экран «${screenName(screen)}» кнопкой «Поддержка» и командой /${env.command}`}
          />
          <div>
            <b>Открывать кнопкой «Поддержка» и /{env.command}</b>
            <span className="cap">
              {bound
                ? `Кнопка «Поддержка» в главном меню и команда /${env.command} откроют этот экран. Обращение начнётся, только когда клиент нажмёт кнопку с действием «Начинает обращение в боте».`
                : boundOther
                  ? `Сейчас они открывают экран «${screenName(boundOther)}».`
                  : `Сейчас они работают как обычно. Команда /${env.command} попадёт в меню команд бота, когда экран опубликуют.`}
            </span>
          </div>
        </div>
        <div className="row">
          <label className="rl" htmlFor="sc-text">
            Текст
          </label>
          <div className="rc">
            {english ? (
              <span className="sc-lang">
                <span className="segs" role="group" aria-label="Язык текста и предпросмотра">
                  {(['ru', 'en'] as Lang[]).map((value) => (
                    <button key={value} type="button" aria-pressed={lang === value} onClick={() => editor.setLocale(value)}>
                      {value === 'ru' ? 'RU' : 'EN'}
                    </button>
                  ))}
                </span>
                <span className="cap">Жирный, курсив, ссылки и премиум-эмодзи — как в «Тексты и кнопки»</span>
              </span>
            ) : (
              <span className="cap">Жирный, курсив, ссылки и премиум-эмодзи — как в «Тексты и кнопки»</span>
            )}
            <textarea
              id="sc-text"
              ref={area}
              className="field bt-text"
              rows={Math.min(12, Math.max(4, text.split('\n').length + 1))}
              value={text}
              lang={lang}
              placeholder={lang === 'en' ? 'Пусто — англоязычные клиенты увидят русский текст' : 'Что увидит клиент'}
              onChange={(e) => setText(e.target.value)}
              spellCheck
            />
            <span className="bt-vars" aria-label="Подстановки">
              {env.variables.map((v) => (
                <button key={v.name} type="button" className="bt-chip hov" title={v.hint} onClick={() => insert(v.name)}>
                  {`{${v.name}}`}
                  <span className="bt-chip-hint">{v.hint}</span>
                </button>
              ))}
            </span>
            <span className="bt-meta">
              <span className="cap">{screen.image ? `С картинкой Telegram показывает до ${CAPTION_MAX} знаков` : ''}</span>
              <span className="cap num">
                {[...text].length} / {max}
              </span>
            </span>
          </div>
        </div>
        <div className="row">
          <label className="rl" htmlFor="sc-image">
            Картинка
          </label>
          <div className="rc">
            <select
              id="sc-image"
              className="field"
              value={screen.image ?? ''}
              onChange={(e) => editor.edit((s) => patchScreen(s, screen.id, { image: e.target.value || null }))}
            >
              <option value="">Без картинки</option>
              {env.images.map((item) => (
                <option key={item.slot} value={item.slot}>
                  {item.title}
                </option>
              ))}
            </select>
            <span className="cap">
              {env.images.length ? 'Берётся из загруженных в ' : 'Картинок пока нет, их загружают в '}
              <Link to="/admin/settings/bot/images">«Картинки»</Link>
            </span>
          </div>
        </div>
      </section>

      <div className="kb-states">
        <span className="segs" role="group" aria-label="Как увидит клиент">
          {env.variants.map((item) => (
            <button key={item.id} type="button" aria-pressed={editor.variant === item.id} onClick={() => editor.setVariant(item.id)}>
              {item.title}
            </button>
          ))}
        </span>
      </div>

      <div className="kb-grid">
        <div className="kb-stage" ref={stage}>
          {image && shown?.photo ? <span className="cap">Сообщение уйдёт с картинкой «{image.title}»</span> : null}
          <TgPreview
            html={shown?.rendered.text ?? ''}
            rows={slots}
            lang={lang}
            brand={brand}
            empty="На экране нет кнопок"
            marks={{ selected, faded: (slot) => hiddenById.has(slot.key) }}
            events={{ onPick: (key) => setSelected(key === selected ? null : key), onKeyDown: onKey }}
            after={
              buttonCount(screen) < BUTTONS_MAX ? (
                <button type="button" className="kb-add" onClick={addButton}>
                  <Icon name="plus" size={16} />
                  Кнопка
                </button>
              ) : (
                <span className="tg-empty">На экране уже {BUTTONS_MAX} кнопки</span>
              )
            }
          />
          <p className="cap">Бледные кнопки этот клиент не видит. Нажмите кнопку, чтобы поменять подпись, действие или место; нажатую двигают и стрелками.</p>
          <span className="sr-only" role="status" aria-live="polite">
            {said}
          </span>
        </div>
        <div className="kb-side">
          {phone ? null : pick ? (
            <aside className="sec kb-card" aria-label={`Кнопка «${labels.get(pick.id) ?? ''}»`}>
              {card}
            </aside>
          ) : (
            <aside className="sec kb-card">
              <p className="cap kb-card-empty">
                Нажмите кнопку в предпросмотре, чтобы поменять подпись, действие, место или кому она видна. Нажатую кнопку двигают и клавишами со стрелками.
              </p>
            </aside>
          )}
          <Checks
            problems={problems}
            hidden={hiddenList}
            schema={schema}
            screenId={screen.id}
            labelOf={(id) => labels.get(id) ?? 'Без подписи'}
            onOpen={(id) => onOpen(id)}
            onPick={(id) => setSelected(id)}
          />
        </div>
      </div>

      <div className="save-row bt-save kb-save sc-save">
        <button type="button" className="btn-main btn" onClick={() => void editor.save()} disabled={editor.busy || !editor.dirty}>
          {editor.busy ? 'Сохраняем…' : 'Сохранить черновик'}
        </button>
        <button type="button" className="btn-line hov" onClick={() => void editor.publish()} disabled={editor.busy || !canPublish}>
          Опубликовать
        </button>
        {past && !asking ? (
          <button type="button" className="bt-reset hov" onClick={() => setAsking(true)} disabled={editor.busy} title="Вернуть предыдущую версию">
            Вернуть версию {past.rev}
          </button>
        ) : null}
        {past && asking ? (
          <span className="sc-ask">
            <span className="cap">Клиенты снова увидят версию {past.rev}, черновик не изменится.</span>
            <button
              type="button"
              className="btn-line hov"
              disabled={editor.busy}
              onClick={() => {
                setAsking(false);
                void editor.rollback();
              }}
            >
              Вернуть
            </button>
            <button type="button" className="bt-reset hov" onClick={() => setAsking(false)}>
              Не нужно
            </button>
          </span>
        ) : null}
        {editor.dirty ? (
          <button type="button" className="bt-reset hov" onClick={editor.discard} disabled={editor.busy}>
            Отменить изменения
          </button>
        ) : null}
        <span role="status" className={editor.status?.bad ? 'bad' : undefined}>
          {editor.status?.text ?? (blocking ? 'Есть ошибки: исправьте их, чтобы опубликовать' : editor.dirty ? 'Есть несохранённые изменения' : '')}
        </span>
      </div>

      {phone && pick ? (
        <>
          <div className="kb-room" aria-hidden="true" />
          <div className="kb-sheet" ref={sheet} role="dialog" aria-label={`Кнопка «${labels.get(pick.id) ?? ''}»`}>
            {card}
          </div>
        </>
      ) : null}
    </>
  );
}
