import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { displayName, type ClientRow } from '../clients/types';
import { unclosedTag, visibleLength } from '../pages/telegram';
import { botName } from './remote';
import { BASE, CHANNELS, SITE_ROOT, count, failText, hasBot, hasEmail, isBotOnlySection, isVideo, videoProblem, type ButtonSpec, type Channel, type Image, type Options, type Poster, type Section } from './model';
import { MediaBlock } from './Media';
import { BUTTON_STYLES, emojiIdProblem, insertAt, readPasted, type ButtonStyle } from './emoji';
import { TARIFF, codeFor, hasPlace, hasTariff, type Offer, type Sample } from './promo';
import '../form.css';

type Kind = 'url' | 'section';
export type ButtonDraft = { text: string; kind: Kind; url: string; section: Section; style: ButtonStyle | ''; emoji_id: string };
type Target = { id: number; name: string; handle: string };
export type Note = { text: string; tone: 'ok' | 'bad' | 'plain' };

const TEST_KEY = 'sn.broadcast.test';
const MAIL_KEY = 'sn.broadcast.mailtest';

function stored(key: string): string {
  try {
    return window.localStorage.getItem(key) ?? '';
  } catch {
    return '';
  }
}

function keep(key: string, value: string) {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    return;
  }
}
const URL_START = /^(https?:\/\/[^\s/?#]+|tg:\/\/\S+|t\.me\/\S+|@\w+)/i;

export function toDraft(button: ButtonSpec): ButtonDraft {
  const look = { style: button.style ?? '', emoji_id: button.emoji_id ?? '' } as const;
  return button.section
    ? { text: button.text, kind: 'section', url: '', section: button.section, ...look }
    : { text: button.text, kind: 'url', url: button.url ?? '', section: 'menu', ...look };
}

export function toSpec(button: ButtonDraft): ButtonSpec {
  const base: ButtonSpec = button.kind === 'section' ? { text: button.text, section: button.section } : { text: button.text, url: button.url };
  if (button.style) {
    base.style = button.style;
  }
  if (button.emoji_id.trim()) {
    base.emoji_id = button.emoji_id.trim();
  }
  return base;
}

function storedTarget(): Target | null {
  try {
    const raw = window.localStorage.getItem(TEST_KEY);
    if (!raw) {
      return null;
    }
    const value = JSON.parse(raw) as Target;
    return typeof value.id === 'number' && typeof value.name === 'string' ? value : null;
  } catch {
    return null;
  }
}

function storeTarget(target: Target | null) {
  try {
    if (target) {
      window.localStorage.setItem(TEST_KEY, JSON.stringify(target));
    } else {
      window.localStorage.removeItem(TEST_KEY);
    }
  } catch {
    return;
  }
}

function handleOf(row: ClientRow): string {
  if (row.telegram_username) {
    return `@${row.telegram_username}`;
  }
  if (row.telegram_id) {
    return `Telegram ${row.telegram_id}`;
  }
  return row.email ?? '';
}

function buttonProblem(button: ButtonDraft, max: number): string | null {
  const text = button.text.trim();
  if (!text) {
    return 'Напишите надпись';
  }
  if ([...text].length > max) {
    return `Надпись длиннее ${max} знаков`;
  }
  if (button.kind === 'url') {
    const url = button.url.trim();
    if (!url) {
      return 'Укажите адрес ссылки';
    }
    if (!URL_START.test(url) || /\s/.test(url)) {
      return 'Адрес должен начинаться с https://, http:// или tg://';
    }
  }
  return emojiIdProblem(button.emoji_id);
}

export type MessageValue = { channel: Channel; subject: string; text: string; image: Image | null; poster: Poster | null; buttons: ButtonDraft[] };

type MessageSource = { channel: Channel; subject: string | null; text: string; image: Image | null; poster?: Poster | null; buttons: ButtonSpec[] };

export function messageFrom(source: MessageSource | null): MessageValue {
  return source
    ? {
        channel: source.channel,
        subject: source.subject ?? '',
        text: source.text,
        image: source.image,
        poster: source.poster ?? null,
        buttons: source.buttons.map(toDraft),
      }
    : { channel: 'bot', subject: '', text: '', image: null, poster: null, buttons: [] };
}

export function subjectOf(value: MessageValue): string | null {
  const clean = value.subject.trim().replace(/\s+/g, ' ');
  return hasEmail(value.channel) || clean ? clean : null;
}

export type MessageCheck = {
  limit: number;
  length: number;
  markup: string | null;
  textProblem: string | null;
  buttonProblems: Array<string | null>;
  subjectLength: number;
  subjectProblem: string | null;
  messageOk: boolean;
  contentOk: boolean;
  mailOff: boolean;
  siteOff: boolean;
};

export function checkMessage(value: MessageValue, options: Options, tried: boolean): MessageCheck {
  const limits = options.limits;
  const { channel, subject, text, image, buttons } = value;
  const site = channel === 'site';
  const limit = image && !site ? limits.caption : limits.text;
  const length = visibleLength(text);
  const markup = text.trim() ? unclosedTag(text) : null;
  const textProblem = !text.trim()
    ? tried
      ? 'Напишите текст сообщения'
      : null
    : markup
      ? `Разметка: ${markup}`
      : length > limit
        ? site
          ? `Не больше ${limit} знаков`
          : image
            ? isVideo(image)
              ? `С видео Telegram показывает до ${limit} знаков. Сократите текст или уберите видео`
              : `С картинкой Telegram показывает до ${limit} знаков. Сократите текст или уберите картинку`
            : `Telegram показывает до ${limit} знаков`
        : null;
  const buttonProblems = buttons.map((b) => {
    if (b.kind === 'section' && isBotOnlySection(b.section)) {
      if (!hasBot(channel)) return 'Эта кнопка работает только в боте. Выберите другой раздел или уберите кнопку';
      if (!options.sections.some((s) => s.key === b.section && s.available)) return 'Раздел недоступен. Выберите другой раздел или уберите кнопку';
    }
    return buttonProblem(b, limits.button_text);
  });
  const subjectLength = [...subject.trim()].length;
  const subjectProblem = !hasEmail(channel)
    ? null
    : !subject.trim()
      ? tried
        ? 'Напишите тему письма'
        : null
      : subjectLength > limits.subject
        ? `Тема длиннее ${limits.subject} знаков`
        : null;
  const subjectOk = !hasEmail(channel) || (subject.trim() !== '' && subjectLength <= limits.subject);
  const messageOk = text.trim() !== '' && !markup && length <= limit && buttonProblems.every((p) => p === null);
  return {
    limit,
    length,
    markup,
    textProblem,
    buttonProblems,
    subjectLength,
    subjectProblem,
    messageOk,
    contentOk: messageOk && subjectOk && videoProblem(channel, image) === null,
    mailOff: hasEmail(channel) && !options.mail.ready,
    siteOff: site && !options.site.enabled,
  };
}

type FieldsProps = {
  options: Options;
  value: MessageValue;
  onChange: (patch: Partial<MessageValue>) => void;
  check: MessageCheck;
  tried: boolean;
  busy: string | null;
  setBusy: (busy: string | null) => void;
  onNote: (note: Note | null) => void;
  onAwait: (awaiting: boolean) => void;
  preview: ReactNode;
  placeholder: string;
  subjectPlaceholder: string;
  extra?: ReactNode;
  offer?: Offer | null;
  tariff?: boolean;
  automatic?: boolean;
  onSite?: boolean;
};

export function MessageFields({
  options,
  value,
  onChange,
  check,
  tried,
  busy,
  setBusy,
  onNote,
  onAwait,
  preview,
  placeholder,
  subjectPlaceholder,
  extra,
  offer = null,
  tariff = false,
  automatic,
  onSite = false,
}: FieldsProps) {
  const limits = options.limits;
  const { channel, subject, text, image, buttons } = value;
  const { limit, length, textProblem, buttonProblems, subjectLength, subjectProblem, mailOff, siteOff } = check;
  const site = channel === 'site';
  const area = useRef<HTMLTextAreaElement>(null);
  const [emojiOpen, setEmojiOpen] = useState(false);
  const [pasted, setPasted] = useState('');
  const [pasteNote, setPasteNote] = useState<Note | null>(null);
  const caret = useRef<{ text: string; start: number; end: number } | null>(null);
  const bot = options.bot_username ? options.bot_username.replace(/^@/, '') : null;
  const place = offer === 'personal' ? '{discount}' : '{promo}';
  const codeLast = offer !== null && text.trim() !== '' && !hasPlace(text, place);

  const remember = () => {
    const el = area.current;
    if (el) {
      caret.current = { text: el.value, start: el.selectionStart, end: el.selectionEnd };
    }
  };

  const spot = () => (caret.current?.text === text ? caret.current : { start: text.length, end: text.length });

  const put = (found: string) => {
    const el = area.current;
    const { start, end } = spot();
    const placed = insertAt(text, start, end, found);
    caret.current = { text: placed.text, start: placed.caret, end: placed.caret };
    onChange({ text: placed.text });
    window.requestAnimationFrame(() => {
      if (el) {
        el.focus();
        el.setSelectionRange(placed.caret, placed.caret);
      }
    });
  };

  const putPlace = (found: string) => {
    const { start, end } = spot();
    put(codeFor(text, start, end, found));
    onNote(null);
  };

  const putCode = () => putPlace(place);

  const pasteEmoji = (raw: string) => {
    const found = readPasted(raw);
    if (found.kind === 'code') {
      setPasteNote({ text: 'Это код для значка кнопки: вставьте его в поле «Премиум-эмодзи» у кнопки ниже', tone: 'plain' });
      return;
    }
    if (found.kind === 'none') {
      setPasteNote({ text: 'Здесь нет премиум-эмодзи. Отправьте боту /emoji вместе с ними и скопируйте строку из ответа', tone: 'bad' });
      return;
    }
    const { start } = spot();
    put(start > 0 && !/\s$/.test(text.slice(0, start)) ? ` ${found.value}` : found.value);
    setPasted('');
    setPasteNote({ text: 'Вставлено в текст', tone: 'ok' });
  };

  const wrap = (before: string, after: string, fallback: string) => {
    const el = area.current;
    const startAt = el?.selectionStart ?? text.length;
    const endAt = el?.selectionEnd ?? text.length;
    const selected = text.slice(startAt, endAt) || fallback;
    onChange({ text: text.slice(0, startAt) + before + selected + after + text.slice(endAt) });
    window.requestAnimationFrame(() => {
      if (el) {
        el.focus();
        el.setSelectionRange(startAt + before.length, startAt + before.length + selected.length);
      }
    });
  };

  const changeButton = (index: number, patch: Partial<ButtonDraft>) => {
    onChange({ buttons: buttons.map((b, i) => (i === index ? { ...b, ...patch } : b)) });
  };

  return (
    <>
      <section className="sec" aria-labelledby="bc-text-h">
        <div className="sec-head">
          <h2 id="bc-text-h" className="section-title">
            Сообщение
          </h2>
          <span className="muted">Текст с разметкой Telegram. Обычные эмодзи вставляются как есть.</span>
        </div>
        {extra}
        <div className="row">
          <span className="rl">Куда</span>
          <div className="rc">
            <span className="segs bc-channel" role="group" aria-label="Куда отправить">
              {CHANNELS.filter((option) => option.key !== 'site' || site || (options.site.enabled && !automatic)).map((option) => (
                <button
                  key={option.key}
                  type="button"
                  aria-pressed={channel === option.key}
                  disabled={hasEmail(option.key) && !options.mail.ready && channel !== option.key}
                  onClick={() => {
                    onChange({ channel: option.key });
                    onNote(null);
                  }}
                >
                  {option.title}
                </button>
              ))}
            </span>
            {siteOff ? (
              <span className="bc-channel-note warn-line">
                Показ рассылок на сайте выключен. <Link to={SITE_ROOT}>Включить на вкладке «На сайте»</Link>
              </span>
            ) : site ? (
              <span className="cap">Сообщение увидят только в личном кабинете: в бот и на почту оно не уйдёт.</span>
            ) : !options.mail.ready ? (
              <span className={`bc-channel-note ${mailOff ? 'warn-line' : 'cap'}`}>
                {options.mail.reason ?? 'Почта не отправляет'}.{' '}
                {options.mail.site ? <Link to="/admin/settings/general">Адрес сервиса</Link> : <Link to="/admin/settings/mail">Настройки почты</Link>}
              </span>
            ) : hasEmail(channel) ? (
              <span className="cap">Письмо соберётся из того же текста, картинки и кнопок. Внизу будет ссылка «Отписаться от рассылок».</span>
            ) : null}
          </div>
        </div>
        {hasEmail(channel) ? (
          <div className="row">
            <label className="rl" htmlFor="bc-subject">
              Тема письма
            </label>
            <div className="rc">
              <input
                id="bc-subject"
                className="field"
                value={subject}
                maxLength={limits.subject * 2}
                placeholder={subjectPlaceholder}
                aria-invalid={subjectProblem !== null}
                onChange={(e) => {
                  onChange({ subject: e.target.value });
                  onNote(null);
                }}
              />
              <span className="bc-count">
                <span className={subjectProblem ? 'err' : 'cap'}>{subjectProblem ?? ''}</span>
                <span className={`cap num ${subjectLength > limits.subject ? 'err' : ''}`}>
                  {count(subjectLength)} / {count(limits.subject)}
                </span>
              </span>
            </div>
          </div>
        ) : null}
        <div className="row">
          <div className="rc">
            <div className="bc-tools" role="toolbar" aria-label="Оформление текста">
              <button type="button" className="bc-tool hov" onClick={() => wrap('<b>', '</b>', 'жирный')} aria-label="Жирный">
                Ж
              </button>
              <button type="button" className="bc-tool hov" onClick={() => wrap('<i>', '</i>', 'курсив')} aria-label="Курсив">
                <em>К</em>
              </button>
              <button type="button" className="bc-tool hov" onClick={() => wrap('<a href="https://">', '</a>', 'текст ссылки')}>
                Ссылка
              </button>
              <button type="button" className="bc-tool hov" onClick={() => wrap('<tg-spoiler>', '</tg-spoiler>', 'скрытый текст')}>
                Скрытый текст
              </button>
              <button
                type="button"
                className="bc-tool hov"
                aria-expanded={emojiOpen}
                aria-controls="bc-emoji"
                onClick={() => {
                  setEmojiOpen(!emojiOpen);
                  setPasteNote(null);
                }}
              >
                Премиум-эмодзи
              </button>
              {offer ? (
                <button type="button" className="bc-tool hov" onClick={putCode}>
                  {offer === 'promo' ? 'Вставить промокод' : 'Вставить размер скидки'}
                </button>
              ) : null}
              {tariff ? (
                <button type="button" className="bc-tool hov" onClick={() => putPlace(TARIFF)}>
                  Вставить тариф
                </button>
              ) : null}
            </div>
            {emojiOpen ? (
              <div id="bc-emoji" className="bc-emoji" role="group" aria-label="Премиум-эмодзи">
                <ol className="bc-steps">
                  <li>
                    Откройте {bot ? <a href={`https://t.me/${bot}`} target="_blank" rel="noreferrer noopener">@{bot}</a> : 'своего бота'} и отправьте{' '}
                    <code>/emoji</code> вместе с премиум-эмодзи, можно целой фразой.
                  </li>
                  <li>Скопируйте из ответа строку «Для текста».</li>
                  <li>Вставьте её сюда: эмодзи встанут в текст там, где стоял курсор, а если в текст ещё не нажимали — в конец.</li>
                </ol>
                <span className="bc-emoji-row">
                  <textarea
                    className="field bc-paste"
                    rows={2}
                    value={pasted}
                    placeholder="Вставьте ответ бота на /emoji"
                    aria-label="Ответ бота на /emoji"
                    onChange={(e) => {
                      setPasted(e.target.value);
                      setPasteNote(null);
                    }}
                    onPaste={(e) => {
                      const raw = e.clipboardData.getData('text');
                      if (raw) {
                        e.preventDefault();
                        pasteEmoji(raw);
                      }
                    }}
                  />
                  <button type="button" className="btn-line hov" onClick={() => pasteEmoji(pasted)} disabled={!pasted.trim()}>
                    Вставить
                  </button>
                </span>
                {pasteNote ? <span className={pasteNote.tone === 'bad' ? 'err' : 'cap'}>{pasteNote.text}</span> : null}
                <span className="cap">
                  Telegram покажет премиум-эмодзи, если у владельца бота есть Telegram Premium или бот купил дополнительные имена на Fragment. Иначе сообщение уйдёт с обычными
                  эмодзи. В системных уведомлениях и в письмах они тоже обычные.
                </span>
              </div>
            ) : null}
            <textarea
              ref={area}
              id="bc-text"
              className="field bc-area"
              rows={8}
              value={text}
              placeholder={placeholder}
              aria-label="Текст сообщения"
              aria-invalid={textProblem !== null}
              aria-describedby="bc-text-cap"
              onSelect={remember}
              onBlur={remember}
              onChange={(e) => {
                onChange({ text: e.target.value });
                onNote(null);
                caret.current = { text: e.target.value, start: e.target.selectionStart, end: e.target.selectionEnd };
              }}
              spellCheck
            />
            <span className="bc-count">
              <span id="bc-text-cap" className={textProblem ? 'err' : 'cap'}>
                {textProblem ?? (image && !site ? (isVideo(image) ? 'С видео текст становится подписью к нему' : 'С картинкой текст становится подписью к ней') : '')}
              </span>
              <span className={`cap num ${length > limit ? 'err' : ''}`}>
                {count(length)} / {count(limit)}
              </span>
            </span>
            {codeLast ? (
              <span className="bc-place">
                <span className="cap">{offer === 'promo' ? 'Промокод встанет в конец сообщения' : 'Строка о скидке встанет в конец сообщения'}</span>
                <button type="button" className="bc-tool hov" onClick={putCode}>
                  Вставить {place} туда, где курсор
                </button>
              </span>
            ) : null}
            {tariff ? (
              <span className="cap">
                {hasTariff(text, subject)
                  ? 'Вместо {tariff} встанет название тарифа. Если подписок несколько, о каждой придёт своё сообщение.'
                  : 'Название тарифа вставит {tariff}: и в текст, и в тему письма.'}
              </span>
            ) : null}
            <details className="bc-hint">
              <summary>Как оформить текст</summary>
              <ul>
                <li>
                  <code>{'<b>жирный</b>'}</code>, <code>{'<i>курсив</i>'}</code>, <code>{'<u>подчёркнутый</u>'}</code>, <code>{'<s>зачёркнутый</s>'}</code>
                </li>
                <li>
                  <code>{'<a href="https://example.com">ссылка</a>'}</code>, <code>{'<tg-spoiler>скрытый</tg-spoiler>'}</code>,{' '}
                  <code>{'<blockquote>цитата</blockquote>'}</code>, <code>{'<code>код</code>'}</code>
                </li>
                <li>
                  Премиум-эмодзи — кнопка «Премиум-эмодзи» над полем: отправьте боту <code>/emoji</code> с нужными эмодзи и вставьте строку из ответа. Строка выглядит так:{' '}
                  <code>{'<tg-emoji emoji-id="5368324170671202286">🔥</tg-emoji>'}</code>.
                </li>
                <li>
                  Премиум-эмодзи в тексте и значок на кнопке Telegram показывает, если у владельца бота есть Telegram Premium или бот купил дополнительные имена на Fragment.
                  Если Telegram их не примет, сообщение уйдёт с обычными эмодзи и без значков. Там, где премиум-эмодзи показать нельзя (например, в системных уведомлениях), и
                  в сообщении, которое переслал человек без Premium, видно обычное эмодзи.
                </li>
                <li>Цвет кнопки — синяя, зелёная или красная; без цвета кнопка выглядит так, как принято в приложении клиента.</li>
                <li>В письме премиум-эмодзи становятся обычными, а у кнопок нет цвета и значка.</li>
              </ul>
            </details>
            <div className="bc-inline">{preview}</div>
          </div>
        </div>
      </section>

      <MediaBlock
        options={options}
        channel={channel}
        image={image}
        poster={value.poster}
        busy={busy}
        setBusy={setBusy}
        onChange={(next) => {
          onChange(next?.id === image?.id ? { image: next } : { image: next, poster: null });
          onNote(null);
        }}
        onPoster={(poster) => onChange({ poster })}
        onAwait={onAwait}
        automatic={automatic}
        onSite={onSite}
      />

      <section className="sec" aria-labelledby="bc-buttons-h">
        <div className="sec-head">
          <h2 id="bc-buttons-h" className="section-title">
            Кнопки
          </h2>
          <span className="muted">
            {site
              ? 'Встают под сообщением. Раздел бота открывает такую же страницу личного кабинета, ссылка — новую вкладку.'
              : `Встают под сообщением, каждая в своей строке. Раздел бота открывается отдельным сообщением, само сообщение остаётся в чате. В веб-режиме меню раздел, который есть в мини-приложении, открывается там, как из главного меню. Цвет и значок из премиум-эмодзи необязательны${hasEmail(channel) ? '; в письме кнопка будет без них' : ''}.`}
          </span>
        </div>
        <div className="row">
          <div className="rc bc-buttons">
            {buttons.map((button, index) => {
              const problem = buttonProblems[index];
              const sectionTitle = options.sections.find((s) => s.key === button.section);
              const sections = options.sections.filter((s) => hasBot(channel) || !isBotOnlySection(s.key) || s.key === button.section);
              const screens = sections.filter((s) => s.key.startsWith('scr:go:'));
              return (
                <div key={index} className="bc-bwrap">
                  <div className="bc-button">
                    <input
                      className="field"
                      value={button.text}
                      maxLength={limits.button_text * 2}
                      placeholder="Надпись на кнопке"
                      aria-label={`Надпись кнопки ${index + 1}`}
                      aria-invalid={tried && problem !== null && !button.text.trim()}
                      onChange={(e) => changeButton(index, { text: e.target.value })}
                    />
                    <span className="segs" role="group" aria-label={`Что открывает кнопка ${index + 1}`}>
                      <button type="button" aria-pressed={button.kind === 'url'} onClick={() => changeButton(index, { kind: 'url' })}>
                        Ссылка
                      </button>
                      <button type="button" aria-pressed={button.kind === 'section'} onClick={() => changeButton(index, { kind: 'section' })}>
                        Раздел бота
                      </button>
                    </span>
                    {button.kind === 'url' ? (
                      <input
                        className="field mono bc-target"
                        value={button.url}
                        inputMode="url"
                        placeholder="https://t.me/ваш_канал"
                        aria-label={`Адрес кнопки ${index + 1}`}
                        onChange={(e) => changeButton(index, { url: e.target.value })}
                      />
                    ) : (
                      <select
                        className="field bc-target"
                        value={button.section}
                        aria-label={`Раздел бота для кнопки ${index + 1}`}
                        onChange={(e) => {
                          const section = e.target.value as Section;
                          const title = options.sections.find((s) => s.key === section)?.title;
                          const wasModule = button.section?.startsWith('xm:');
                          const autoLabel = !button.text.trim() || (wasModule && button.text === sectionTitle?.title);
                          const useTitle = autoLabel && !section.startsWith('scr:go:') && (wasModule || section.startsWith('xm:'));
                          changeButton(index, useTitle && title ? { section, text: title } : { section });
                        }}
                      >
                        {!sectionTitle && <option value={button.section} disabled>Раздел недоступен</option>}
                        {sections.filter((s) => !s.key.startsWith('scr:go:')).map((section) => (
                          <option key={section.key} value={section.key}>
                            {section.available ? section.title : `${section.title} — модуль выключен`}
                          </option>
                        ))}
                        {screens.length > 0 && (
                          <optgroup label="Свои экраны">
                            {screens.map((s) => {
                              const bot = options.bots.find((b) => b.id === Number(s.key.split(':')[2]));
                              return <option key={s.key} value={s.key}>{bot && options.bots.length > 1 ? `${s.title} · ${botName(bot)}` : s.title}</option>;
                            })}
                          </optgroup>
                        )}
                      </select>
                    )}
                    <button
                      type="button"
                      className="bc-remove hov"
                      aria-label={`Убрать кнопку ${index + 1}`}
                      onClick={() => onChange({ buttons: buttons.filter((_, i) => i !== index) })}
                    >
                      <Icon name="close" size={18} />
                    </button>
                  </div>
                  {site && emojiIdProblem(button.emoji_id) === null ? null : (
                    <div className="bc-blook">
                      <span className="segs" role="group" aria-label={`Цвет кнопки ${index + 1}`}>
                        {BUTTON_STYLES.map((style) => (
                          <button
                            key={style.value || 'plain'}
                            type="button"
                            aria-pressed={button.style === style.value}
                            onClick={() => changeButton(index, { style: style.value })}
                          >
                            {style.label}
                          </button>
                        ))}
                      </span>
                      <input
                        className="field mono bc-emoji-id"
                        value={button.emoji_id}
                        inputMode="numeric"
                        placeholder="Премиум-эмодзи: код"
                        aria-label={`Код премиум-эмодзи для значка кнопки ${index + 1}`}
                        aria-invalid={emojiIdProblem(button.emoji_id) !== null}
                        onChange={(e) => changeButton(index, { emoji_id: e.target.value })}
                      />
                    </div>
                  )}
                  {problem && (tried || button.text.trim() || button.url.trim() || button.emoji_id.trim()) ? <span className="err">{problem}</span> : null}
                  {button.kind === 'section' && isBotOnlySection(button.section) && hasBot(channel) && sectionTitle ? (
                    <span className="cap">{button.section?.startsWith('scr:go:')
                      ? 'Кнопка появится только в Telegram у бота с этим экраном. Откроется последняя опубликованная версия отдельным сообщением.'
                      : 'Откроет экран модуля как из главного меню. Кнопка появится только в Telegram.'}</span>
                  ) : null}
                  {button.kind === 'section' && sectionTitle && !sectionTitle.available ? (
                    <span className="warn-line">Модуль раздела выключен: кнопка откроет {site ? 'главную страницу кабинета' : 'главное меню'}</span>
                  ) : null}
                </div>
              );
            })}
            {buttons.length < limits.buttons ? (
              <button
                type="button"
                className="btn-line hov bc-add"
                onClick={() => onChange({ buttons: [...buttons, { text: '', kind: 'url', url: '', section: 'menu', style: '', emoji_id: '' }] })}
              >
                Добавить кнопку
              </button>
            ) : (
              <span className="cap">{site ? `Больше ${limits.buttons} кнопок добавить нельзя` : `Больше ${limits.buttons} кнопок Telegram покажет неудобно`}</span>
            )}
          </div>
        </div>
      </section>
    </>
  );
}

type TestProps = {
  options: Options;
  value: MessageValue;
  check: MessageCheck;
  busy: string | null;
  setBusy: (busy: string | null) => void;
  onTried: () => void;
  lead: string;
  sample?: Sample | null;
};

export function TestFields({ options, value, check, busy, setBusy, onTried, lead, sample }: TestProps) {
  const { channel } = value;
  const [query, setQuery] = useState('');
  const [found, setFound] = useState<ClientRow[] | null>(null);
  const [findError, setFindError] = useState<string | null>(null);
  const [target, setTarget] = useState<Target | null>(storedTarget);
  const [testNote, setTestNote] = useState<Note | null>(null);
  const [mailTo, setMailTo] = useState(() => stored(MAIL_KEY));
  const [mailNote, setMailNote] = useState<Note | null>(null);

  useEffect(() => {
    const needle = query.trim();
    if (!needle) {
      setFound(null);
      setFindError(null);
      return;
    }
    const timer = window.setTimeout(() => {
      api<{ items: ClientRow[] }>(`/api/admin/clients?limit=6&q=${encodeURIComponent(needle)}`)
        .then((page) => {
          setFound(page.items);
          setFindError(null);
        })
        .catch((err) => setFindError(failText(err, 'Поиск не сработал')));
    }, 300);
    return () => window.clearTimeout(timer);
  }, [query]);

  const payload = { text: value.text, image_id: value.image?.id ?? null, buttons: value.buttons.map(toSpec), ...sample };

  const test = async () => {
    if (!target) {
      return;
    }
    onTried();
    setBusy('test');
    setTestNote(null);
    try {
      const report = await api<{ result: 'sent' | 'blocked'; message: string }>(`${BASE}/test`, {
        method: 'POST',
        body: { client_id: target.id, ...payload },
      });
      setTestNote(report.result === 'sent' ? { text: `Проверка отправлена: ${target.name}`, tone: 'ok' } : { text: report.message, tone: 'bad' });
    } catch (err) {
      setTestNote({ text: failText(err, 'Проверка не отправилась'), tone: 'bad' });
    } finally {
      setBusy(null);
    }
  };

  const testMail = async () => {
    const address = mailTo.trim();
    if (!address) {
      return;
    }
    onTried();
    setBusy('mail');
    setMailNote(null);
    keep(MAIL_KEY, address);
    try {
      const report = await api<{ result: 'sent' | 'blocked'; message: string }>(`${BASE}/test`, {
        method: 'POST',
        body: { email: address, subject: value.subject, ...payload },
      });
      setMailNote({ text: report.message, tone: 'ok' });
    } catch (err) {
      setMailNote({ text: failText(err, 'Письмо не отправилось'), tone: 'bad' });
    } finally {
      setBusy(null);
    }
  };

  const choose = (row: ClientRow) => {
    const picked = { id: row.client.id, name: displayName(row), handle: handleOf(row) };
    setTarget(picked);
    storeTarget(picked);
    setQuery('');
    setFound(null);
    setTestNote(null);
  };

  return (
    <section className="sec" aria-labelledby="bc-test-h">
      <div className="sec-head">
        <h2 id="bc-test-h" className="section-title">
          Проверка
        </h2>
        <span className="muted">{lead}</span>
      </div>
      {hasBot(channel) ? (
        <div className="row">
          <span className="rl">В бот, клиенту</span>
          <div className="rc">
            {target ? (
              <span className="bc-picked">
                <strong>{target.name}</strong>
                {target.handle ? <span className="muted">{target.handle}</span> : null}
                <button
                  type="button"
                  className="bc-link"
                  onClick={() => {
                    setTarget(null);
                    storeTarget(null);
                    setTestNote(null);
                  }}
                >
                  Сменить
                </button>
              </span>
            ) : (
              <>
                <input
                  className="field"
                  type="search"
                  value={query}
                  maxLength={200}
                  placeholder="Имя, @username, Telegram ID или email"
                  aria-label="Найти клиента для проверки"
                  onChange={(e) => setQuery(e.target.value)}
                />
                {findError ? <span className="err">{findError}</span> : null}
                {found && found.length === 0 ? <span className="cap">Никого не нашли</span> : null}
                {found && found.length > 0 ? (
                  <div className="bc-found">
                    {found.map((row) => (
                      <button key={row.client.id} type="button" className="hov" onClick={() => choose(row)} disabled={!row.telegram_id}>
                        <span>{displayName(row)}</span>
                        <span className="muted">{row.telegram_id ? handleOf(row) : 'нет Telegram'}</span>
                      </button>
                    ))}
                  </div>
                ) : null}
              </>
            )}
            <span>
              <button type="button" className="btn-line hov" onClick={() => void test()} disabled={!target || !check.messageOk || busy !== null}>
                {busy === 'test' ? 'Отправляем…' : 'Отправить в бот'}
              </button>
            </span>
            {testNote ? (
              <span role="status" className={`bc-result ${testNote.tone === 'plain' ? '' : testNote.tone}`}>
                {testNote.text}
              </span>
            ) : null}
            {!options.bot ? <span className="warn-line">Бот не подключён: проверка не уйдёт, пока не задан токен</span> : null}
          </div>
        </div>
      ) : null}
      {hasEmail(channel) ? (
        <div className="row">
          <label className="rl" htmlFor="bc-mail-to">
            На почту, на адрес
          </label>
          <div className="rc">
            <input
              id="bc-mail-to"
              className="field"
              type="email"
              inputMode="email"
              value={mailTo}
              maxLength={254}
              placeholder="you@example.com"
              onChange={(e) => {
                setMailTo(e.target.value);
                setMailNote(null);
              }}
            />
            <span>
              <button type="button" className="btn-line hov" onClick={() => void testMail()} disabled={!mailTo.trim() || !check.contentOk || check.mailOff || busy !== null}>
                {busy === 'mail' ? 'Отправляем…' : 'Отправить письмо'}
              </button>
            </span>
            {mailNote ? (
              <span role="status" className={`bc-result ${mailNote.tone === 'plain' ? '' : mailNote.tone}`}>
                {mailNote.text}
              </span>
            ) : null}
          </div>
        </div>
      ) : null}
    </section>
  );
}
