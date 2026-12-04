import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { useSession } from '../session';
import '../form.css';
import './mail-letters.css';
import './mail-layout.css';
import { MailTabs } from './MailTabs';
import {
  backdropColor,
  layoutChanges,
  layoutProblem,
  normalizeColor,
  sendable,
  themed,
  type Backdrop,
  type Corners,
  type Font,
  type Header,
  type Layout,
  type Paint,
  type Scheme,
} from './mailLayout';
import { Chips, problemOf, rowsOf, textLength, type Var } from './mailText';
import { SettingsLayout } from './SettingsLayout';

type Lang = 'ru' | 'en';
type Sample = 'broadcast' | 'code';
type Device = 'desktop' | 'phone';
type View = {
  layout: Layout;
  sign: { saved: Record<Lang, string | null>; default: Record<Lang, string>; vars: Var[] };
  brand: string;
  logo: { url: string; mailable: boolean } | null;
  brand_button: { fill: string; ink: string };
  site: boolean;
  sends: boolean;
  english: boolean;
  sign_max: number;
};
type Preview = { from: string; subject: string; html: string; text: string };
type Note = { text: string; bad: boolean };

const LANGS: Array<[Lang, string]> = [
  ['ru', 'Русский'],
  ['en', 'English'],
];
const HEADERS: Array<[Header, string]> = [
  ['logo_name', 'Логотип и название'],
  ['logo', 'Только логотип'],
  ['none', 'Без шапки'],
];
const BUTTONS: Array<[Paint, string]> = [
  ['brand', 'Как в кабинете'],
  ['custom', 'Свой'],
];
const BACKDROPS: Array<[Backdrop, string]> = [
  ['gray', 'Серый'],
  ['white', 'Белый'],
  ['custom', 'Свой'],
];
const CORNERS: Array<[Corners, string]> = [
  ['round', 'Скруглённые'],
  ['square', 'Прямые'],
];
const FONTS: Array<[Font, string]> = [
  ['sans', 'Без засечек'],
  ['serif', 'С засечками'],
];
const SAMPLES: Array<[Sample, string]> = [
  ['broadcast', 'Рассылка'],
  ['code', 'Код для входа'],
];
const DEVICES: Array<[Device, string]> = [
  ['desktop', 'Компьютер'],
  ['phone', 'Телефон'],
];
const SCHEMES: Array<[Scheme, string]> = [
  ['light', 'Светлая'],
  ['dark', 'Тёмная'],
];
const FRAME_WIDTH: Record<Device, number> = { desktop: 680, phone: 375 };
const FULL_HEX = /^#?[0-9a-f]{6}$/i;

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function signsOf(view: View): Record<Lang, string> {
  return {
    ru: view.sign.saved.ru ?? view.sign.default.ru,
    en: view.sign.saved.en ?? view.sign.default.en,
  };
}

function logoNote(view: View): string {
  if (!view.site) {
    return 'У панели нет адреса сайта, поэтому логотипа в письмах не будет: вместо него первая буква названия.';
  }
  if (!view.logo) {
    return 'Логотип не загружен, поэтому в шапке первая буква названия.';
  }
  if (!view.logo.mailable) {
    return 'Логотип в формате WebP или ICO почта показывает не везде, поэтому в письмах вместо него первая буква названия. Подойдёт PNG или JPG.';
  }
  return 'Логотип и название берутся из «Оформления» сайта.';
}

type SegsProps<T extends string> = {
  label: string;
  items: Array<[T, string]>;
  value: T;
  onPick: (value: T) => void;
  disabled?: boolean;
};

function Segs<T extends string>({ label, items, value, onPick, disabled = false }: SegsProps<T>) {
  return (
    <span className="segs" role="group" aria-label={label}>
      {items.map(([key, title]) => (
        <button key={key} type="button" aria-pressed={value === key} onClick={() => onPick(key)} disabled={disabled}>
          {title}
        </button>
      ))}
    </span>
  );
}

function Swatch({ color }: { color: string }) {
  return (
    <span className="lay-chip">
      <i style={{ background: color }} />
      {color.toUpperCase()}
    </span>
  );
}

function ColorPick({ label, value, onChange, disabled }: { label: string; value: string; onChange: (value: string) => void; disabled: boolean }) {
  const [text, setText] = useState(value.toUpperCase());

  useEffect(() => {
    setText((current) => (normalizeColor(current) === normalizeColor(value) ? current : value.toUpperCase()));
  }, [value]);

  return (
    <span className="lay-pick">
      <input
        type="color"
        className="lay-swatch hov"
        value={normalizeColor(value) ?? '#000000'}
        onChange={(event) => onChange(event.target.value)}
        aria-label={`${label}: выбрать на палитре`}
        disabled={disabled}
      />
      <input
        className="field mono lay-hex"
        value={text}
        maxLength={7}
        spellCheck={false}
        autoComplete="off"
        aria-label={`${label}: код цвета`}
        aria-invalid={normalizeColor(text) === null}
        onChange={(event) => {
          setText(event.target.value);
          if (FULL_HEX.test(event.target.value.trim())) {
            onChange(normalizeColor(event.target.value) ?? value);
          }
        }}
        onBlur={() => {
          const next = normalizeColor(text);
          if (next) {
            onChange(next);
            setText(next.toUpperCase());
          } else {
            setText(value.toUpperCase());
          }
        }}
        disabled={disabled}
      />
    </span>
  );
}

function Stage({ html, device, scheme, title }: { html: string; device: Device; scheme: Scheme; title: string }) {
  const box = useRef<HTMLDivElement | null>(null);
  const [room, setRoom] = useState(0);
  const [height, setHeight] = useState(640);
  const width = FRAME_WIDTH[device];

  useLayoutEffect(() => {
    const element = box.current;
    if (!element) {
      return;
    }
    setRoom(element.clientWidth);
    const observer = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (entry) {
        setRoom(entry.contentRect.width);
      }
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const scale = room > 0 ? Math.min(1, room / width) : 1;
  const left = Math.max(0, (room - width * scale) / 2);

  return (
    <div ref={box} className={`lay-stage ${device}`} style={{ height: Math.ceil(height * scale) }}>
      <iframe
        className="lay-frame"
        title={title}
        sandbox="allow-same-origin"
        srcDoc={themed(html, scheme)}
        style={{ width, height, left, transform: `scale(${scale})` }}
        onLoad={(event) => {
          const frame = event.currentTarget;
          const root = frame.contentDocument?.documentElement;
          if (!root) {
            return;
          }
          frame.style.height = '0px';
          const next = root.scrollHeight;
          frame.style.height = `${next}px`;
          setHeight(next);
        }}
      />
    </div>
  );
}

export function SettingsMailLayout() {
  const { me } = useSession();
  const [view, setView] = useState<View | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [layout, setLayout] = useState<Layout | null>(null);
  const [signs, setSigns] = useState<Record<Lang, string>>({ ru: '', en: '' });
  const [lang, setLang] = useState<Lang>('ru');
  const [sample, setSample] = useState<Sample>('broadcast');
  const [device, setDevice] = useState<Device>('desktop');
  const [scheme, setScheme] = useState<Scheme>('light');
  const [preview, setPreview] = useState<Preview | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Note | null>(null);
  const [to, setTo] = useState(me.email ?? '');
  const [testing, setTesting] = useState(false);
  const [testNote, setTestNote] = useState<Note | null>(null);
  const signField = useRef<HTMLTextAreaElement | null>(null);
  const asked = useRef(0);

  const apply = useCallback((data: View) => {
    setView(data);
    setLayout(data.layout);
    setSigns(signsOf(data));
  }, []);

  useEffect(() => {
    api<View>('/api/admin/mail/layout')
      .then((data) => {
        apply(data);
        setError(null);
      })
      .catch((err: unknown) => setError(failText(err, 'Оформление писем не загрузилось')));
  }, [apply]);

  const problem = layout ? layoutProblem(layout) : null;
  const signProblem = view ? problemOf(signs[lang], view.sign.vars, view.sign_max, false) : null;

  useEffect(() => {
    if (!layout || problem) {
      return;
    }
    const ticket = ++asked.current;
    const timer = window.setTimeout(() => {
      api<Preview>('/api/admin/mail/layout/preview', {
        method: 'POST',
        body: { layout: sendable(layout), sign: signs, lang, sample },
      })
        .then((next) => {
          if (ticket === asked.current) {
            setPreview(next);
            setPreviewError(null);
          }
        })
        .catch((err: unknown) => {
          if (ticket === asked.current) {
            setPreviewError(failText(err, 'Письмо не собралось'));
          }
        });
    }, 300);
    return () => window.clearTimeout(timer);
  }, [layout, problem, signs, lang, sample]);

  const changed = useMemo(() => {
    if (!view || !layout) {
      return { layout: 0, signs: [] as Lang[] };
    }
    const saved = signsOf(view);
    return {
      layout: layoutChanges(layout, view.layout),
      signs: LANGS.map(([code]) => code).filter((code) => signs[code].trim() !== saved[code].trim()),
    };
  }, [view, layout, signs]);

  const unsaved = changed.layout + changed.signs.length;
  const dirty = unsaved > 0;

  useEffect(() => {
    if (!dirty) {
      return;
    }
    const onLeave = (event: BeforeUnloadEvent) => event.preventDefault();
    window.addEventListener('beforeunload', onLeave);
    return () => window.removeEventListener('beforeunload', onLeave);
  }, [dirty]);

  if (!view || !layout) {
    return (
      <SettingsLayout>
        <MailTabs />
        {error ? (
          <p className="err" role="alert">
            {error}
          </p>
        ) : (
          <p className="muted">Загружаем оформление писем…</p>
        )}
      </SettingsLayout>
    );
  }

  const english = lang === 'en';
  const sign = signs[lang];
  const signDefault = view.sign.default[lang];

  const patch = (next: Partial<Layout>) => {
    setLayout({ ...layout, ...next });
    setStatus(null);
  };

  const pickButton = (paint: Paint) => {
    patch(paint === 'custom' && !normalizeColor(layout.button_color ?? '') ? { button: paint, button_color: view.brand_button.fill } : { button: paint });
  };

  const pickBackdrop = (backdrop: Backdrop) => {
    patch(backdrop === 'custom' && !normalizeColor(layout.backdrop_color ?? '') ? { backdrop, backdrop_color: backdropColor(layout) } : { backdrop });
  };

  const setSign = (value: string) => {
    setSigns({ ...signs, [lang]: value });
    setStatus(null);
  };

  const insert = (name: string) => {
    const token = `{${name}}`;
    const element = signField.current;
    const start = element?.selectionStart ?? sign.length;
    const end = element?.selectionEnd ?? sign.length;
    setSign(sign.slice(0, start) + token + sign.slice(end));
    window.requestAnimationFrame(() => {
      element?.focus();
      element?.setSelectionRange(start + token.length, start + token.length);
    });
  };

  const save = async () => {
    if (!dirty || busy) {
      return;
    }
    if (problem) {
      setStatus({ text: problem, bad: true });
      return;
    }
    for (const code of changed.signs) {
      const wrong = problemOf(signs[code], view.sign.vars, view.sign_max, false);
      if (wrong) {
        setLang(code);
        setStatus({ text: `Подвал${code === 'en' ? ', английский' : ''}: ${wrong}`, bad: true });
        return;
      }
    }
    const body: { layout?: Layout; sign: Partial<Record<Lang, string>> } = { sign: {} };
    if (changed.layout) {
      body.layout = sendable(layout);
    }
    for (const code of changed.signs) {
      body.sign[code] = signs[code];
    }
    setBusy(true);
    setStatus(null);
    try {
      apply(await api<View>('/api/admin/mail/layout', { method: 'PUT', body }));
      setStatus({ text: 'Сохранено: письма уже уходят в новом оформлении', bad: false });
    } catch (err) {
      setStatus({ text: failText(err, 'Оформление не сохранилось'), bad: true });
    } finally {
      setBusy(false);
    }
  };

  const cancel = () => {
    apply(view);
    setStatus(null);
  };

  const sendTest = async (event: FormEvent) => {
    event.preventDefault();
    if (testing || !to.trim() || problem) {
      return;
    }
    setTesting(true);
    setTestNote(null);
    try {
      await api('/api/admin/mail/layout/test', {
        method: 'POST',
        body: { to: to.trim(), layout: sendable(layout), sign: signs, lang, sample },
      });
      setTestNote({ text: `Письмо отправлено на ${to.trim()}. Если его нет во «Входящих», проверьте «Спам».`, bad: false });
    } catch (err) {
      setTestNote({ text: failText(err, 'Письмо не отправилось'), bad: true });
    } finally {
      setTesting(false);
    }
  };

  const statusText = status?.text ?? (dirty ? `Не сохранено: ${unsaved}` : '');

  return (
    <SettingsLayout>
      <MailTabs />
      <div className="ml-head">
        <div className="head-stack">
          <h2 className="section-title">Оформление писем</h2>
          <span className="muted">Как выглядят письма рассылок и письма, которые панель отправляет сама. Тексты пишутся в «Рассылках» и «Шаблонах писем».</span>
        </div>
        <span className="segs ml-langs" role="group" aria-label="Язык писем">
          {LANGS.map(([code, title]) => (
            <button key={code} type="button" aria-pressed={lang === code} onClick={() => setLang(code)}>
              {title}
              {changed.signs.includes(code) ? <span className="bt-count">1</span> : null}
            </button>
          ))}
        </span>
      </div>
      {english && !view.english ? (
        <p className="cap ml-note">Английский сейчас выключен в «Языках»: подвал на английском сохранится и заработает, когда его включат.</p>
      ) : null}
      <div className="ml-grid lay-grid">
        <section className="sec lay-form" aria-label="Оформление">
          <div className="row">
            <span className="rl">Шапка</span>
            <div className="rc">
              <Segs label="Шапка" items={HEADERS} value={layout.header} onPick={(header) => patch({ header })} disabled={busy} />
              <span className="cap">
                {logoNote(view)}{' '}
                <Link className="lay-a" to="/admin/settings/look">
                  {view.logo ? 'Поменять логотип' : 'Загрузить логотип'}
                </Link>
              </span>
            </div>
          </div>
          <div className="row">
            <span className="rl">Цвет кнопок</span>
            <div className="rc">
              <span className="lay-line">
                <Segs label="Цвет кнопок" items={BUTTONS} value={layout.button} onPick={pickButton} disabled={busy} />
                {layout.button === 'custom' ? (
                  <ColorPick label="Цвет кнопок" value={layout.button_color ?? view.brand_button.fill} onChange={(button_color) => patch({ button_color })} disabled={busy} />
                ) : (
                  <Swatch color={view.brand_button.fill} />
                )}
              </span>
              <span className="cap">Надпись на кнопке сама становится тёмной или белой, чтобы её было видно.</span>
            </div>
          </div>
          <div className="row">
            <span className="rl">Фон вокруг письма</span>
            <div className="rc">
              <span className="lay-line">
                <Segs label="Фон вокруг письма" items={BACKDROPS} value={layout.backdrop} onPick={pickBackdrop} disabled={busy} />
                {layout.backdrop === 'custom' ? (
                  <ColorPick label="Фон вокруг письма" value={backdropColor(layout)} onChange={(backdrop_color) => patch({ backdrop_color })} disabled={busy} />
                ) : (
                  <Swatch color={backdropColor(layout)} />
                )}
              </span>
            </div>
          </div>
          <div className="row">
            <span className="rl">Углы</span>
            <div className="rc">
              <Segs label="Углы" items={CORNERS} value={layout.corners} onPick={(corners) => patch({ corners })} disabled={busy} />
            </div>
          </div>
          <div className="row">
            <span className="rl">Шрифт</span>
            <div className="rc">
              <Segs label="Шрифт" items={FONTS} value={layout.font} onPick={(font) => patch({ font })} disabled={busy} />
              <span className="cap">Почта не загружает шрифты с сайтов, поэтому только те, что есть на телефонах и компьютерах.</span>
            </div>
          </div>
          <div className="row">
            <label className="rl" htmlFor={`lay-sign-${lang}`}>
              Подвал
            </label>
            <div className="rc">
              <textarea
                id={`lay-sign-${lang}`}
                ref={signField}
                className="field ml-text"
                rows={rowsOf(sign, 3)}
                value={sign}
                aria-invalid={signProblem !== null}
                onChange={(event) => setSign(event.target.value)}
                disabled={busy}
                lang={lang}
              />
              <Chips vars={view.sign.vars} onInsert={insert} disabled={busy} />
              <span className="ml-meta">
                <span className={signProblem ? 'err' : 'cap'}>
                  {signProblem ??
                    (english
                      ? 'Подвал писем на английском.'
                      : 'Строки под текстом каждого письма. Ссылка «Отписаться» внизу рассылок добавляется сама.')}
                </span>
                <span className="cap num">
                  {textLength(sign)} / {view.sign_max}
                </span>
                {sign.trim() !== signDefault ? (
                  <button type="button" className="bt-reset hov" onClick={() => setSign(signDefault)} disabled={busy}>
                    Вернуть как было
                  </button>
                ) : null}
              </span>
            </div>
          </div>
        </section>
        <aside className="sec ml-pv lay-pv" aria-label="Как увидит клиент">
          <span className="ml-pv-title">Как увидит клиент</span>
          <span className="lay-tools">
            <Segs label="Какое письмо" items={SAMPLES} value={sample} onPick={setSample} />
            <Segs label="Где смотреть" items={DEVICES} value={device} onPick={setDevice} />
            <Segs label="Тема почты" items={SCHEMES} value={scheme} onPick={setScheme} />
          </span>
          {preview ? (
            <>
              <span className="ml-env">
                <span className="ml-env-from">{preview.from}</span>
                <span className="ml-env-subject">{preview.subject}</span>
              </span>
              <Stage key={device} html={preview.html} device={device} scheme={scheme} title={`Письмо «${preview.subject}»`} />
            </>
          ) : (
            <span className="cap">{previewError ? null : 'Собираем письмо…'}</span>
          )}
          {problem ? <span className="err">{problem}</span> : null}
          {previewError ? <span className="err">{previewError}</span> : null}
          <form className="ml-test" onSubmit={(event) => void sendTest(event)}>
            <label className="ml-label" htmlFor="lay-test-to">
              Проверка
            </label>
            <span className="ml-test-row">
              <input
                id="lay-test-to"
                className="field"
                type="email"
                value={to}
                placeholder="Куда отправить"
                onChange={(event) => setTo(event.target.value)}
                disabled={testing}
              />
              <button type="submit" className="b40 hov" disabled={testing || !to.trim() || !view.sends || problem !== null}>
                {testing ? 'Отправляем…' : 'Отправить себе'}
              </button>
            </span>
            <span className={testNote?.bad ? 'err' : 'cap'} role={testNote?.bad ? 'alert' : 'status'}>
              {testNote?.text ??
                (view.sends
                  ? `Придёт ${sample === 'broadcast' ? 'пример рассылки' : 'код для входа на выдуманных данных'} в этом оформлении, даже если его ещё не сохранили. Тёмную тему почта включает сама, её стоит проверить на телефоне.`
                  : 'Проверка заработает, когда во вкладке «Отправка» выберут способ отправки')}
            </span>
          </form>
        </aside>
      </div>
      <div className="ml-save">
        <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy || !dirty}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line hov" onClick={cancel} disabled={busy || !dirty}>
          Отменить
        </button>
        <span role="status" className={status?.bad ? 'bad' : undefined}>
          {statusText}
        </span>
      </div>
    </SettingsLayout>
  );
}
