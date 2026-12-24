import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { count } from '../../lib/format';
import type { Lang } from '../../lib/i18n';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { Field, Grip, MoveButtons, PhraseField, TargetField, useDragOrder, weight } from '../miniapp/fields';
import { moved, type SectionInfo } from '../miniapp/model';
import { PictureSlots } from '../miniapp/PictureSlots';
import { Switch } from '../ui';
import '../form.css';
import '../miniapp/mini-editor.css';
import './faq.css';
import './highlights.css';
import { IMAGE_TYPES, sendPicture } from './highlightsImage';
import {
  bannerProblem,
  blankItem,
  canonical,
  HIGHLIGHTS_API,
  itemProblem,
  missing,
  pictureUrl,
  placesOf,
  sameItems,
  type Banner,
  type HighlightLimits,
  type HighlightsView,
  type Item,
  type Place,
} from './highlightsModel';
import { SettingsLayout } from './SettingsLayout';

type Row = Item & { key: number };

let nextKey = 0;

function keyed(items: Item[]): Row[] {
  return items.map((item) => ({ ...item, key: nextKey++ }));
}

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function upper(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

function usePicker(multiple: boolean, onFiles: (files: File[]) => void) {
  const input = useRef<HTMLInputElement>(null);
  return {
    pick: () => input.current?.click(),
    field: (
      <input
        ref={input}
        type="file"
        accept={IMAGE_TYPES.join(',')}
        multiple={multiple}
        hidden
        onChange={(e) => {
          const files = [...(e.target.files ?? [])];
          e.target.value = '';
          if (files.length) {
            onFiles(files);
          }
        }}
      />
    ),
  };
}

type EditorProps = {
  item: Item;
  name: string;
  lang: Lang;
  limits: HighlightLimits;
  sections: SectionInfo[];
  busy: boolean;
  onPatch: (patch: (item: Item) => Partial<Item>) => void;
  onLoading: (by: number) => void;
};

function HighlightEditor({ item, name, lang, limits, sections, busy, onPatch, onLoading }: EditorProps) {
  const [chosen, setChosen] = useState(0);
  const [loading, setLoading] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const locked = busy || loading !== null;

  const work = async (what: string, run: () => Promise<void>) => {
    setLoading(what);
    setError(null);
    onLoading(1);
    try {
      await run();
    } catch (err) {
      setError(failText(err, 'Картинка не загрузилась'));
    } finally {
      setLoading(null);
      onLoading(-1);
    }
  };

  const send = (place: Place, max: number) => async (file: File) => {
    setLoading(place);
    setError(null);
    onLoading(1);
    try {
      return await sendPicture(file, place, max);
    } finally {
      setLoading(null);
      onLoading(-1);
    }
  };

  const more = usePicker(true, (files) => {
    const room = limits.banners - item.banners.length;
    void work('banners', async () => {
      for (const file of files.slice(0, room)) {
        const image = await sendPicture(file, 'banner', limits.banner_bytes);
        onPatch((now) => (now.banners.length < limits.banners ? { banners: [...now.banners, { image }] } : {}));
      }
      if (files.length > room) {
        setError(`Больше ${limits.banners} баннеров не поместится: лишние не загружены`);
      }
    });
  });

  const at = Math.min(chosen, item.banners.length - 1);
  const banner = item.banners[at];
  const setBanner = (index: number, patch: Partial<Banner>) => onPatch((now) => ({ banners: now.banners.map((other, n) => (n === index ? { ...other, ...patch } : other)) }));
  const shift = (to: number) => {
    onPatch((now) => ({ banners: moved(now.banners, at, to) }));
    setChosen(to);
  };
  const problem = banner ? bannerProblem(banner, limits) : null;

  return (
    <>
      <div className="hla-two">
        <PhraseField label="Заголовок" value={item.title} lang={lang} max={limits.title} onChange={(title) => onPatch(() => ({ title: title ?? { ru: '' } }))} hint={`До ${limits.title} символов, под кругом видно около 10`} placeholder="Например: Скидки" />
        <Field label="Обложка" hint="Лишнее по краям обрежем до квадрата. Без светлой в обеих темах видна основная">
          <PictureSlots
            shape="round"
            what={`обложка «${name}»`}
            types={IMAGE_TYPES}
            send={send('cover', limits.cover_bytes)}
            disabled={locked}
            slots={[
              { key: 'main', name: 'Основная', back: 'dark', src: pictureUrl(item.cover), required: true, onChange: (cover) => onPatch(() => ({ cover })) },
              { key: 'light', name: 'Светлая тема', back: 'light', src: pictureUrl(item.cover_light), onChange: (cover_light) => onPatch(() => ({ cover_light })) },
            ]}
          />
        </Field>
        <div className="mce-field">
          <span className="mce-label">Где показывать</span>
          <span className="hla-places" role="group" aria-label="Где показывать">
            <label>
              <input type="checkbox" checked={item.miniapp} onChange={() => onPatch((now) => ({ miniapp: !now.miniapp }))} disabled={busy} />
              Мини-приложение
            </label>
            <label>
              <input type="checkbox" checked={item.cabinet} onChange={() => onPatch((now) => ({ cabinet: !now.cabinet }))} disabled={busy} />
              Кабинет
            </label>
          </span>
        </div>
        <label className="mce-field">
          <span className="mce-label">Секунд на баннер</span>
          <input
            className="field hla-seconds"
            type="number"
            inputMode="numeric"
            min={limits.seconds_min}
            max={limits.seconds_max}
            step={1}
            value={item.seconds || ''}
            onChange={(e) => {
              const seconds = Number(e.target.value);
              onPatch(() => ({ seconds }));
            }}
            disabled={busy}
          />
          <span className="cap">
            От {limits.seconds_min} до {limits.seconds_max}
          </span>
        </label>
      </div>

      <div className="mce-field">
        <span className="mce-label">{item.banners.length ? `Баннеры: ${item.banners.length} из ${limits.banners}` : 'Баннеры'}</span>
        <div className="hla-grid">
          {item.banners.map((each, index) => (
            <button key={index} type="button" className="hla-tile" aria-pressed={index === at} onClick={() => setChosen(index)} aria-label={`Баннер ${index + 1}`}>
              <img src={pictureUrl(each.image) ?? ''} alt="" loading="lazy" draggable={false} />
              <span className={bannerProblem(each, limits) ? 'err' : undefined}>
                {index + 1}
                {each.button?.label.ru ? ` · ${each.button.label.ru}` : ''}
              </span>
            </button>
          ))}
          {item.banners.length < limits.banners ? (
            <button type="button" className="hla-add" onClick={more.pick} disabled={locked}>
              {loading === 'banners' ? 'Загружаем…' : 'Добавить баннеры'}
            </button>
          ) : null}
          {more.field}
        </div>
        <span className="cap">Лучше всего 1080×1920, а под высокий экран iPhone — 1080×2340. PNG, JPEG или WebP, большие картинки уменьшим перед загрузкой</span>
        {error ? (
          <span className="err" role="alert">
            {error}
          </span>
        ) : null}
      </div>

      {banner ? (
        <div className="hla-banner" role="group" aria-label={`Баннер ${at + 1}`}>
          <strong>Баннер {at + 1}</strong>
          <div className="hla-pics">
            <PictureSlots
              key={`pics-${at}`}
              shape="tall"
              what={`баннер ${at + 1}`}
              types={IMAGE_TYPES}
              send={send('banner', limits.banner_bytes)}
              disabled={locked}
              slots={[
                { key: 'main', name: 'Основная', back: 'dark', src: pictureUrl(banner.image), required: true, onChange: (image) => image && setBanner(at, { image }) },
                { key: 'light', name: 'Светлая тема', back: 'light', src: pictureUrl(banner.image_light), onChange: (image_light) => setBanner(at, { image_light }) },
              ]}
            />
            <div className="hla-side">
              <PhraseField
                key={`text-${at}`}
                label="Текст кнопки"
                value={banner.button?.label}
                lang={lang}
                max={limits.button}
                onChange={(label) => setBanner(at, { button: { label: label ?? { ru: '' }, to: banner.button?.to ?? null } })}
                hint={lang === 'en' && banner.button?.label.ru ? undefined : 'Пусто — баннер без кнопки'}
                placeholder="Например: Выбрать тариф"
              />
              {banner.button?.label.ru || banner.button?.label.en ? (
                <TargetField key={`to-${at}`} label="Куда ведёт" to={banner.button.to} onChange={(to) => setBanner(at, { button: { label: banner.button?.label ?? { ru: '' }, to } })} sections={sections} max={limits.url} />
              ) : null}
              <span className="cap">Светлая необязательна: без неё в обеих темах видна основная</span>
            </div>
          </div>
          {problem && !problem.startsWith('укажите') ? <span className="err">{upper(problem)}</span> : null}
          <div className="mce-foot">
            <button type="button" className="b36" disabled={at === 0 || locked} onClick={() => shift(at - 1)} aria-label={`Баннер ${at + 1}: раньше`}>
              Раньше
            </button>
            <button type="button" className="b36" disabled={at === item.banners.length - 1 || locked} onClick={() => shift(at + 1)} aria-label={`Баннер ${at + 1}: позже`}>
              Позже
            </button>
            <button type="button" className="mce-reset" disabled={locked} onClick={() => onPatch((now) => ({ banners: now.banners.filter((_, n) => n !== at) }))}>
              Удалить баннер
            </button>
          </div>
        </div>
      ) : null}
    </>
  );
}

export function SettingsHighlights() {
  const phone = usePhone();
  const [view, setView] = useState<HighlightsView | null>(null);
  const [rows, setRows] = useState<Row[]>([]);
  const [open, setOpen] = useState<number | null>(null);
  const [lang, setLang] = useState<Lang>('ru');
  const [busy, setBusy] = useState(false);
  const [loading, setLoading] = useState(0);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState('');

  const load = useCallback(async () => {
    setLoadError(null);
    try {
      const next = await api<HighlightsView>(HIGHLIGHTS_API);
      setView(next);
      setRows(keyed(next.items));
    } catch (err) {
      setLoadError(failText(err, 'Подборки не загрузились'));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const dirty = useMemo(() => !!view && !sameItems(view.items, rows), [view, rows]);

  useEffect(() => {
    if (!dirty) {
      return;
    }
    const onLeave = (event: BeforeUnloadEvent) => event.preventDefault();
    window.addEventListener('beforeunload', onLeave);
    return () => window.removeEventListener('beforeunload', onLeave);
  }, [dirty]);

  const change = (next: (rows: Row[]) => Row[]) => {
    setRows(next);
    setError(null);
    setNote('');
  };
  const move = (from: number, to: number) => change((now) => moved(now, from, to));
  const order = useDragOrder('highlights', move);

  if (!view) {
    return (
      <SettingsLayout>
        {loadError ? (
          <>
            <p className="err" role="alert">
              {loadError}
            </p>
            <div>
              <button type="button" className="b36 hov" onClick={() => void load()}>
                Повторить
              </button>
            </div>
          </>
        ) : (
          <p className="muted">Загружаем подборки…</p>
        )}
      </SettingsLayout>
    );
  }

  const { limits } = view;
  const shownLang: Lang = view.english ? lang : 'ru';
  const problems = rows.map((item) => itemProblem(item, limits));
  const broken = problems.findIndex((problem) => problem !== null);
  const locked = busy || loading > 0;

  const add = () => {
    const [row] = keyed([blankItem()]);
    if (row) {
      change((now) => [...now, row]);
      setOpen(row.key);
    }
  };

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const next = await api<HighlightsView>(HIGHLIGHTS_API, { method: 'PUT', body: canonical(rows) });
      setView(next);
      setRows((now) => next.items.map((item, index) => ({ ...item, key: now[index]?.key ?? nextKey++ })));
      setNote('Сохранено');
    } catch (err) {
      setError(failText(err, 'Подборки не сохранились'));
    } finally {
      setBusy(false);
    }
  };

  const cancel = () => {
    setRows(keyed(view.items));
    setOpen(null);
    setError(null);
    setNote('');
  };

  const bad = error ?? (broken >= 0 ? `Подборка ${broken + 1}: ${problems[broken]}` : null);

  return (
    <SettingsLayout>
      <div className="mce faq">
        <section className="sec" aria-labelledby="hla-h">
          <div className="sec-head">
            <h2 id="hla-h" className="section-title">
              Актуальное
            </h2>
            <span className="muted">Подборки баннеров вверху главной кабинета и мини-приложения: клиент нажимает на круг и листает. Пока включённых подборок нет, главная выглядит как раньше.</span>
          </div>
        </section>

        <div className="faq-bar">
          <h3 className="faq-count">{rows.length ? `${count(rows.length, 'подборка', 'подборки', 'подборок')} из ${limits.items}` : 'Подборок пока нет'}</h3>
          {view.bytes > 0 ? <span className="cap">Картинки занимают {weight(view.bytes)}</span> : null}
          {view.english ? (
            <span className="segs" role="group" aria-label="Язык текстов">
              {(['ru', 'en'] as Lang[]).map((value) => (
                <button key={value} type="button" aria-pressed={lang === value} onClick={() => setLang(value)}>
                  {value.toUpperCase()}
                </button>
              ))}
            </span>
          ) : null}
        </div>

        {rows.length ? (
          <div className="mce-items">
            {rows.map((item, index) => {
              const name = item.title.ru?.trim() || `Подборка ${index + 1}`;
              const problem = problems[index];
              const lacks = missing(item);
              const expanded = open === item.key;
              const cover = pictureUrl(item.cover);
              const patch = (next: (item: Item) => Partial<Item>) => change((now) => now.map((other) => (other.key === item.key ? { ...other, ...next(other) } : other)));
              const about = problem
                ? upper(problem)
                : item.on
                  ? `${count(item.banners.length, 'баннер', 'баннера', 'баннеров')} · ${placesOf(item)}`
                  : lacks
                    ? `Выключена. Чтобы включить, ${lacks}`
                    : 'Выключена, клиенты её не видят';
              return (
                <div key={item.key} className={`mce-item${expanded ? ' open' : ''}${item.on ? '' : ' muted'}${order.mark(index)}`} data-drag="" {...order.row(index)}>
                  <div className="mce-item-head">
                    <Grip order={order} index={index} phone={phone || rows.length < 2} name={name} />
                    {cover ? <img className="hla-round small" src={cover} alt="" draggable={false} /> : <span className="hla-round small" aria-hidden="true" />}
                    <button type="button" className="mce-item-main" aria-expanded={expanded} onClick={() => setOpen(expanded ? null : item.key)}>
                      <span className="mce-item-text">
                        <span className="mce-item-name">{name}</span>
                        <span className={problem ? 'err' : 'cap'}>{about}</span>
                      </span>
                      <Icon name="chevron-down" size={16} />
                    </button>
                    <Switch on={item.on} onToggle={() => patch((now) => ({ on: !now.on }))} label={`Показывать «${name}»`} disabled={busy || (!item.on && lacks !== null)} />
                  </div>
                  {expanded ? (
                    <div className="mce-item-body">
                      <HighlightEditor item={item} name={name} lang={shownLang} limits={limits} sections={view.sections} busy={busy} onPatch={patch} onLoading={(by) => setLoading((n) => n + by)} />
                      <div className="mce-foot">
                        <MoveButtons name={name} first={index === 0} last={index === rows.length - 1} onUp={() => move(index, index - 1)} onDown={() => move(index, index + 1)} />
                        <button type="button" className="mce-reset" onClick={() => (change((now) => now.filter((other) => other.key !== item.key)), setOpen(null))} disabled={locked}>
                          Удалить подборку
                        </button>
                      </div>
                    </div>
                  ) : null}
                </div>
              );
            })}
          </div>
        ) : null}

        <div className="faq-add">
          {rows.length < limits.items ? (
            <button type="button" className="b36 hov" onClick={add} disabled={busy}>
              Добавить подборку
            </button>
          ) : (
            <span className="cap">Больше {limits.items} подборок не поместится</span>
          )}
        </div>

        <div className="mce-save">
          <button type="button" className="btn-main" onClick={() => void save()} disabled={!dirty || locked || broken >= 0}>
            {busy ? 'Сохраняем…' : 'Сохранить'}
          </button>
          <button type="button" className="btn-line hov" onClick={cancel} disabled={!dirty || locked}>
            Отменить
          </button>
          <span role="status" className={bad ? 'bad' : undefined}>
            {bad ?? (dirty ? 'Клиенты увидят изменения после сохранения' : note)}
          </span>
        </div>
      </div>
    </SettingsLayout>
  );
}
