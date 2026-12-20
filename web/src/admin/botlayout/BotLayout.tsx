import { useEffect, useRef, useState, type DragEvent, type KeyboardEvent } from 'react';
import { Link, useSearchParams } from 'react-router';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { Switch } from '../ui';
import '../form.css';
import { BotTabs } from '../pages/BotTabs';
import { SettingsLayout } from '../pages/SettingsLayout';
import {
  admits,
  applyMove,
  arrange,
  canChoose,
  dropTarget,
  gapTarget,
  hiddenTwin,
  keyboardFor,
  kindIn,
  LINK_STYLES,
  linkProblem,
  MENU_MODES,
  messageFor,
  moveTarget,
  opensText,
  pack,
  place,
  placeText,
  project,
  sameRows,
  savedReferral,
  SCREEN_KEYS,
  SHOW_OPTIONS,
  splitParts,
  spread,
  STATE_LABEL,
  statesOf,
  type Audience,
  type ClientState,
  type Draft,
  type Lang,
  type LayoutView,
  type LinkButton,
  type Move,
  type ScreenKey,
  type ScreenView,
  type Slot,
  type Target,
  webOn,
  withConnect,
  withLinks,
  withModuleLabels,
  withReferral,
} from './model';
import { BuySection } from './BuySection';
import { CommandsSection } from './CommandsSection';
import { ConnectSection } from './ConnectSection';
import { ReferralSection } from './ReferralSection';
import { SCREENS_MAX, screenName, supportScreenName, type ScreensView } from './screens';
import { ScreenEditor, ScreensSection } from './ScreensEditor';
import { labelOf, TgPreview } from './TgPreview';
import { useLayoutEditor } from './useLayoutEditor';
import { useScreensEditor } from './useScreensEditor';
import './bot-layout.css';

type Mode = 'all' | ClientState;
type Drop = { key: string; after: boolean } | { gap: number } | null;

type MoveButton = { move: Move; label: string; icon?: 'chevron-left' | 'chevron-right' | 'arrow-up' | 'arrow-down'; after?: boolean };

const MOVES: MoveButton[][] = [
  [
    { move: 'left', label: 'Левее', icon: 'chevron-left' },
    { move: 'right', label: 'Правее', icon: 'chevron-right', after: true },
  ],
  [
    { move: 'up', label: 'В ряд выше', icon: 'arrow-up' },
    { move: 'down', label: 'В ряд ниже', icon: 'arrow-down' },
  ],
  [{ move: 'own', label: 'Отдельным рядом' }],
];

const KEY_MOVES: Record<string, Move> = { ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'up', ArrowDown: 'down' };

const SPREAD = [
  { n: 1, label: 'по одной' },
  { n: 2, label: 'по две' },
  { n: 3, label: 'по три' },
];

function showTab(button: HTMLButtonElement | null) {
  const strip = button?.parentElement;
  if (!button || !strip || strip.scrollWidth <= strip.clientWidth) return;
  const tab = button.getBoundingClientRect();
  const view = strip.getBoundingClientRect();
  strip.scrollLeft += tab.left - view.left - (view.width - tab.width) / 2;
}

function allKeys(screen: ScreenView, draft: Draft): Slot[][] {
  const present: Array<[string, Slot]> = screen.slots.map((slot) => [slot.key, slot]);
  return draft.custom || screen.packed === null ? arrange(draft.rows, present) : pack(present, screen.packed);
}

function LinkFields({ link, view, screens, english, onChange }: { screens: ScreensView | null; link: LinkButton; view: LayoutView; english: boolean; onChange: (patch: Partial<Pick<LinkButton, 'text' | 'text_en' | 'url' | 'open_screen' | 'style'>>) => void }) {
  const problem = linkProblem(link, view.link_text_max);
  const choices = screens?.published_screens ?? [];
  const current = choices.find(([key]) => key === link.open_screen);
  const missing = !!screens && !!link.open_screen && !current;
  return (
    <div className="kb-own">
      {link.open_screen !== undefined ? (
        <label className="kb-field">
          <span className="cap">Свой экран</span>
          <select
            className="field"
            value={link.open_screen}
            onChange={(event) => onChange({ open_screen: event.target.value })}
          >
            {!current && <option value={link.open_screen} disabled>{missing ? 'Экран недоступен' : 'Выберите экран'}</option>}
            {choices.map(([key, name]) => {
              const bot = screens?.bots.find((item) => item.bot_id === Number(key.split(':')[2]));
              return <option key={key} value={key}>{bot && screens && screens.bots.length > 1 ? `${name} · ${bot.title}` : name}</option>;
            })}
          </select>
          {missing ? <span className="err">Кнопка скрыта. Опубликуйте экран или выберите другой.</span> : null}
        </label>
      ) : null}
      <label className="kb-field">
        <span className="cap">Надпись</span>
        <input
          className="field"
          value={link.text}
          maxLength={view.link_text_max}
          placeholder={link.open_screen !== undefined ? 'Например, 🎁 Розыгрыш' : 'Например, Наш сайт'}
          autoFocus={link.open_screen === undefined && link.text === '' && link.url === ''}
          onChange={(e) => onChange({ text: e.target.value })}
        />
      </label>
      {english ? (
        <label className="kb-field">
          <span className="cap">Надпись на английском</span>
          <input
            className="field"
            value={link.text_en}
            maxLength={view.link_text_max}
            placeholder={link.text.trim() ? `Пусто — «${link.text.trim()}»` : 'Пусто — как по-русски'}
            onChange={(e) => onChange({ text_en: e.target.value })}
          />
        </label>
      ) : null}
      {link.open_screen === undefined ? (
        <label className="kb-field">
          <span className="cap">Ссылка</span>
          <input
            className="field mono"
            value={link.url}
            inputMode="url"
            maxLength={view.link_url_max}
            placeholder="https://… или tg://proxy?…"
            onChange={(e) => onChange({ url: e.target.value })}
          />
          <span className="cap">Сайт, канал, прокси Telegram или документ. Подойдут и t.me/… и @канал</span>
        </label>
      ) : null}
      <div className="kb-field">
        <span className="cap">Цвет</span>
        <span className="segs" role="group" aria-label="Цвет кнопки">
          {LINK_STYLES.map((style) => (
            <button key={style.label} type="button" aria-pressed={link.style === style.value} onClick={() => onChange({ style: style.value })}>
              {style.label}
            </button>
          ))}
        </span>
      </div>
      {problem && (link.text.trim() || link.url.trim()) ? <span className="err">{problem}</span> : null}
    </div>
  );
}

function AudienceSegs({ value, name, onChange }: { value: Audience; name: string; onChange: (value: Audience) => void }) {
  const current = SHOW_OPTIONS.find((option) => option.value === value) ?? SHOW_OPTIONS[0];
  return (
    <div className="kb-field">
      <span className="cap">Кому показывать</span>
      <span className="segs kb-who" role="group" aria-label={`Кому показывать кнопку «${name}»`}>
        {SHOW_OPTIONS.map((option) => (
          <button key={option.value} type="button" aria-pressed={value === option.value} onClick={() => onChange(option.value)}>
            {option.label}
          </button>
        ))}
      </span>
      {current ? <span className="cap">{current.hint}</span> : null}
    </div>
  );
}

function hiddenWhy(slot: Slot, hidden: boolean, state: ClientState, show: Audience): string {
  if (hidden) {
    return 'скрыта: включите «Показывать в боте»';
  }
  if (slot.off) {
    return slot.off.charAt(0).toLowerCase() + slot.off.slice(1);
  }
  if (slot.audience === 'subscribed') {
    return 'появится, когда будет подписка';
  }
  if (slot.audience === 'unsubscribed') {
    return state === 'new' ? 'этому клиенту сейчас не нужна' : 'видна только тем, у кого нет подписки';
  }
  if (!admits(show, state)) {
    return show === 'subscribed' ? 'показывается только клиентам с подпиской' : 'показывается только клиентам без подписки';
  }
  return 'этому клиенту не видна';
}

export function SettingsBotLayout() {
  const editor = useLayoutEditor();
  const screens = useScreensEditor();
  const [custom, setCustom] = useState<string | null>(null);
  const phone = usePhone();
  const [params] = useSearchParams();
  const [screenKey, setScreenKey] = useState<ScreenKey>(() => SCREEN_KEYS.find((key) => key === params.get('screen')) ?? 'menu');
  const [mode, setMode] = useState<Mode>('all');
  const [lang, setLang] = useState<Lang>('ru');
  const [selected, setSelected] = useState<string | null>(null);
  const [dragging, setDragging] = useState<string | null>(null);
  const [drop, setDrop] = useState<Drop>(null);
  const [said, setSaid] = useState('');
  const refocus = useRef<string | null>(null);
  const stage = useRef<HTMLDivElement>(null);
  const sheet = useRef<HTMLDivElement>(null);

  const { view, drafts } = editor;
  const saved = view?.screens.find((s) => s.key === screenKey) ?? null;
  const layout = saved && view ? withReferral(withConnect(withLinks(saved, editor.links), view.connect, editor.connect), editor.withdrawAlways) : null;
  const screen = layout ? withModuleLabels(layout, view?.module_buttons, editor.moduleLabels) : null;
  const draft = drafts?.[screenKey] ?? null;

  useEffect(() => {
    const key = refocus.current;
    if (!key || !stage.current) {
      return;
    }
    refocus.current = null;
    stage.current.querySelector<HTMLButtonElement>(`[data-key="${CSS.escape(key)}"]`)?.focus();
  });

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
  }, [phone, selected, draft]);

  if (!view || !screen || !draft) {
    return (
      <SettingsLayout>
        <BotTabs />
        {editor.error ? (
          <p className="err" role="alert">
            {editor.error}
          </p>
        ) : (
          <p className="muted">Загружаем кнопки бота…</p>
        )}
      </SettingsLayout>
    );
  }

  const english = view.english;
  const shownLang: Lang = english ? lang : 'ru';
  const isHidden = (slot: Slot) => editor.isHidden(slot.key, slot.hidden);
  const showOf = (slot: Slot): Audience => (slot.own ? slot.show : editor.showOf(slot.key, slot.show));
  const bySlot = new Map(screen.slots.map((slot) => [slot.key, slot]));
  const keyboard = mode === 'all' ? allKeys(screen, draft) : keyboardFor(screen, draft, mode, editor.hidden, editor.shows);
  const shownKeys = keyboard.map((row) => row.map((slot) => slot.key));
  const visible = (key: string) => {
    const slot = bySlot.get(key);
    return mode === 'all' || (slot !== undefined && slot.shown.includes(mode) && !isHidden(slot) && admits(showOf(slot), mode));
  };
  const web = webOn(view, editor.menuMode);
  const marked = screenKey === 'menu' ? keyboard.map((row) => row.map((slot) => ({ ...slot, kind: kindIn(slot, web) }))) : keyboard;
  const preview = splitParts(marked, draft.custom ? null : screen.packed);
  const previewKeys = preview.map((row) => row.map((slot) => slot.key));
  const modeText = MENU_MODES.find((item) => item.mode === editor.menuMode)?.text ?? '';
  const projection = project(draft.rows, visible);
  const pick = selected ? (bySlot.get(selected) ?? null) : null;
  const pickShown = pick !== null && shownKeys.some((row) => row.includes(pick.key));
  const notShown = mode === 'all' ? [] : screen.slots.filter((slot) => !visible(slot.key));
  const changedHere =
    draft.custom !== screen.custom ||
    !sameRows(draft.rows, screen.rows) ||
    editor.modeChanged ||
    (screenKey === 'menu' && (editor.moduleCount > 0 || editor.trialChanged)) ||
    (screenKey === 'connect' && editor.connectChanged) ||
    (screenKey === 'referral' && editor.alwaysChanged) ||
    JSON.stringify(screen.links) !== JSON.stringify(saved?.links ?? []) ||
    screen.slots.some((slot) => editor.hidden[slot.key] !== undefined && editor.hidden[slot.key] !== slot.hidden) ||
    screen.slots.some((slot) => !slot.own && editor.shows[slot.key] !== undefined && editor.shows[slot.key] !== slot.show);
  const pickLink = pick?.own ? (editor.links.find((link) => link.key === pick.key) ?? null) : null;
  const pickTwin = pick && !isHidden(pick) ? hiddenTwin(view, pick, isHidden) : null;
  const canAdd = screen.links.length < view.links_max;
  const addOwn = (ownScreen = false) => {
    const key = editor.addLink(screenKey, ownScreen);
    if (key) {
      setSelected(key);
      setSaid(`Своя кнопка добавлена в конец экрана «${screen.title}»`);
    }
  };
  const standardNow = !draft.custom && sameRows(draft.rows, screen.standard);
  const seen = { ...view, screens: view.screens.map((s) => (s.key === screenKey ? { ...screen, slots: screen.slots.map((slot) => ({ ...slot, hidden: isHidden(slot) })) } : s)) };
  const text = messageFor(seen, screenKey, mode === 'all' ? 'active' : mode, shownLang);
  const supportName = supportScreenName(screens.view);
  const supportBot = screens.view && screens.view.bots.length > 1 ? screens.view.bots.find((b) => b.bot_id === screens.view?.bot_id)?.title : undefined;

  const commit = (rows: string[][], key: string) => {
    if (sameRows(rows, draft.rows)) {
      return;
    }
    editor.setRows(screenKey, rows);
    const after = project(rows, visible).rows;
    const where = placeText(after, key);
    const slot = bySlot.get(key);
    if (where && slot) {
      setSaid(`«${labelOf(slot, shownLang)}»: ${where.toLowerCase()}`);
    }
  };

  const move = (key: string, how: Move) => commit(applyMove(draft.rows, projection, key, how), key);

  const can = (how: Move) => pick !== null && pickShown && moveTarget(draft.rows, projection, pick.key, how) !== null;

  const switchScreen = (key: ScreenKey) => {
    setScreenKey(key);
    setSelected(null);
    const next = view.screens.find((s) => s.key === key);
    if (mode !== 'all' && next && (next.states.length < 2 || !next.states.includes(mode))) {
      setMode('all');
    }
  };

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

  const onDragStart = (key: string, event: DragEvent<HTMLButtonElement>) => {
    event.dataTransfer.effectAllowed = 'move';
    event.dataTransfer.setData('text/plain', key);
    setDragging(key);
    setSelected(key);
  };

  const onDragEnd = () => {
    setDragging(null);
    setDrop(null);
  };

  const onDragOverKey = (over: string, event: DragEvent<HTMLButtonElement>) => {
    if (!dragging) {
      return;
    }
    const box = event.currentTarget.getBoundingClientRect();
    const after = event.clientX > box.left + box.width / 2;
    if (dropTarget(draft.rows, dragging, over, after)) {
      event.preventDefault();
      event.dataTransfer.dropEffect = 'move';
      if (!drop || !('key' in drop) || drop.key !== over || drop.after !== after) {
        setDrop({ key: over, after });
      }
    } else if (drop) {
      setDrop(null);
    }
  };

  const finish = (key: string, target: Target | null) => {
    if (target) {
      commit(place(draft.rows, key, target), key);
    }
    onDragEnd();
  };

  const onDropKey = (over: string, event: DragEvent<HTMLButtonElement>) => {
    event.preventDefault();
    if (!dragging) {
      return;
    }
    const box = event.currentTarget.getBoundingClientRect();
    finish(dragging, dropTarget(draft.rows, dragging, over, event.clientX > box.left + box.width / 2));
  };

  const gap = (index: number) =>
    dragging ? (
      <div
        className={drop && 'gap' in drop && drop.gap === index ? 'kb-gap on' : 'kb-gap'}
        onDragOver={(event) => {
          event.preventDefault();
          event.dataTransfer.dropEffect = 'move';
          if (!drop || !('gap' in drop) || drop.gap !== index) {
            setDrop({ gap: index });
          }
        }}
        onDragLeave={() => setDrop(null)}
        onDrop={(event) => {
          event.preventDefault();
          if (dragging) {
            finish(dragging, gapTarget(draft.rows, previewKeys, index));
          }
        }}
      >
        <span>Новый ряд</span>
      </div>
    ) : null;

  const reach = (slot: Slot) => statesOf(slot, showOf(slot)).length;
  const partial = (slot: Slot) => mode === 'all' && reach(slot) > 0 && reach(slot) < screen.states.length;
  const faded = (slot: Slot) => mode === 'all' && (reach(slot) === 0 || isHidden(slot));

  const moves = (slot: Slot) =>
    pickShown ? (
      <div className="kb-moves" role="group" aria-label={`Переставить «${labelOf(slot, shownLang)}»`}>
        {MOVES.map((pair, index) => (
          <div key={index} className={pair.length > 1 ? 'kb-pair' : 'kb-pair wide'}>
            {pair.map((item) => (
              <button key={item.move} type="button" className="b40 hov" disabled={!can(item.move)} onClick={() => move(slot.key, item.move)}>
                {item.icon && !item.after ? <Icon name={item.icon} size={18} /> : null}
                {item.label}
                {item.icon && item.after ? <Icon name={item.icon} size={18} /> : null}
              </button>
            ))}
          </div>
        ))}
      </div>
    ) : (
      <button type="button" className="b40 hov kb-all" onClick={() => setMode('all')}>
        Показать среди всех кнопок
      </button>
    );

  const ownCard =
    pick && pickLink ? (
      <>
        <div className="kb-card-head">
          <span className="cap kb-kind">Своя кнопка</span>
          <span className="kb-card-title">
            <strong>{labelOf(pick, shownLang)}</strong>
            {phone ? (
              <button type="button" className="bt-reset hov" onClick={() => setSelected(null)}>
                Готово
              </button>
            ) : null}
          </span>
          <span className="cap">{pickShown ? placeText(shownKeys, pick.key) : 'Этому клиенту не видна'}</span>
        </div>
        <LinkFields key={pickLink.key} link={pickLink} screens={screens.view} view={view} english={english} onChange={(patch) => editor.changeLink(pickLink.key, patch)} />
        {moves(pick)}
        <label className="kb-show">
          <Switch
            on={!pickLink.hidden}
            onToggle={() => editor.changeLink(pickLink.key, { hidden: !pickLink.hidden })}
            label={`Показывать кнопку «${pick.text}» в боте`}
          />
          <span>Показывать в боте</span>
        </label>
        {screenKey === 'menu' && !pickLink.hidden ? (
          <AudienceSegs value={pickLink.show} name={pick.text} onChange={(value) => editor.changeLink(pickLink.key, { show: value })} />
        ) : null}
        <div className="kb-when">
          <span className="cap">Что открывает</span>
          <span>{pickLink.open_screen !== undefined ? 'Последнюю опубликованную версию экрана в боте' : 'Ссылку, в обоих режимах меню'}</span>
        </div>
        <button
          type="button"
          className="bt-reset hov kb-remove"
          onClick={() => {
            editor.removeLink(pickLink.key);
            setSelected(null);
          }}
        >
          Удалить кнопку
        </button>
      </>
    ) : null;

  const card = ownCard ?? (pick ? (
    <>
      <div className="kb-card-head">
        <span className="cap kb-kind">Кнопка</span>
        <span className="kb-card-title">
          <strong>{labelOf(pick, shownLang)}</strong>
          {phone ? (
            <button type="button" className="bt-reset hov" onClick={() => setSelected(null)}>
              Готово
            </button>
          ) : null}
        </span>
        <span className="cap">{pickShown ? placeText(shownKeys, pick.key) : 'Этому клиенту не видна'}</span>
      </div>
      {moves(pick)}
      {pick.key === 'menu.btn.trial' && view.trial_always_choose !== undefined ? (
        <>
          <label className="kb-show">
            <Switch
              on={editor.trialAlwaysChoose}
              onToggle={() => editor.setTrialAlwaysChoose(!editor.trialAlwaysChoose)}
              label="Всегда показывать выбор пробного тарифа"
              disabled={editor.busy}
            />
            <span>Всегда показывать выбор пробного тарифа</span>
          </label>
          <span className="cap">
            Кнопка сохраняет общую подпись. В чате клиент выбирает тариф, даже когда доступен только один.
            {web ? ' В веб-режиме кнопка по-прежнему открывает мини-приложение.' : ''}
          </span>
        </>
      ) : null}
      {pick.key === 'menu.btn.modules' && view.module_buttons?.length ? (
        <>
          {view.module_buttons.map(({ module, button }) => (
            <label className="kb-field" key={module}>
              <span>Подпись «{button}»{english ? (shownLang === 'ru' ? ' на русском' : ' на английском') : ''}</span>
              <input
                className="field"
                disabled={editor.busy}
                maxLength={view.link_text_max}
                placeholder={button}
                value={editor.moduleLabels[module]?.[shownLang] ?? ''}
                onChange={(e) => editor.setModuleLabel(module, shownLang, e.target.value)}
              />
            </label>
          ))}
          <span className="cap">Оставьте поле пустым, чтобы вернуть подпись из модуля.</span>
        </>
      ) : null}
      {pick.hideable ? (
        <>
          <label className="kb-show" data-locked={pickTwin ? true : undefined}>
            <Switch
              on={!isHidden(pick)}
              onToggle={() => editor.toggleHidden(pick.key, !isHidden(pick))}
              label={`Показывать кнопку «${pick.text}» в боте`}
              disabled={pickTwin !== null}
            />
            <span>Показывать в боте</span>
          </label>
          {pickTwin ? (
            <span className="kb-off">
              Скрыть нельзя: на экране «{pickTwin.screen}» уже скрыта кнопка «{pickTwin.slot.text}». Одна из двух кнопок продления должна остаться.
            </span>
          ) : null}
        </>
      ) : (
        <span className="cap">Эта кнопка нужна всегда, скрыть её нельзя.</span>
      )}
      {canChoose(screenKey, pick) && !isHidden(pick) ? (
        <AudienceSegs value={showOf(pick)} name={pick.text} onChange={(value) => editor.setShow(pick.key, value)} />
      ) : null}
      <div className="kb-when">
        <span className="cap">Когда видна</span>
        <span>{pick.when}</span>
        {pick.off ? <span className="kb-off">Сейчас не видна: {pick.off.charAt(0).toLowerCase() + pick.off.slice(1)}</span> : null}
      </div>
      <div className="kb-when">
        <span className="cap">Что открывает</span>
        <span>{opensText(pick, screenKey === 'menu' && web)}</span>
        {pick.key === 'menu.btn.support' && supportName ? (
          <span className="cap">
            {supportBot ? `У бота ${supportBot} открывает` : 'Открывает'} свой экран «{supportName}» из раздела «Свои экраны»
          </span>
        ) : null}
        {screenKey === 'menu' && web && pick.web === null && pick.web_note ? <span className="kb-off">{pick.web_note}</span> : null}
      </div>
      {phone || pick.key === 'menu.btn.modules' ? null : (
        <Link to={`/admin/settings/bot/texts?section=${screenKey}`} className="kb-link">
          Надпись, цвет и премиум-эмодзи — в «Тексты и кнопки»
        </Link>
      )}
    </>
  ) : (
    <p className="cap kb-card-empty">
      {phone
        ? 'Нажмите кнопку в предпросмотре, чтобы переставить её, вынести в отдельный ряд или скрыть.'
        : 'Нажмите кнопку в предпросмотре, чтобы переставить её стрелками, вынести в отдельный ряд или скрыть. Нажатую кнопку двигают и клавишами со стрелками.'}
    </p>
  ));

  const dirty = editor.unsaved > 0;
  const customScreen = custom && screens.schema?.screens.some((s) => s.id === custom) ? custom : null;
  const addCustom = () => {
    const id = screens.newScreen();
    if (id) {
      setCustom(id);
      setSelected(null);
    }
  };

  return (
    <SettingsLayout>
      <BotTabs />
      <section className="sec kb-mode" aria-labelledby="kb-mode-h">
        <div className="sec-head">
          <h2 id="kb-mode-h" className="section-title">
            Режим меню
          </h2>
          <span className="muted">Что открывают кнопки главного меню: экраны бота или разделы мини-приложения</span>
        </div>
        <div className="row">
          <span className="rl">Кнопки меню</span>
          <div className="rc">
            <span className="segs" role="group" aria-label="Режим меню">
              {MENU_MODES.map((item) => (
                <button
                  key={item.mode}
                  type="button"
                  aria-pressed={editor.menuMode === item.mode}
                  disabled={editor.busy || (item.mode === 'web' && view.web_off !== null && editor.menuMode !== 'web')}
                  onClick={() => editor.setMenuMode(item.mode)}
                >
                  {item.label}
                </button>
              ))}
            </span>
            {view.web_off ? (
              <span className={`kb-mode-note ${editor.menuMode === 'web' ? 'warn-line' : 'cap'}`}>
                {editor.menuMode === 'web' ? 'Сейчас кнопки работают как в классическом режиме. ' : 'Веб-режим недоступен. '}
                {view.web_off}. <Link to="/admin/settings/client">Кабинет и мини-приложение</Link>
              </span>
            ) : (
              <span className="cap">{modeText}</span>
            )}
            {web ? <span className="cap">Стрелка в углу кнопки значит, что она откроет мини-приложение или ссылку, а не экран бота.</span> : null}
          </div>
        </div>
      </section>
      <BuySection view={view.buy} on={editor.buyAsk} web={web} busy={editor.busy} onChange={editor.setBuyAsk} />
      <CommandsSection view={view.commands} on={editor.commands} busy={editor.busy} onChange={editor.setCommands} />
      <ScreensSection editor={screens} />
      <section className="sec" aria-labelledby="kb-h">
        <div className="sec-head">
          <h2 id="kb-h" className="section-title">
            Порядок кнопок
          </h2>
          <span className="muted">
            {customScreen
              ? `Свой экран: нажмите кнопку в предпросмотре — ${phone ? 'под ним' : 'справа'} её подпись, действие, место и кому она видна. Изменения уходят клиентам только после публикации.`
              : phone
                ? 'Нажмите на кнопку: внизу откроются её место, подпись и кому она видна. В ряду до трёх кнопок, порядок общий для всех языков.'
                : 'Перетащите кнопку мышью или нажмите на неё и двигайте стрелками. Между рядами получится новый ряд, в ряду до трёх кнопок. Порядок общий для всех языков.'}
          </span>
        </div>
      </section>

      <div className="kb-bar">
        <span className="segs" role="group" aria-label="Экран бота">
          {view.screens.map((s) => (
            <button
              key={s.key}
              type="button"
              aria-pressed={!customScreen && s.key === screenKey}
              ref={!customScreen && s.key === screenKey ? showTab : undefined}
              onClick={() => {
                setCustom(null);
                switchScreen(s.key);
              }}
            >
              {s.title}
            </button>
          ))}
        </span>
        {screens.schema && screens.schema.screens.length ? (
          <span className="segs" role="group" aria-label="Свои экраны">
            {screens.schema.screens.map((s) => (
              <button
                key={s.id}
                type="button"
                aria-pressed={customScreen === s.id}
                ref={customScreen === s.id ? showTab : undefined}
                onClick={() => setCustom(s.id)}
              >
                {screenName(s)}
              </button>
            ))}
          </span>
        ) : null}
        {screens.view ? (
          <button
            type="button"
            className="sc-add hov"
            onClick={addCustom}
            disabled={(screens.schema?.screens.length ?? 0) >= SCREENS_MAX}
            title="Создать экран"
            aria-label="Создать экран"
          >
            <Icon name="plus" size={16} />
            Экран
          </button>
        ) : null}
        {english && !customScreen ? (
          <span className="segs" role="group" aria-label="Язык подписей">
            {(['ru', 'en'] as Lang[]).map((value) => (
              <button key={value} type="button" aria-pressed={lang === value} onClick={() => setLang(value)}>
                {value === 'ru' ? 'RU' : 'EN'}
              </button>
            ))}
          </span>
        ) : null}
      </div>
      {customScreen ? (
        <ScreenEditor
          key={customScreen}
          editor={screens}
          screenId={customScreen}
          menuLabels={view.screens.flatMap((s) => s.links)
            .filter((link) => !link.hidden && link.open_screen === `scr:go:${screens.view?.bot_id}:${customScreen}`)
            .map((link) => link.text)}
          brand={view.brand}
          phone={phone}
          onOpen={(id) => setCustom(id)}
        />
      ) : (
        <>
          {screenKey === 'connect' ? <ConnectSection view={view.connect} state={editor.connect} busy={editor.busy} onChange={editor.setConnect} /> : null}
          {screenKey === 'referral' ? (
            <ReferralSection view={view.referral} saved={savedReferral(view, shownLang)} on={editor.withdrawAlways} busy={editor.busy} onChange={editor.setWithdrawAlways} />
          ) : null}
          {screen.states.length > 1 ? (
            <div className="kb-states">
              <span className="segs" role="group" aria-label="Кого показать">
                {(['all', ...screen.states] as Mode[]).map((value) => (
                  <button key={value} type="button" aria-pressed={mode === value} onClick={() => setMode(value)}>
                    {value === 'all' ? 'Все кнопки' : STATE_LABEL[value]}
                  </button>
                ))}
              </span>
            </div>
          ) : null}

          <div className="kb-grid">
            <div className="kb-stage" ref={stage}>
              <TgPreview
                html={text}
                rows={preview}
                lang={shownLang}
                brand={view.brand}
                empty="Этому клиенту не видно ни одной кнопки"
                marks={{ selected, ghost: dragging, partial, faded, drop: drop && 'key' in drop ? drop : null }}
                events={{
                  onPick: (key) => setSelected(key === selected ? null : key),
                  onKeyDown: onKey,
                  onDragStart: phone ? undefined : onDragStart,
                  onDragEnd,
                  onDragOver: onDragOverKey,
                  onDrop: onDropKey,
                }}
                renderRow={(_, index, keys) => (
                  <>
                    {index === 0 ? gap(0) : null}
                    {keys}
                    {gap(index + 1)}
                  </>
                )}
                after={
                  canAdd ? (
                    <>
                      {screenKey === 'menu' && !!screens.view?.published_screens?.length && (
                        <button type="button" className="kb-add" onClick={() => addOwn(true)}>
                          <Icon name="plus" size={16} />
                          Кнопка на свой экран
                        </button>
                      )}
                      <button type="button" className="kb-add" onClick={() => addOwn()}>
                        <Icon name="plus" size={16} />
                        Своя кнопка-ссылка
                      </button>
                    </>
                  ) : (
                    <span className="tg-empty">На экране уже {view.links_max} своих кнопок</span>
                  )
                }
              />
              {mode === 'all' ? (
                <div className="kb-legend">
                  <p className="cap">
                    {screenKey === 'connect'
                      ? 'Бледные кнопки клиент не видит: кнопка скрыта или в списке приложений для неё ничего нет.'
                      : screenKey === 'referral'
                        ? 'Бледные кнопки клиент не видит: кнопка скрыта или выключена в модуле «Рефералы». Суммы и ссылки в сообщении — пример.'
                        : 'Пунктиром обведены кнопки, которые видны не всем клиентам. Бледные сейчас не видит никто: модуль выключен или кнопка скрыта.'}
                  </p>
                  <span className="kb-spread">
                    <span className="cap">Разложить:</span>
                    {SPREAD.map((item) => (
                      <button key={item.n} type="button" className="bt-reset hov" onClick={() => editor.setRows(screenKey, spread(draft.rows, item.n))}>
                        {item.label}
                      </button>
                    ))}
                    <span className="cap">в ряд</span>
                  </span>
                </div>
              ) : null}
              {screen.packed === 2 && !draft.custom ? (
                <p className="cap kb-note">
                  Сейчас кнопки меню идут по две подряд: если какой-то кнопки нет, следующая встаёт на её место. После любой перестановки ряды станут постоянными, как в «Все кнопки».
                </p>
              ) : null}
              <span className="sr-only" role="status" aria-live="polite">
                {said}
              </span>
            </div>
            <div className="kb-side">
              {phone ? null : <aside className="sec kb-card">{card}</aside>}
              {notShown.length ? (
                <section className="sec kb-off-list" aria-labelledby="kb-off">
                  <div className="sec-head">
                    <h3 id="kb-off" className="section-title">
                      Не видны этому клиенту
                    </h3>
                  </div>
                  {notShown.map((slot) => (
                    <button key={slot.key} type="button" className="kb-off-row hov" aria-pressed={selected === slot.key} onClick={() => setSelected(slot.key)}>
                      <span className="kb-off-name">{labelOf(slot, shownLang)}</span>
                      <span className="cap">{hiddenWhy(slot, isHidden(slot), mode as ClientState, showOf(slot))}</span>
                    </button>
                  ))}
                </section>
              ) : null}
            </div>
          </div>

          {!phone || dirty || editor.status ? (
            <div className="save-row bt-save kb-save">
              <button type="button" className="btn-main btn" onClick={() => void editor.save()} disabled={editor.busy || !dirty}>
                {editor.busy ? 'Сохраняем…' : 'Сохранить'}
              </button>
              <button type="button" className="btn-line hov" onClick={editor.cancel} disabled={editor.busy || !dirty}>
                Отменить
              </button>
              <button type="button" className="bt-reset hov" onClick={() => editor.resetScreen(screenKey)} disabled={editor.busy || standardNow} title={`Стандартный порядок для экрана «${screen.title}»`}>
                Вернуть как было
              </button>
              <span role="status" className={editor.status?.bad ? 'bad' : undefined}>
                {editor.status?.text ?? (dirty ? `Не сохранено: ${editor.unsaved}${changedHere ? '' : ' на другом экране'}` : '')}
              </span>
            </div>
          ) : null}

          {phone && pick ? (
            <>
              <div className="kb-room" aria-hidden="true" />
              <div className="kb-sheet" ref={sheet} role="dialog" aria-label={`Кнопка «${labelOf(pick, shownLang)}»`}>
                {card}
              </div>
            </>
          ) : null}
        </>
      )}
    </SettingsLayout>
  );
}
