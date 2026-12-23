import { useEffect, useId, useRef, useState } from 'react';
import { ApiError } from '../../lib/api';
import { Link } from 'react-router';
import { BRAND_LOGO, FONT_ONEST, FONT_SYSTEM, hexOf, logoUrl, withColor, type ColorVar, type Look, type Shade } from './look';
import { sendSiteFont, sendSiteImage, type SiteFieldsState } from './useSiteFields';

type Parts = { site: SiteFieldsState };

function useSend(send: (file: File) => Promise<string>, done: (value: string) => void) {
  const input = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const take = async (file: File | undefined) => {
    if (!file) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      done(await send(file));
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Файл не загрузился');
    } finally {
      setBusy(false);
    }
  };
  return { input, busy, error, take, open: () => input.current?.click() };
}

function Logo({ site }: Parts) {
  const id = useId();
  const view = site.view;
  const logo = site.look.logo;
  const own = useSend(
    async (file) => (await sendSiteImage(file, view?.limits.image_bytes ?? 0)).value,
    (value) => site.setLook((look) => ({ ...look, logo: value })),
  );
  if (!view) {
    return null;
  }
  const mine = logo !== null && logo !== BRAND_LOGO;
  const src = logoUrl(site.look, view);
  const pick = (value: string | null) => site.setLook((look) => ({ ...look, logo: value }));
  return (
    <div className="lde-field" role="group" aria-labelledby={id}>
      <span id={id} className="lde-label">
        Логотип
      </span>
      <span className="ows-logo">
        {src ? <img className="ows-logo-pic" src={src} alt="" /> : null}
        <span className="segs" role="group" aria-labelledby={id}>
          <button type="button" aria-pressed={logo === null} onClick={() => pick(null)}>
            Из архива
          </button>
          <button type="button" aria-pressed={logo === BRAND_LOGO} onClick={() => pick(BRAND_LOGO)}>
            Из «Оформления»
          </button>
          <button type="button" aria-pressed={mine} disabled={own.busy} onClick={own.open}>
            {own.busy ? 'Загружаем…' : 'Свой'}
          </button>
        </span>
      </span>
      {logo === BRAND_LOGO && !view.brand_logo ? (
        <span className="cap">
          В «Оформлении» логотипа нет, на сайте останется логотип из архива. <Link to="/admin/settings/look">Загрузить</Link>
        </span>
      ) : null}
      {own.error ? (
        <span className="err" role="alert">
          {own.error}
        </span>
      ) : null}
      <input
        ref={own.input}
        type="file"
        accept="image/png,image/jpeg,image/webp,image/svg+xml"
        hidden
        onChange={(e) => {
          const file = e.target.files?.[0];
          e.target.value = '';
          void own.take(file);
        }}
      />
    </div>
  );
}

function ColorPart({ color, part, look, onPick }: { color: ColorVar; part: keyof Shade; look: Look; onPick: (value: string) => void }) {
  const value = look.colors[color.name]?.[part] ?? color[part] ?? '';
  const [text, setText] = useState(value.toUpperCase());
  useEffect(() => {
    setText((now) => (hexOf(now) === value ? now : value.toUpperCase()));
  }, [value]);
  const label = `${color.label}, ${part === 'light' ? 'светлая тема' : 'тёмная тема'}`;
  return (
    <span className="ows-color">
      <input type="color" className="ows-swatch" value={value || '#000000'} aria-label={`${label}: выбрать на палитре`} onChange={(e) => onPick(e.target.value)} />
      <input
        className="field mono ows-hex"
        value={text}
        maxLength={7}
        spellCheck={false}
        autoComplete="off"
        aria-label={`${label}: код цвета`}
        aria-invalid={hexOf(text) === null ? true : undefined}
        onChange={(e) => {
          setText(e.target.value);
          const next = hexOf(e.target.value);
          if (next && e.target.value.trim().length >= 6) {
            onPick(next);
          }
        }}
        onBlur={() => {
          const next = hexOf(text);
          if (next) {
            onPick(next);
          }
          setText((next ?? value).toUpperCase());
        }}
      />
    </span>
  );
}

function Colors({ site }: Parts) {
  const id = useId();
  const colors = site.view?.appearance.colors ?? [];
  const dark = colors.some((color) => color.dark);
  const changed = colors.some((color) => site.look.colors[color.name]);
  const drop = () =>
    site.setLook((look) => ({ ...look, colors: Object.fromEntries(Object.entries(look.colors).filter(([name]) => !colors.some((color) => color.name === name))) }));
  return (
    <div className="lde-field" role="group" aria-labelledby={id}>
      <span className="ows-field-head">
        <span id={id} className="lde-label">
          Цвета
        </span>
        {changed ? (
          <button type="button" className="ows-back" aria-label="Цвета: вернуть из архива" onClick={drop}>
            Вернуть из архива
          </button>
        ) : null}
      </span>
      <div className={dark ? 'ows-colors two' : 'ows-colors'}>
        {dark ? (
          <span className="ows-color-row ows-color-head" aria-hidden="true">
            <span />
            <span>Светлая</span>
            <span>Тёмная</span>
          </span>
        ) : null}
        {colors.map((color) => (
          <span key={color.name} className="ows-color-row">
            <span className="ows-color-name">{color.label}</span>
            <ColorPart color={color} part="light" look={site.look} onPick={(value) => site.setLook((look) => withColor(look, color, 'light', value))} />
            {color.dark ? <ColorPart color={color} part="dark" look={site.look} onPick={(value) => site.setLook((look) => withColor(look, color, 'dark', value))} /> : null}
          </span>
        ))}
      </div>
    </div>
  );
}

const OWN = 'own';

function Font({ site }: Parts) {
  const id = useId();
  const font = site.look.font;
  const mine = font !== null && font !== FONT_ONEST && font !== FONT_SYSTEM;
  const own = useSend(
    async (file) => (await sendSiteFont(file, site.view?.limits.font_bytes ?? 0)).value,
    (value) => site.setLook((look) => ({ ...look, font: value })),
  );
  return (
    <div className="lde-field">
      <label htmlFor={id} className="lde-label">
        Шрифт
      </label>
      <select
        id={id}
        className="field"
        value={mine ? OWN : (font ?? '')}
        disabled={own.busy}
        onChange={(e) => {
          const next = e.target.value;
          if (next === OWN) {
            own.open();
          } else {
            site.setLook((look) => ({ ...look, font: next || null }));
          }
        }}
      >
        <option value="">Из архива</option>
        <option value={FONT_ONEST}>Onest</option>
        <option value={FONT_SYSTEM}>Системный</option>
        <option value={OWN}>{own.busy ? 'Загружаем…' : 'Свой файл WOFF2'}</option>
      </select>
      {mine ? (
        <button type="button" className="ows-back" disabled={own.busy} onClick={own.open}>
          Заменить файл
        </button>
      ) : null}
      {own.error ? (
        <span className="err" role="alert">
          {own.error}
        </span>
      ) : null}
      <input
        ref={own.input}
        type="file"
        accept=".woff2,font/woff2"
        hidden
        onChange={(e) => {
          const file = e.target.files?.[0];
          e.target.value = '';
          void own.take(file);
        }}
      />
    </div>
  );
}

export function SiteLook({ site }: Parts) {
  const appearance = site.view?.appearance;
  return (
    <>
      {appearance?.logo ? <Logo site={site} /> : null}
      {appearance?.colors.length ? <Colors site={site} /> : null}
      {appearance?.font ? <Font site={site} /> : null}
    </>
  );
}
