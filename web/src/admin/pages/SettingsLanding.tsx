import { useCallback, useEffect, useId, useMemo, useRef, useState, type DragEvent, type ReactNode } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { count } from '../../lib/format';
import { inLang, known, loadEnglish, t, type Lang } from '../../lib/i18n';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { botLink } from '../../lib/referral';
import { useSite } from '../../lib/site';
import {
  appsNote,
  BLOCK_NAMES,
  CTA_BUTTONS,
  ctaText,
  ctaTitle,
  DEFAULT_APPS,
  DEFAULT_MENU,
  DEFAULT_ORDER,
  DEFAULT_TEXT,
  defaultBlocks,
  defaultItems,
  flippedHidden,
  FOOTER_LINKS,
  footerProblem,
  HERO_BUTTONS,
  HERO_TITLE,
  heroLead,
  heroNote,
  isOn,
  isRow,
  landingContext,
  localize,
  movedOrder,
  normalizeBlocks,
  PREVIEW_MESSAGES,
  rowOffers,
  sameTerm,
  serversNote,
  termLabel,
  termOf,
  text,
  visibleSections,
  type Art,
  type Block,
  type BlockKind,
  type BlockOf,
  type ItemKind,
  type LandingContext,
  type LandingImage,
  type LandingItem,
  type LandingLink,
  type MenuKind,
  type Offer,
  type PlansLayout,
  type PreviewDraft,
  type PublicCatalog,
  type SectionKind,
  type ShownBlock,
  type Term,
  type Words,
} from '../../site/landingModel';
import { phraseOf, sameWords, untranslatedIn } from '../../site/landingWords';
import type { ModulesData, ModuleView } from '../modules/model';
import { Switch } from '../ui';
import { PreviewFail, usePreviewFrame } from '../previewFrame';
import { CssEditor } from '../css/CssEditor';
import { useSize } from '../useSize';
import { MainPageCard, MainPagePicker, useOwnSite } from '../ownSite/OwnSite';
import { fieldInputId, SiteBlocks } from '../ownSite/SiteBlocks';
import { SitePreview, type SiteFocus } from '../ownSite/SitePreview';
import { allFields, type SiteField } from '../ownSite/fields';
import { LOOK_KEY } from '../ownSite/look';
import { useSiteFields } from '../ownSite/useSiteFields';
import { mainPage, previewSource, type MainPage, type OwnSiteView, type PreviewSource } from '../ownSite/model';
import { cssOut, joinStyles, linesOf, placeProblems, readTexts, sameCss, type CssTexts } from '../css/cssText';
import { useCssCheck } from '../css/useCssCheck';
import { CSS_PLACES, type CssPlace } from './landingCss';
import {
  chars,
  IMAGE_RULES,
  ImageField,
  itemProblem,
  ItemsEditor,
  LIMITS,
  linkProblem,
  LinksEditor,
  sameItems,
  sendImage,
  textProblem,
  weight,
  WordsField,
  type ImageRules,
  type Limits,
} from './landingFields';
import { SNIPPETS } from './landingSnippets';
import { SettingsLayout } from './SettingsLayout';
import '../form.css';
import './landing-editor.css';

type AdminLanding = { blocks?: unknown; css?: unknown; styles?: unknown; limits?: Partial<Limits>; image?: ImageRules; english?: boolean };
type SiteSearch = { indexing: boolean };
type Device = 'desktop' | 'phone';
type PreviewTheme = 'light' | 'dark';
type Focus = { kind: BlockKind; n: number };
type Row = BlockKind | 'css';

const CSS_PATH = '/api/admin/settings/landing/css';
const PREVIEW_PATH = '/admin/landing-preview';
const KIND_SET = new Set<string>(DEFAULT_ORDER);

function pinned(kind: BlockKind): boolean {
  return kind === 'hero' || kind === 'footer';
}

function compact<T extends object>(value: T): T {
  const out: Record<string, unknown> = {};
  for (const [key, entry] of Object.entries(value)) {
    if (entry !== undefined && entry !== null) {
      out[key] = entry;
    }
  }
  return out as T;
}

function sameLinks(a: LandingLink[], b: LandingLink[]): boolean {
  return a.length === b.length && a.every((link, i) => sameWords(link.label, b[i]?.label) && link.to === b[i]?.to);
}

function linksOut(links: LandingLink[] | null | undefined, defaults: LandingLink[]): LandingLink[] | undefined {
  if (!links) {
    return undefined;
  }
  const out = links.map((link) => ({ label: link.label, to: link.to }));
  return sameLinks(out, defaults) ? undefined : out;
}

function imageOut(image: LandingImage | null | undefined): LandingImage | undefined {
  return image?.tag ? { tag: image.tag } : undefined;
}

function itemsOut(kind: ItemKind, items: LandingItem[] | null | undefined): LandingItem[] | undefined {
  if (!items || sameItems(kind, items)) {
    return undefined;
  }
  return items.map((item) =>
    item.std
      ? { std: item.std }
      : compact({
          title: item.title ?? '',
          text: item.text ? item.text : undefined,
          link: item.link ? { label: item.link.label, to: item.link.to } : undefined,
          image: imageOut(item.image),
        }),
  );
}

function appsOut(apps: string[] | null | undefined): string[] | undefined {
  if (!apps) {
    return undefined;
  }
  return apps.length === DEFAULT_APPS.length && apps.every((app, i) => app === DEFAULT_APPS[i]) ? undefined : apps;
}

function canonical(blocks: Block[]): Block[] {
  return blocks.map((block): Block => {
    switch (block.kind) {
      case 'hero': {
        const art: Art = block.art ?? 'default';
        return compact({
          kind: 'hero' as const,
          title: block.title,
          lead: block.lead,
          note: block.note,
          buttons: linksOut(block.buttons, HERO_BUTTONS),
          art: art === 'default' ? undefined : art,
          image: art === 'image' ? imageOut(block.image) : undefined,
        });
      }
      case 'features':
      case 'steps':
      case 'faq':
        return compact({ kind: block.kind, on: isOn(block), title: block.title, menu: block.menu, items: itemsOut(block.kind, block.items) }) as Block;
      case 'plans':
        return compact({
          kind: 'plans' as const,
          on: isOn(block),
          title: block.title,
          menu: block.menu,
          text: block.text,
          featured: block.featured,
          featured_label: block.featured ? block.featured_label : undefined,
          layout: isRow(block.layout) ? block.layout : undefined,
          order: isRow(block.layout) && block.order?.length ? block.order : undefined,
          hidden: isRow(block.layout) && block.hidden?.length ? block.hidden : undefined,
          flags: block.flags || undefined,
        });
      case 'servers':
        return compact({
          kind: 'servers' as const,
          on: isOn(block),
          menu: block.menu,
          servers_title: block.servers_title,
          servers_note: block.servers_note,
          apps_title: block.apps_title,
          apps: appsOut(block.apps),
          apps_note: block.apps_note,
          flags: block.flags || undefined,
        });
      case 'cta':
        return compact({ kind: 'cta' as const, on: isOn(block), title: block.title, text: block.text, buttons: linksOut(block.buttons, CTA_BUTTONS) });
      case 'footer':
        return compact({ kind: 'footer' as const, text: block.text, links: linksOut(block.links, FOOTER_LINKS) });
    }
  });
}

function sent(blocks: Block[]): Block[] {
  return canonical(blocks).map((block) => (block.kind === 'plans' || block.kind === 'servers' ? { ...block, flags: block.flags === true } : block));
}

function customized(block: Block): boolean {
  const plain = canonical([block])[0] as Record<string, unknown>;
  return Object.keys(plain).some((key) => key !== 'kind' && key !== 'on');
}

function problemsOf(blocks: Block[], limits: Limits): string[] {
  const out: string[] = [];
  const add = (kind: BlockKind, what: string, problem: string | null) => {
    if (problem) {
      out.push(`${BLOCK_NAMES[kind]}, ${what}: ${problem.charAt(0).toLowerCase()}${problem.slice(1)}`);
    }
  };
  const field = (kind: BlockKind, what: string, value: Words, max: number, required = false) => {
    const { ru, en } = phraseOf(value);
    if (ru !== null) {
      add(kind, what, textProblem(ru, max, required));
    }
    if (en !== null) {
      add(kind, `${what} на английском`, textProblem(en, max, false));
    }
  };
  const links = (kind: BlockKind, what: string, list: LandingLink[] | null | undefined, max: number) => {
    if (list && list.length > max) {
      add(kind, what, `не больше ${max}`);
    }
    (list ?? []).forEach((link, i) => add(kind, `${what} ${i + 1}`, linkProblem(link, limits)));
  };
  const items = (kind: ItemKind, list: LandingItem[] | null | undefined) => {
    (list ?? []).forEach((item, i) => {
      const problem = itemProblem(kind, item, limits);
      if (problem) {
        out.push(`${BLOCK_NAMES[kind]}, пункт ${i + 1}, ${problem}`);
      }
    });
  };
  for (const block of blocks) {
    switch (block.kind) {
      case 'hero':
        field('hero', 'заголовок', block.title, limits.title, true);
        field('hero', 'текст', block.lead, limits.text);
        field('hero', 'строка под кнопками', block.note, limits.note);
        links('hero', 'кнопка', block.buttons, limits.hero_buttons);
        if (block.art === 'image' && !block.image?.tag) {
          out.push('Первый экран: загрузите картинку или выберите другой вариант');
        }
        break;
      case 'features':
      case 'steps':
      case 'faq':
        field(block.kind, 'заголовок', block.title, limits.title, true);
        field(block.kind, 'пункт меню', block.menu, limits.menu);
        items(block.kind, block.items);
        break;
      case 'plans':
        field('plans', 'заголовок', block.title, limits.title, true);
        field('plans', 'пункт меню', block.menu, limits.menu);
        field('plans', 'текст', block.text, limits.plans_text);
        field('plans', 'подпись к выделенному сроку', block.featured_label, limits.label);
        break;
      case 'servers':
        field('servers', 'заголовок про серверы', block.servers_title, limits.title, true);
        field('servers', 'строка про серверы', block.servers_note, limits.text);
        field('servers', 'заголовок про приложения', block.apps_title, limits.title, true);
        field('servers', 'строка про приложения', block.apps_note, limits.text);
        field('servers', 'пункт меню', block.menu, limits.menu);
        if (block.apps && block.apps.length > limits.apps) {
          add('servers', 'приложения', `не больше ${limits.apps}`);
        }
        (block.apps ?? []).forEach((app) => {
          if (chars(app) > limits.app) {
            add('servers', `приложение «${app.slice(0, 20)}»`, `не длиннее ${limits.app} символов`);
          }
        });
        break;
      case 'cta':
        field('cta', 'заголовок', block.title, limits.title, true);
        field('cta', 'текст', block.text, limits.text);
        links('cta', 'кнопка', block.buttons, limits.cta_buttons);
        break;
      case 'footer': {
        field('footer', 'строка с годом', block.text, limits.footer_text);
        const { ru, en } = phraseOf(block.text);
        add('footer', 'строка с годом', ru ? footerProblem(ru) : null);
        add('footer', 'строка с годом на английском', en ? footerProblem(en) : null);
        links('footer', 'ссылка', block.links, limits.footer_links);
        break;
      }
    }
  }
  return out;
}

function placeName(place: CssPlace): string {
  return place === 'page' ? 'Общий CSS' : `${BLOCK_NAMES[place]}, CSS блока`;
}

type Tr = <T>(run: () => T) => T;

type Kit = { lang: Lang; tr: Tr };

function summary(block: ShownBlock, ctx: LandingContext, tr: Tr, places: boolean, offers: Offer[]): string {
  if (!isOn(block)) {
    return 'Скрыт';
  }
  switch (block.kind) {
    case 'hero':
      return tr(() => text(block.title, t(HERO_TITLE)) || t(HERO_TITLE));
    case 'features':
      return tr(() => text(block.title, t(DEFAULT_TEXT.featuresTitle)) || t(DEFAULT_TEXT.featuresTitle));
    case 'steps': {
      const n = (block.items ?? defaultItems('steps')).length;
      return n ? count(n, 'шаг', 'шага', 'шагов') : 'Без шагов';
    }
    case 'plans':
      if (isRow(block.layout)) {
        const n = rowOffers(offers, block.order, block.hidden).length;
        if (n) {
          return `Одним рядом: ${count(n, 'тариф', 'тарифа', 'тарифов')}`;
        }
        return offers.length ? 'Одним рядом: все тарифы скрыты' : 'Одним рядом';
      }
      return 'Тарифы из каталога';
    case 'servers': {
      const n = (block.apps ?? DEFAULT_APPS).length;
      return n ? count(n, 'приложение', 'приложения', 'приложений') : places ? 'Только серверы' : 'Пусто: локации скрыты, приложений нет';
    }
    case 'faq': {
      const n = (block.items ?? defaultItems('faq')).length;
      return n ? count(n, 'вопрос', 'вопроса', 'вопросов') : 'Без вопросов';
    }
    case 'cta':
      return tr(() => text(block.title, ctaTitle(ctx.trial, ctx.from)) || ctaTitle(ctx.trial, ctx.from));
    case 'footer':
      return 'Ссылки и документы';
  }
}

function useViewportHeight(): number {
  const [height, setHeight] = useState(() => window.innerHeight);
  useEffect(() => {
    const onResize = () => setHeight(window.innerHeight);
    window.addEventListener('resize', onResize);
    return () => window.removeEventListener('resize', onResize);
  }, []);
  return height;
}

type FrameProps = {
  blocks: Block[];
  css: string;
  device: Device;
  theme: PreviewTheme;
  lang: Lang;
  focus: Focus | null;
  height: number;
  onPick: (kind: BlockKind) => void;
};

function PreviewFrame({ blocks, css, device, theme, lang, focus, height, onPick }: FrameProps) {
  const [box, setBox] = useState<HTMLDivElement | null>(null);
  const { width } = useSize(box);
  const virtual = device === 'desktop' ? 1280 : 390;
  const scale = width > 0 ? Math.min(1, width / virtual) : 0;
  const { frame, ready, attempt, problem, retry, send } = usePreviewFrame(PREVIEW_PATH, PREVIEW_MESSAGES.ready, scale > 0, (data) => {
    if (data.type === PREVIEW_MESSAGES.pick && typeof data.kind === 'string' && KIND_SET.has(data.kind)) {
      onPick(data.kind as BlockKind);
    }
  });
  const sent = useRef(0);

  useEffect(() => {
    if (!ready) {
      return;
    }
    const timer = window.setTimeout(() => {
      const jump = focus && focus.n !== sent.current ? focus.kind : null;
      if (focus) {
        sent.current = focus.n;
      }
      const message: PreviewDraft = { type: PREVIEW_MESSAGES.draft, blocks, theme, lang, css, focus: jump };
      send(message);
    }, 120);
    return () => window.clearTimeout(timer);
  }, [ready, send, blocks, css, theme, lang, focus]);

  return (
    <div ref={setBox} className={`lde-frame ${device}`} style={{ height }}>
      {scale > 0 ? (
        <div className="lde-frame-in" style={{ width: Math.floor(virtual * scale), height }}>
          <iframe
            key={attempt}
            ref={frame}
            src={PREVIEW_PATH}
            title="Превью лендинга"
            style={{ width: virtual, height: Math.ceil(height / scale), transform: `scale(${scale})` }}
          />
        </div>
      ) : null}
      <PreviewFail problem={problem} onRetry={retry} />
    </div>
  );
}

function LangSegs({ lang, onLang }: { lang: Lang; onLang: (lang: Lang) => void }) {
  return (
    <span className="segs" role="group" aria-label="Язык текстов">
      {(['ru', 'en'] as Lang[]).map((value) => (
        <button key={value} type="button" aria-pressed={lang === value} onClick={() => onLang(value)}>
          {value.toUpperCase()}
        </button>
      ))}
    </span>
  );
}

type ToolsProps = {
  device: Device;
  theme: PreviewTheme;
  lang: Lang;
  english: boolean;
  source: PreviewSource | null;
  onDevice: (device: Device) => void;
  onTheme: (theme: PreviewTheme) => void;
  onLang: (lang: Lang) => void;
  onSource: (source: PreviewSource) => void;
};

function PreviewTools({ device, theme, lang, english, source, onDevice, onTheme, onLang, onSource }: ToolsProps) {
  return (
    <div className="lde-pv-tools">
      <div className="lde-pv-end">
        {source ? (
          <div role="group" aria-label="Что показать в превью" className="segs">
            <button type="button" aria-pressed={source === 'landing'} onClick={() => onSource('landing')}>
              Лендинг
            </button>
            <button type="button" aria-pressed={source === 'own'} onClick={() => onSource('own')}>
              Свой сайт
            </button>
          </div>
        ) : null}
        <div role="group" aria-label="Превью на устройстве" className="segs">
          <button type="button" aria-pressed={device === 'desktop'} onClick={() => onDevice('desktop')}>
            Компьютер
          </button>
          <button type="button" aria-pressed={device === 'phone'} onClick={() => onDevice('phone')}>
            Телефон
          </button>
        </div>
      </div>
      {source === 'own' ? null : (
        <div className="lde-pv-end">
          <div role="group" aria-label="Тема превью" className="segs">
            <button type="button" aria-pressed={theme === 'light'} onClick={() => onTheme('light')}>
              Светлая
            </button>
            <button type="button" aria-pressed={theme === 'dark'} onClick={() => onTheme('dark')}>
              Тёмная
            </button>
          </div>
          {english ? <LangSegs lang={lang} onLang={onLang} /> : null}
        </div>
      )}
    </div>
  );
}

function AppsField({ apps, limits, onChange }: { apps: string[] | null | undefined; limits: Limits; onChange: (next: string[] | null) => void }) {
  const list = apps ?? DEFAULT_APPS;
  const [raw, setRaw] = useState(list.join('\n'));
  const joined = list.join('\n');
  useEffect(() => {
    setRaw((current) => {
      const parsed = current
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean)
        .join('\n');
      return parsed === joined ? current : joined;
    });
  }, [joined]);
  const parse = (value: string) =>
    value
      .split('\n')
      .map((line) => line.trim())
      .filter(Boolean);
  const parsed = parse(raw);
  const long = parsed.find((app) => chars(app) > limits.app);
  const problem = parsed.length > limits.apps ? `Не больше ${limits.apps}, сейчас ${parsed.length}` : long ? `«${long.slice(0, 24)}» длиннее ${limits.app} символов` : null;
  return (
    <div className="lde-field">
      <label htmlFor="lde-apps" className="lde-label">
        Приложения
      </label>
      <textarea
        id="lde-apps"
        className="field"
        rows={6}
        value={raw}
        aria-invalid={problem ? true : undefined}
        aria-describedby="lde-apps-n"
        onChange={(e) => {
          setRaw(e.target.value);
          const next = parse(e.target.value);
          const same = next.length === DEFAULT_APPS.length && next.every((app, i) => app === DEFAULT_APPS[i]);
          onChange(same ? null : next);
        }}
      />
      {problem ? (
        <span id="lde-apps-n" className="err">
          {problem}
        </span>
      ) : (
        <span id="lde-apps-n" className="cap">
          По одному в строке. Пустой список — колонки «Приложения» не будет
        </span>
      )}
    </div>
  );
}

type BodyProps<K extends BlockKind> = {
  block: BlockOf<K>;
  change: (next: BlockOf<K>) => void;
  ctx: LandingContext;
  sections: Set<SectionKind>;
  limits: Limits;
  rules: ImageRules;
  kit: Kit;
  places: boolean;
  terms: Term[];
  offers: Offer[];
};

function ownIn(value: Words, lang: Lang): string | null {
  return phraseOf(value)[lang];
}

function MenuField({ kind, value, limits, kit, onChange }: { kind: MenuKind; value: Words; limits: Limits; kit: Kit; onChange: (next: Words) => void }) {
  const standard = DEFAULT_MENU[kind] ? kit.tr(() => t(DEFAULT_MENU[kind])) : null;
  return <WordsField label="Пункт в меню сайта" value={value} lang={kit.lang} standard={standard} max={limits.menu} hint="Пусто — блока нет в верхнем меню" onChange={onChange} />;
}

function HeroFields({ block, change, ctx, sections, limits, rules, kit }: BodyProps<'hero'>) {
  const art: Art = block.art ?? 'default';
  const arts: Array<[Art, string]> = [
    ['default', 'Стандартная'],
    ['image', 'Своя'],
    ['none', 'Без картинки'],
  ];
  const noteHint =
    ownIn(block.note, kit.lang) === null
      ? ctx.trial
        ? 'Пока не меняли, срок берётся из пробного периода'
        : 'Пробный период выключен, строки сейчас нет'
      : 'Пустое поле — строки не будет';
  return (
    <>
      <WordsField
        label="Заголовок"
        value={block.title}
        lang={kit.lang}
        standard={kit.tr(() => t(HERO_TITLE))}
        max={limits.title}
        required
        onChange={(title) => change({ ...block, title })}
      />
      <WordsField
        label="Текст"
        value={block.lead}
        lang={kit.lang}
        standard={kit.tr(() => heroLead(false))}
        max={limits.text}
        multiline
        rows={4}
        onChange={(lead) => change({ ...block, lead })}
      />
      <div className="lde-field">
        <span className="lde-label">Кнопки</span>
        <LinksEditor
          links={block.buttons ?? HERO_BUTTONS}
          max={limits.hero_buttons}
          addLabel="Добавить кнопку"
          what="Кнопка"
          ctx={ctx}
          sections={sections}
          limits={limits}
          lang={kit.lang}
          onChange={(next) => change({ ...block, buttons: sameLinks(next, HERO_BUTTONS) ? null : next })}
        />
        <span className="cap">Первая кнопка главная, вторая — обычная</span>
      </div>
      <WordsField
        label="Строка под кнопками"
        value={block.note}
        lang={kit.lang}
        standard={kit.tr(() => heroNote(ctx.trial))}
        max={limits.note}
        hint={noteHint}
        onChange={(note) => change({ ...block, note })}
      />
      <div className="lde-field">
        <span className="lde-label">Картинка справа</span>
        <div role="group" aria-label="Картинка на первом экране" className="segs lde-segs">
          {arts.map(([key, name]) => (
            <button key={key} type="button" aria-pressed={art === key} onClick={() => change({ ...block, art: key === 'default' ? null : key })}>
              {name}
            </button>
          ))}
        </div>
        {art === 'image' ? (
          <ImageField
            image={block.image}
            rules={rules}
            what="первый экран"
            hint={`PNG, JPEG, WebP до ${weight(rules.max_bytes)} или SVG до 256 КБ. На телефоне картинка встаёт под кнопки`}
            onChange={(image) => change({ ...block, image })}
          />
        ) : (
          <span className="cap">{art === 'default' ? 'Окно кабинета и телефон с мини-приложением. На телефоне не показывается' : 'Текст займёт всю ширину'}</span>
        )}
      </div>
    </>
  );
}

function ItemsFields({ block, change, ctx, sections, limits, rules, kit }: BodyProps<'features' | 'steps' | 'faq'>) {
  const fallback = block.kind === 'features' ? DEFAULT_TEXT.featuresTitle : block.kind === 'steps' ? DEFAULT_TEXT.stepsTitle : DEFAULT_TEXT.faqTitle;
  return (
    <>
      <WordsField label="Заголовок" value={block.title} lang={kit.lang} standard={kit.tr(() => t(fallback))} max={limits.title} required onChange={(title) => change({ ...block, title })} />
      <MenuField kind={block.kind} value={block.menu} limits={limits} kit={kit} onChange={(menu) => change({ ...block, menu })} />
      <div className="lde-field">
        <span className="lde-label">{block.kind === 'faq' ? 'Вопросы' : block.kind === 'steps' ? 'Шаги' : 'Пункты'}</span>
        <ItemsEditor kind={block.kind} items={block.items} ctx={ctx} sections={sections} limits={limits} rules={rules} lang={kit.lang} onChange={(items) => change({ ...block, items })} />
      </div>
    </>
  );
}

function termKey(term: Term): string {
  return 'months' in term ? `m${term.months}` : `d${term.days}`;
}

function footerCheck(value: string): string | null {
  const problem = footerProblem(value);
  return problem && `${problem.charAt(0).toUpperCase()}${problem.slice(1)}`;
}

function termsOf(offer: Offer): string {
  return offer.periods.map((p) => termLabel(termOf(p))).join(', ');
}

function TariffsOrder({ block, change, offers }: { block: BlockOf<'plans'>; change: (next: BlockOf<'plans'>) => void; offers: Offer[] }) {
  const all = rowOffers(offers, block.order, null);
  const hidden = new Set(block.hidden ?? []);
  const move = (index: number, delta: number) => change({ ...block, order: movedOrder(offers, block.order, index, delta) });
  const flip = (id: number) => change({ ...block, hidden: flippedHidden(block.hidden, id) });
  if (!all.length) {
    return <span className="cap">В каталоге пока нет тарифов на продаже</span>;
  }
  return (
    <div className="lde-tariffs">
      {all.map((offer, index) => {
        const on = !hidden.has(offer.tariff.id);
        const name = offer.tariff.name;
        return (
          <div key={offer.tariff.id} className={on ? 'lde-tariff' : 'lde-tariff off'}>
            <span className="lde-tariff-text">
              <span className="lde-tariff-name">{name}</span>
              <span className="cap">{on ? `${offer.category.name} · ${termsOf(offer)}` : 'Скрыт на сайте'}</span>
            </span>
            <span className="lde-item-tools">
              <button type="button" className="lde-icon hov" aria-label={`${name}: выше`} disabled={index === 0} onClick={() => move(index, -1)}>
                <Icon name="arrow-up" size={16} />
              </button>
              <button type="button" className="lde-icon hov" aria-label={`${name}: ниже`} disabled={index === all.length - 1} onClick={() => move(index, 1)}>
                <Icon name="arrow-down" size={16} />
              </button>
            </span>
            <Switch on={on} onToggle={() => flip(offer.tariff.id)} label={`Показывать тариф «${name}» на сайте`} />
          </div>
        );
      })}
    </div>
  );
}

function FlagsField({ on, places, text, onChange }: { on: boolean; places: boolean; text: string; onChange: (flags: boolean | undefined) => void }) {
  return (
    <div className="lde-field">
      <label className="lde-toggle">
        <Switch on={on} onToggle={() => onChange(on ? undefined : true)} label="Флаги стран" />
        <span>Флаги стран</span>
      </label>
      <span className="cap">{on && !places ? 'Локации скрыты в настройках «Кабинет и мини-приложение», поэтому флагов на сайте нет' : text}</span>
    </div>
  );
}

function PlansFields({ block, change, limits, kit, terms, offers, places }: BodyProps<'plans'>) {
  const id = useId();
  const layout: PlansLayout = isRow(block.layout) ? 'row' : 'tabs';
  const layouts: Array<[PlansLayout, string]> = [
    ['tabs', 'Вкладками по категориям'],
    ['row', 'Все одним рядом'],
  ];
  const featured = block.featured ?? null;
  const missing = featured !== null && !terms.some((term) => sameTerm(term, featured));
  const options = featured && missing ? [...terms, featured] : terms;
  const pick = (key: string) => {
    const next = options.find((term) => termKey(term) === key) ?? null;
    change(next ? { ...block, featured: next } : { ...block, featured: null, featured_label: undefined });
  };
  return (
    <>
      <WordsField label="Заголовок" value={block.title} lang={kit.lang} standard={kit.tr(() => t(DEFAULT_TEXT.plansTitle))} max={limits.title} required onChange={(title) => change({ ...block, title })} />
      <MenuField kind="plans" value={block.menu} limits={limits} kit={kit} onChange={(menu) => change({ ...block, menu })} />
      <WordsField
        label="Текст под заголовком"
        value={block.text}
        lang={kit.lang}
        standard={null}
        max={limits.plans_text}
        multiline
        hint="Необязательно. Тарифы, цены и сроки берутся из раздела «Тарифы»"
        onChange={(next) => change({ ...block, text: next })}
      />
      <div className="lde-field">
        <span className="lde-label">Как показывать тарифы</span>
        <div role="group" aria-label="Как показывать тарифы" className="segs lde-segs">
          {layouts.map(([key, name]) => (
            <button key={key} type="button" aria-pressed={layout === key} onClick={() => change({ ...block, layout: key === 'tabs' ? null : key })}>
              {name}
            </button>
          ))}
        </div>
        <span className="cap">
          {layout === 'row'
            ? 'Каждый срок каждого тарифа — своя карточка, без вкладок. Карточки идут в порядке списка ниже'
            : 'Вкладки с категориями и тарифами, под ними сроки выбранного тарифа'}
        </span>
      </div>
      {layout === 'row' ? (
        <div className="lde-field">
          <span className="lde-label">Тарифы на сайте</span>
          <TariffsOrder block={block} change={change} offers={offers} />
          <span className="cap">Новый тариф из каталога встаёт в конец списка и сразу виден на сайте</span>
        </div>
      ) : null}
      <FlagsField on={block.flags === true} places={places} text="Перед странами в строке про устройства, трафик и серверы" onChange={(flags) => change({ ...block, flags })} />
      <div className="lde-field">
        <label htmlFor={id} className="lde-label">
          Выделенный срок
        </label>
        <select id={id} className="field" value={featured ? termKey(featured) : ''} aria-describedby={`${id}-n`} onChange={(e) => pick(e.target.value)}>
          <option value="">Не выделять</option>
          {options.map((term) => (
            <option key={termKey(term)} value={termKey(term)}>
              {missing && sameTerm(term, featured) ? `${termLabel(term)} — нет в тарифах` : termLabel(term)}
            </option>
          ))}
        </select>
        <span id={`${id}-n`} className="cap">
          Кнопка этого срока залита цветом. Он выбран заранее на телефоне, а в кабинете и мини-приложении — у клиента без своего тарифа. Если в тарифе нет такого срока, ничего не выделено и выбран первый срок
          {layout === 'row' ? '. Когда все тарифы одним рядом, выделена первая по списку карточка с этим сроком' : ''}
        </span>
      </div>
      {featured ? (
        <WordsField
          label="Подпись к выделенному сроку"
          value={block.featured_label}
          lang={kit.lang}
          standard={null}
          max={limits.label}
          hint="Необязательно. Пусто — срок выделен без подписи"
          onChange={(featured_label) => change({ ...block, featured_label })}
        />
      ) : null}
    </>
  );
}

function ServersFields({ block, change, limits, kit, places }: BodyProps<'servers'>) {
  return (
    <>
      {places ? null : (
        <div className="lde-field">
          <span className="cap">
            Локации скрыты в настройках{' '}
            <Link className="link" to="/admin/settings/client">
              «Кабинет и мини-приложение»
            </Link>
            : заголовок и строка про серверы на сайте не показываются, в блоке остаются только приложения.
          </span>
        </div>
      )}
      <WordsField
        label="Заголовок про серверы"
        value={block.servers_title}
        lang={kit.lang}
        standard={kit.tr(() => t(DEFAULT_TEXT.serversTitle))}
        max={limits.title}
        required
        onChange={(servers_title) => change({ ...block, servers_title })}
      />
      <WordsField
        label="Строка про серверы"
        value={block.servers_note}
        lang={kit.lang}
        standard={kit.tr(() => serversNote(false))}
        max={limits.text}
        hint="Страны берутся из сквадов тарифов. Пустое поле — без этой строки"
        onChange={(servers_note) => change({ ...block, servers_note })}
      />
      <FlagsField on={block.flags === true} places={places} text="Перед названиями стран в списке серверов" onChange={(flags) => change({ ...block, flags })} />
      <WordsField
        label="Заголовок про приложения"
        value={block.apps_title}
        lang={kit.lang}
        standard={kit.tr(() => t(DEFAULT_TEXT.appsTitle))}
        max={limits.title}
        required
        onChange={(apps_title) => change({ ...block, apps_title })}
      />
      <AppsField apps={block.apps} limits={limits} onChange={(apps) => change({ ...block, apps })} />
      <WordsField
        label="Строка про приложения"
        value={block.apps_note}
        lang={kit.lang}
        standard={kit.tr(() => appsNote(false))}
        max={limits.text}
        onChange={(apps_note) => change({ ...block, apps_note })}
      />
      <MenuField kind="servers" value={block.menu} limits={limits} kit={kit} onChange={(menu) => change({ ...block, menu })} />
    </>
  );
}

function CtaFields({ block, change, ctx, sections, limits, kit }: BodyProps<'cta'>) {
  const dynamic = ownIn(block.title, kit.lang) === null;
  return (
    <>
      <WordsField
        label="Заголовок"
        value={block.title}
        lang={kit.lang}
        standard={kit.tr(() => ctaTitle(ctx.trial, ctx.from))}
        max={limits.title}
        required
        hint={dynamic ? 'Пока не меняли, текст зависит от пробного периода и цен' : undefined}
        onChange={(title) => change({ ...block, title })}
      />
      <WordsField
        label="Текст"
        value={block.text}
        lang={kit.lang}
        standard={kit.tr(() => ctaText(ctx.trial))}
        max={limits.text}
        multiline
        onChange={(next) => change({ ...block, text: next })}
      />
      <div className="lde-field">
        <span className="lde-label">Кнопки</span>
        <LinksEditor
          links={block.buttons ?? CTA_BUTTONS}
          max={limits.cta_buttons}
          addLabel="Добавить кнопку"
          what="Кнопка"
          ctx={ctx}
          sections={sections}
          limits={limits}
          lang={kit.lang}
          onChange={(next) => change({ ...block, buttons: sameLinks(next, CTA_BUTTONS) ? null : next })}
        />
      </div>
    </>
  );
}

function FooterFields({ block, change, ctx, sections, limits, kit }: BodyProps<'footer'>) {
  const fallback = `© {year} ${ctx.brand.toUpperCase()}`;
  return (
    <>
      <WordsField
        label="Строка с названием"
        value={block.text}
        lang={kit.lang}
        standard={fallback}
        neutral
        max={limits.footer_text}
        hint={'{year} — текущий год. Можно <b>жирный</b>, <i>курсив</i> и <a href="https://…">ссылку</a>'}
        check={footerCheck}
        onChange={(next) => change({ ...block, text: next })}
      />
      <div className="lde-field">
        <span className="lde-label">Ссылки</span>
        <LinksEditor
          links={block.links ?? FOOTER_LINKS}
          max={limits.footer_links}
          addLabel="Добавить ссылку"
          what="Ссылка"
          ctx={ctx}
          sections={sections}
          limits={limits}
          lang={kit.lang}
          onChange={(next) => change({ ...block, links: sameLinks(next, FOOTER_LINKS) ? null : next })}
        />
        <span className="cap">Документы из раздела «Документы» добавляются в подвал сами</span>
      </div>
    </>
  );
}

function BlockFields(props: BodyProps<BlockKind>) {
  const { block } = props;
  switch (block.kind) {
    case 'hero':
      return <HeroFields {...(props as BodyProps<'hero'>)} />;
    case 'features':
    case 'steps':
    case 'faq':
      return <ItemsFields {...(props as BodyProps<'features' | 'steps' | 'faq'>)} />;
    case 'plans':
      return <PlansFields {...(props as BodyProps<'plans'>)} />;
    case 'servers':
      return <ServersFields {...(props as BodyProps<'servers'>)} />;
    case 'cta':
      return <CtaFields {...(props as BodyProps<'cta'>)} />;
    case 'footer':
      return <FooterFields {...(props as BodyProps<'footer'>)} />;
  }
}

type Drop = { kind: BlockKind; after: boolean };

export function SettingsLanding() {
  const site = useSite();
  const places = site?.client_access?.locations !== false;
  const phone = usePhone();
  const viewport = useViewportHeight();
  const [saved, setSaved] = useState<Block[] | null>(null);
  const [draft, setDraft] = useState<Block[] | null>(null);
  const [cssSaved, setCssSaved] = useState<CssTexts<CssPlace>>({});
  const [cssDraft, setCssDraft] = useState<CssTexts<CssPlace>>({});
  const css = useCssCheck(CSS_PATH, CSS_PLACES, cssDraft);
  const resetCss = css.reset;
  const [limits, setLimits] = useState<Limits>(LIMITS);
  const [rules, setRules] = useState<ImageRules>(IMAGE_RULES);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [catalog, setCatalog] = useState<PublicCatalog | null>(null);
  const [open, setOpen] = useState<Row | null>(null);
  const [focus, setFocus] = useState<Focus | null>(null);
  const [device, setDevice] = useState<Device>(() => (phone ? 'phone' : 'desktop'));
  const [theme, setTheme] = useState<PreviewTheme>('light');
  const [lang, setLang] = useState<Lang>('ru');
  const [english, setEnglish] = useState(false);
  const [dictionary, setDictionary] = useState(false);
  const [sheet, setSheet] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState('');
  const [asking, setAsking] = useState(false);
  const [drag, setDrag] = useState<BlockKind | null>(null);
  const [drop, setDrop] = useState<Drop | null>(null);
  const [wrap, setWrap] = useState<HTMLDivElement | null>(null);
  const [sheetBody, setSheetBody] = useState<HTMLDivElement | null>(null);
  const [module, setModule] = useState<ModuleView | null>(null);
  const [enabling, setEnabling] = useState(false);
  const [enableError, setEnableError] = useState<string | null>(null);
  const [indexing, setIndexing] = useState<boolean | null>(null);
  const [indexBusy, setIndexBusy] = useState(false);
  const [indexError, setIndexError] = useState<string | null>(null);
  const { width } = useSize(wrap);
  const sheetSize = useSize(sheetBody);
  const wide = !phone && width >= 860;

  const apply = useCallback((view: AdminLanding) => {
    const blocks = normalizeBlocks(view.blocks);
    const texts = readTexts(CSS_PLACES, view.css);
    setSaved(blocks);
    setDraft(blocks);
    setCssSaved(texts);
    setCssDraft(texts);
    resetCss(texts, readTexts(CSS_PLACES, view.styles));
    setLimits({ ...LIMITS, ...(view.limits ?? {}) });
    setRules(view.image ?? IMAGE_RULES);
    setEnglish(view.english === true);
  }, [resetCss]);

  useEffect(() => {
    if (!english) {
      return;
    }
    let alive = true;
    loadEnglish()
      .then(() => alive && setDictionary(true))
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [english]);

  const bilingual = english && dictionary;
  const shownLang: Lang = bilingual ? lang : 'ru';
  const tr = useCallback(<T,>(run: () => T): T => inLang(shownLang, run), [shownLang]);
  const kit = useMemo<Kit>(() => ({ lang: shownLang, tr }), [shownLang, tr]);

  useEffect(() => {
    api<AdminLanding>('/api/admin/settings/landing')
      .then(apply)
      .catch((err: unknown) => setLoadError(err instanceof ApiError ? err.message : 'Настройки лендинга не загрузились'));
    api<PublicCatalog>('/api/public/catalog')
      .then(setCatalog)
      .catch(() => setCatalog(null));
    api<ModulesData>('/api/admin/modules')
      .then((list) => setModule(list.modules.find((m) => m.info.id === 'landing') ?? null))
      .catch(() => setModule(null));
    api<SiteSearch>('/api/admin/settings/site')
      .then((view) => setIndexing(view.indexing))
      .catch(() => setIndexing(null));
  }, [apply]);

  const toggleIndexing = async () => {
    if (indexing === null) {
      return;
    }
    const next = !indexing;
    setIndexBusy(true);
    setIndexError(null);
    try {
      const view = await api<SiteSearch>('/api/admin/settings/site', { method: 'PUT', body: { indexing: next } });
      setIndexing(view.indexing);
    } catch (err) {
      setIndexError(err instanceof ApiError ? err.message : next ? 'Показ в поиске не включился' : 'Показ в поиске не выключился');
    } finally {
      setIndexBusy(false);
    }
  };

  const setLanding = async (enabled: boolean): Promise<boolean> => {
    if (!module) {
      return false;
    }
    if (module.active === enabled) {
      return true;
    }
    setEnabling(true);
    setEnableError(null);
    try {
      setModule(await api<ModuleView>('/api/admin/modules/landing', { method: 'PATCH', body: { enabled } }));
      return true;
    } catch (err) {
      setEnableError(err instanceof ApiError ? err.message : enabled ? 'Лендинг не включился' : 'Лендинг не выключился');
      return false;
    } finally {
      setEnabling(false);
    }
  };

  const ownSite = useOwnSite();
  const [wanted, setWanted] = useState<MainPage | null>(null);
  const page = mainPage(module?.active ?? true, ownSite.view);
  const siteVersion = ownSite.view?.archive?.version ?? null;
  const [picked, setPicked] = useState<PreviewSource | null>(null);
  const seenVersion = useRef<string | null | undefined>(undefined);
  useEffect(() => {
    if (!ownSite.view) {
      return;
    }
    const before = seenVersion.current;
    seenVersion.current = siteVersion;
    if (before !== undefined && siteVersion && siteVersion !== before) {
      setPicked('own');
    }
  }, [ownSite.view, siteVersion]);
  const source = previewSource(page, picked, siteVersion !== null);
  const template = ownSite.view?.archive?.template === true;
  const siteFields = useSiteFields(siteVersion, template);
  const editing = source === 'own' && template;
  const siteBlocks = siteFields.view?.blocks ?? null;
  const [siteOpen, setSiteOpen] = useState<string | null>(null);
  const [siteFocus, setSiteFocus] = useState<SiteFocus | null>(null);
  const sitePage = siteBlocks?.find((block) => block.key === siteOpen)?.page ?? 'index.html';
  useEffect(() => {
    setSiteFocus(null);
    setSiteOpen(siteBlocks?.find((block) => block.key === 'hero')?.key ?? siteBlocks?.[0]?.key ?? null);
  }, [siteFields.view?.version]);
  const focusField = (field: SiteField) => setSiteFocus((now) => (now?.field?.id === field.id ? now : { field, n: (now?.n ?? 0) + 1 }));
  const openBlock = (key: string | null) => {
    setSiteOpen(key);
    const block = siteBlocks?.find((item) => item.key === key);
    const first = block?.fields[0];
    if (first && !block.tariffs.length) {
      focusField(first);
    } else if (block) {
      setSiteFocus((now) => ({ block: block.key, n: (now?.n ?? 0) + 1 }));
    }
  };
  const pickField = (id: string) => {
    if (id === 'look' || id.startsWith('block:')) {
      const key = id === 'look' ? LOOK_KEY : id.slice(6);
      if (key === LOOK_KEY || siteBlocks?.some((item) => item.key === key)) {
        setSheet(false);
        setSiteOpen(key);
      }
      return;
    }
    const field = allFields(siteBlocks ?? []).find((item) => item.id === id);
    const block = siteBlocks?.find((item) => item.fields.some((one) => one.id === id));
    if (!field || !block) {
      return;
    }
    setSheet(false);
    setSiteOpen(block.key);
    window.setTimeout(() => {
      const node = document.getElementById(fieldInputId(id));
      node?.focus({ preventScroll: true });
      node?.scrollIntoView({ block: 'center', behavior: 'smooth' });
    }, 30);
  };
  const showOwn = async (view: OwnSiteView) => {
    setWanted(null);
    if (view.enabled || (await ownSite.turn(true))) {
      await setLanding(false);
    }
  };
  const pickPage = async (next: MainPage) => {
    setPicked(null);
    ownSite.setError(null);
    setEnableError(null);
    const view = ownSite.view;
    if (next === 'own') {
      if (view?.archive) {
        await showOwn(view);
      } else {
        setWanted('own');
      }
      return;
    }
    setWanted(null);
    if (next === 'landing') {
      if ((await setLanding(true)) && view?.enabled) {
        await ownSite.turn(false);
      }
      return;
    }
    if (!view?.enabled || (await ownSite.turn(false))) {
      await setLanding(false);
    }
  };

  const clientTheme = site?.appearance.client_theme;
  useEffect(() => {
    if (clientTheme === 'dark' || clientTheme === 'light') {
      setTheme(clientTheme);
    }
  }, [clientTheme]);

  const ctx = useMemo(
    () =>
      landingContext({
        phone: false,
        currency: catalog?.currency ?? site?.currency ?? 'USD',
        trial: site?.trial?.enabled ? site.trial.days : 0,
        bot: site?.bot_username ? botLink(site.bot_username) : null,
        support: site?.support_url ?? null,
        brand: site?.brand_name ?? 'STEALTHNET',
        offer: catalog?.tariffs[0] ?? null,
        offers: catalog?.tariffs ?? [],
      }),
    [catalog, site],
  );
  const terms = useMemo(() => {
    const out: Term[] = [];
    for (const offer of catalog?.tariffs ?? []) {
      for (const period of offer.periods) {
        const term = termOf(period);
        if (!out.some((seen) => sameTerm(seen, term))) {
          out.push(term);
        }
      }
    }
    return out;
  }, [catalog]);
  const sections = useMemo(() => visibleSections(draft ?? []), [draft]);
  const dirty = useMemo(
    () => (saved && draft ? JSON.stringify(canonical(draft)) !== JSON.stringify(canonical(saved)) || !sameCss(CSS_PLACES, cssDraft, cssSaved) : false),
    [saved, draft, cssDraft, cssSaved],
  );
  const problems = useMemo(
    () => (draft ? [...problemsOf(draft, limits), ...placeProblems(CSS_PLACES, cssDraft, css.problems, (place) => (place === 'page' ? limits.page_css : limits.block_css), placeName).map((entry) => entry.text)] : []),
    [draft, limits, cssDraft, css.problems],
  );
  const previewCss = useMemo(() => joinStyles(CSS_PLACES, css.styles), [css.styles]);

  const unsaved = dirty || siteFields.dirty;
  useEffect(() => {
    if (!unsaved) {
      return;
    }
    const onLeave = (event: BeforeUnloadEvent) => event.preventDefault();
    window.addEventListener('beforeunload', onLeave);
    return () => window.removeEventListener('beforeunload', onLeave);
  }, [unsaved]);

  useEffect(() => {
    if (!sheet && !asking) {
      return;
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        setSheet(false);
        setAsking(false);
      }
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, [sheet, asking]);

  useEffect(() => {
    if (wide) {
      setSheet(false);
    }
  }, [wide]);

  const touched = () => {
    setNote('');
    setError(null);
  };

  const replace = (next: Block) => {
    setDraft((current) => current?.map((block) => (block.kind === next.kind ? next : block)) ?? current);
    touched();
  };

  const sendCssImage = (file: File) => sendImage(file, rules);

  const changeCss = (place: CssPlace, text: string) => {
    setCssDraft((current) => ({ ...current, [place]: text }));
    touched();
  };

  const toggle = (kind: BlockKind) => {
    setDraft((current) => current?.map((block) => (block.kind === kind && !pinned(kind) ? ({ ...block, on: !isOn(block) } as Block) : block)) ?? current);
    touched();
  };

  const place = (kind: BlockKind, target: (rest: Block[]) => number) => {
    setDraft((current) => {
      if (!current) {
        return current;
      }
      const from = current.findIndex((block) => block.kind === kind);
      if (from < 0) {
        return current;
      }
      const rest = [...current];
      const [moved] = rest.splice(from, 1);
      if (!moved) {
        return current;
      }
      const at = Math.min(Math.max(target(rest), 1), rest.length - 1);
      rest.splice(at, 0, moved);
      return rest;
    });
    touched();
  };

  const shift = (kind: BlockKind, delta: number) => {
    const from = draft?.findIndex((block) => block.kind === kind) ?? -1;
    if (from < 0) {
      return;
    }
    place(kind, () => from + delta);
  };

  const expand = useCallback(
    (kind: BlockKind, fromPreview = false) => {
      if (fromPreview) {
        setOpen(kind);
        window.setTimeout(() => document.getElementById(`lde-${kind}`)?.scrollIntoView({ block: 'nearest', behavior: 'smooth' }), 30);
        return;
      }
      setOpen((current) => (current === kind ? null : kind));
      setFocus((current) => ({ kind, n: (current?.n ?? 0) + 1 }));
      setPicked('landing');
    },
    [],
  );

  const onPick = useCallback((kind: BlockKind) => expand(kind, true), [expand]);

  const expandCss = () => setOpen((current) => (current === 'css' ? null : 'css'));

  const save = async () => {
    if (!draft || !dirty || problems.length || busy) {
      return;
    }
    setBusy(true);
    setError(null);
    setNote('');
    try {
      const view = await api<AdminLanding>('/api/admin/settings/landing', { method: 'PUT', body: { blocks: sent(draft), css: cssOut(CSS_PLACES, cssDraft) } });
      apply(view);
      setNote('Сохранено, на сайте уже новая версия');
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Не получилось сохранить');
    } finally {
      setBusy(false);
    }
  };

  const cancel = () => {
    setDraft(saved);
    setCssDraft(cssSaved);
    touched();
  };

  const resetAll = () => {
    setDraft(defaultBlocks());
    setCssDraft({});
    setAsking(false);
    setOpen(null);
    touched();
  };

  const dragStart = (kind: BlockKind) => (event: DragEvent<HTMLSpanElement>) => {
    setDrag(kind);
    event.dataTransfer.effectAllowed = 'move';
    event.dataTransfer.setData('text/plain', kind);
    const row = event.currentTarget.closest('.lde-block');
    if (row instanceof HTMLElement) {
      event.dataTransfer.setDragImage(row, 24, 24);
    }
  };

  const dragOver = (kind: BlockKind) => (event: DragEvent<HTMLDivElement>) => {
    if (!drag || drag === kind) {
      return;
    }
    event.preventDefault();
    event.dataTransfer.dropEffect = 'move';
    const rect = event.currentTarget.getBoundingClientRect();
    const after = kind === 'hero' ? true : kind === 'footer' ? false : event.clientY > rect.top + Math.min(rect.height, 58) / 2;
    setDrop((current) => (current && current.kind === kind && current.after === after ? current : { kind, after }));
  };

  const dropOn = (kind: BlockKind) => (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    const moving = drag;
    const target = drop;
    setDrag(null);
    setDrop(null);
    if (!moving || !target || moving === kind) {
      return;
    }
    place(moving, (rest) => {
      const index = rest.findIndex((block) => block.kind === target.kind);
      return target.after ? index + 1 : index;
    });
  };

  const dragEnd = () => {
    setDrag(null);
    setDrop(null);
  };

  const previewHeight = Math.max(420, Math.min(980, viewport - 260));

  const form = editing
    ? { dirty: siteFields.dirty, busy: siteFields.busy, error: siteFields.error, note: siteFields.note, problems: siteFields.problems, save: siteFields.save, cancel: siteFields.cancel }
    : { dirty, busy, error, note, problems, save, cancel };

  let status: ReactNode;
  if (form.error) {
    status = (
      <span role="status" className="bad">
        {form.error}
      </span>
    );
  } else if (form.problems.length) {
    status = (
      <span role="status" className="bad">
        {form.problems[0]}
        {form.problems.length > 1 ? ` и ещё ${count(form.problems.length - 1, 'ошибка', 'ошибки', 'ошибок')}` : ''}
      </span>
    );
  } else {
    status = <span role="status">{form.dirty ? 'Изменения появятся на сайте после сохранения' : form.note}</span>;
  }
  const quiet = !form.error && !form.problems.length && !form.dirty && !form.note;

  const head = (
    <div className="lde-head">
      <div className="head-stack">
        <h2 className="section-title">Лендинг</h2>
        <span className="muted">Страница сервиса на вашем домене. Тарифы и цены берутся из каталога</span>
      </div>
      <span className="lde-head-acts">
        {module && (ownSite.view || ownSite.loadError) ? (
          <MainPagePicker
            current={page}
            wanted={wanted}
            busy={enabling || ownSite.busy !== null}
            landingLocked={module.locked}
            ownOff={!ownSite.view}
            onPick={(next) => void pickPage(next)}
          />
        ) : null}
        <a href="/" target="_blank" rel="noopener noreferrer" className="lde-open">
          Открыть сайт
          <Icon name="external" size={16} />
        </a>
      </span>
    </div>
  );

  if (loadError) {
    return (
      <SettingsLayout>
        {head}
        <div className="card card-pad">
          <span className="bad" role="alert">
            {loadError}
          </span>
        </div>
      </SettingsLayout>
    );
  }

  if (!draft) {
    return (
      <SettingsLayout>
        {head}
        <div className="card lde-list" aria-busy="true" style={{ minHeight: 320 }} />
      </SettingsLayout>
    );
  }

  const list = (
    <div className="card lde-list">
      {draft.map((block, index) => {
        const kind = block.kind;
        const isOpen = open === kind;
        const on = isOn(block);
        const movable = !pinned(kind);
        const classes = ['lde-block'];
        if (isOpen) {
          classes.push('open');
        }
        if (!on) {
          classes.push('off');
        }
        if (drag === kind) {
          classes.push('dragging');
        }
        if (drop?.kind === kind) {
          classes.push(drop.after ? 'drop-after' : 'drop-before');
        }
        const name = BLOCK_NAMES[kind];
        const own = Boolean(cssDraft[kind]?.trim());
        const missing = shownLang === 'en' ? untranslatedIn(block, known) : 0;
        const [local] = localize([block], shownLang);
        return (
          <div key={kind} id={`lde-${kind}`} className={classes.join(' ')} onDragOver={dragOver(kind)} onDrop={dropOn(kind)}>
            <div className="lde-row">
              {movable && !phone ? (
                <span className="lde-grip" draggable onDragStart={dragStart(kind)} onDragEnd={dragEnd} title="Перетащите, чтобы поменять порядок" aria-hidden="true">
                  <Icon name="menu" size={18} />
                </span>
              ) : (
                <span className="lde-grip-space" aria-hidden="true" />
              )}
              <button type="button" className="lde-row-main" aria-expanded={isOpen} aria-controls={`lde-${kind}-body`} onClick={() => expand(kind)}>
                <span className="lde-row-text">
                  <span className="lde-row-name">{name}</span>
                  <span className="lde-row-sum">
                    {local ? summary(local, ctx, tr, places, catalog?.tariffs ?? []) : ''}
                    {own ? ' · свой CSS' : ''}
                    {missing ? ` · ${count(missing, 'поле', 'поля', 'полей')} без английского` : ''}
                  </span>
                </span>
                <Icon name="chevron-down" size={18} />
              </button>
              {movable ? (
                <Switch on={on} onToggle={() => toggle(kind)} label={`Показывать блок «${name}» на сайте`} />
              ) : (
                <span className="lde-pinned">{kind === 'hero' ? 'Всегда сверху' : 'Всегда внизу'}</span>
              )}
            </div>
            {isOpen ? (
              <div className="lde-body" id={`lde-${kind}-body`}>
                <BlockFields block={block} change={(next) => replace(next)} ctx={ctx} sections={sections} limits={limits} rules={rules} kit={kit} places={places} terms={terms} offers={catalog?.tariffs ?? []} />
                <CssEditor
                  label="CSS блока"
                  value={cssDraft[kind] ?? ''}
                  max={limits.block_css}
                  problem={css.problems[kind] ?? null}
                  imageRule={null}
                  rows={[4, 18]}
                  hint={`Действует только на блок «${name}»`}
                  placeholder={`${kind === 'hero' ? 'h1' : kind === 'footer' ? 'a' : 'h2'} {\n  color: #0f766e;\n}`}
                  snippets={SNIPPETS[kind]}
                  types={rules.types}
                  sendImage={sendCssImage}
                  onChange={(next) => changeCss(kind, next)}
                />
                <div className="lde-body-foot">
                  {movable ? (
                    <>
                      <button type="button" className="b36" disabled={index <= 1} onClick={() => shift(kind, -1)}>
                        <Icon name="arrow-up" size={16} />
                        Выше
                      </button>
                      <button type="button" className="b36" disabled={index >= draft.length - 2} onClick={() => shift(kind, 1)}>
                        <Icon name="arrow-down" size={16} />
                        Ниже
                      </button>
                    </>
                  ) : null}
                  {customized(block) || own ? (
                    <button
                      type="button"
                      className="lde-reset"
                      onClick={() => {
                        replace(kind === 'hero' || kind === 'footer' ? ({ kind } as Block) : ({ kind, on } as Block));
                        changeCss(kind, '');
                      }}
                    >
                      Вернуть стандартный блок
                    </button>
                  ) : null}
                </div>
              </div>
            ) : null}
          </div>
        );
      })}
      <div id="lde-css" className={open === 'css' ? 'lde-block open' : 'lde-block'}>
        <div className="lde-row">
          <span className="lde-grip-space" aria-hidden="true" />
          <button type="button" className="lde-row-main" aria-expanded={open === 'css'} aria-controls="lde-css-body" onClick={expandCss}>
            <span className="lde-row-text">
              <span className="lde-row-name">Общий CSS</span>
              <span className="lde-row-sum">{cssDraft.page?.trim() ? count(linesOf(cssDraft.page), 'строка', 'строки', 'строк') : 'Вся страница: цвета, шрифт, кнопки'}</span>
            </span>
            <Icon name="chevron-down" size={18} />
          </button>
        </div>
        {open === 'css' ? (
          <div className="lde-body" id="lde-css-body">
            <CssEditor
              label="CSS страницы"
              value={cssDraft.page ?? ''}
              max={limits.page_css}
              problem={css.problems.page ?? null}
              imageRule=".ld-hero"
              rows={[14, 28]}
              hint="Действует только на лендинг: кабинет, мини-приложение и админка не изменятся"
              placeholder={'.ld-btn {\n  border-radius: 22px;\n}'}
              snippets={SNIPPETS.page}
              types={rules.types}
              sendImage={sendCssImage}
              onChange={(next) => changeCss('page', next)}
            />
          </div>
        ) : null}
      </div>
    </div>
  );

  const resetLink = (
    <button type="button" className="lde-save-reset" onClick={() => setAsking(true)} disabled={busy}>
      Вернуть стандартный лендинг
    </button>
  );

  return (
    <SettingsLayout>
      <div className="lde" ref={setWrap}>
        {head}
        {module ? <MainPageCard site={ownSite} page={page} wanted={wanted} landingLocked={module.locked} blocks={siteBlocks?.length ?? 0} onUploaded={(view) => void showOwn(view)} /> : null}
        {enableError ? (
          <span className="err" role="alert">
            {enableError}
          </span>
        ) : null}
        {indexing !== null ? (
          <div className="card lde-seo">
            <Switch on={indexing} onToggle={() => void toggleIndexing()} label="Показывать в поиске Яндекса и Google" describedBy="lde-seo-hint" disabled={indexBusy} />
            <span className="lde-seo-text">
              <span className="lde-seo-title">Показывать в поиске Яндекса и Google</span>
              <span id="lde-seo-hint" className="muted">
                {indexing
                  ? `Поисковики показывают ${page === 'own' ? 'ваш сайт' : 'лендинг'} и страницы документов.`
                  : `${page === 'own' ? 'Ваш сайт' : 'Лендинг'} и страницы документов скрыты от поиска, превью ссылок в мессенджерах работают.`} Кабинет, мини-приложение и админка закрыты от поиска всегда. Заголовок и описание —{' '}
                <Link to="/admin/settings/general#seo">в&nbsp;«Общих»</Link>
              </span>
            </span>
          </div>
        ) : null}
        {indexError ? (
          <span className="err" role="alert">
            {indexError}
          </span>
        ) : null}
        {bilingual && !wide && !editing ? (
          <div className="lde-bar">
            <LangSegs lang={shownLang} onLang={setLang} />
          </div>
        ) : null}
        <div className={wide ? 'lde-grid' : 'lde-grid single'}>
          {editing ? <SiteBlocks site={siteFields} open={siteOpen} phone={phone} onOpen={openBlock} onFocus={focusField} /> : list}
          {wide ? (
            <div className="card lde-pv">
              <PreviewTools device={device} theme={theme} lang={shownLang} english={bilingual} source={siteVersion ? source : null} onDevice={setDevice} onTheme={setTheme} onLang={setLang} onSource={setPicked} />
              {source === 'own' && siteVersion ? (
                <SitePreview version={siteVersion} device={device} height={previewHeight} fields={editing ? siteFields : null} page={sitePage} focus={siteFocus} onPick={pickField} />
              ) : (
                <PreviewFrame blocks={draft} css={previewCss} device={device} theme={theme} lang={shownLang} focus={focus} height={previewHeight} onPick={onPick} />
              )}
            </div>
          ) : null}
        </div>
        {phone && !editing ? <div className="lde-under">{resetLink}</div> : null}
        <div className="lde-save">
          {phone ? null : (
            <>
              <button type="button" className="btn-main" onClick={() => void form.save()} disabled={!form.dirty || form.busy || form.problems.length > 0}>
                {form.busy ? 'Сохраняем…' : 'Сохранить'}
              </button>
              <button type="button" className="btn-line hov" onClick={form.cancel} disabled={!form.dirty || form.busy}>
                Отменить
              </button>
              {wide ? null : (
                <button type="button" className="btn-line hov" onClick={() => setSheet(true)}>
                  Превью
                </button>
              )}
              {status}
              <span className="lde-grow" />
              {editing ? null : resetLink}
            </>
          )}
          {phone ? (
            <>
              <span className={quiet ? 'lde-save-status quiet' : 'lde-save-status'}>{status}</span>
              <span className="lde-save-btns">
                {form.dirty ? (
                  <button type="button" className="btn-line hov" onClick={form.cancel} disabled={form.busy}>
                    Отменить
                  </button>
                ) : null}
                <button type="button" className="btn-line hov" onClick={() => setSheet(true)}>
                  Превью
                </button>
                <button type="button" className="btn-main" onClick={() => void form.save()} disabled={!form.dirty || form.busy || form.problems.length > 0}>
                  {form.busy ? 'Сохраняем…' : 'Сохранить'}
                </button>
              </span>
            </>
          ) : null}
        </div>
      </div>
      {sheet ? (
        <div className="lde-sheet" role="dialog" aria-modal="true" aria-label="Превью лендинга">
          <div className="lde-sheet-head">
            <span className="lde-sheet-title">Превью</span>
            <button type="button" className="lde-icon hov" aria-label="Закрыть превью" onClick={() => setSheet(false)} autoFocus>
              <Icon name="close" size={20} />
            </button>
            <PreviewTools device={device} theme={theme} lang={shownLang} english={bilingual} source={siteVersion ? source : null} onDevice={setDevice} onTheme={setTheme} onLang={setLang} onSource={setPicked} />
          </div>
          <div className="lde-sheet-body" ref={setSheetBody}>
            {sheetSize.height > 0 && source === 'own' && siteVersion ? (
              <SitePreview version={siteVersion} device={device} height={sheetSize.height} fields={editing ? siteFields : null} page={sitePage} focus={siteFocus} onPick={pickField} />
            ) : sheetSize.height > 0 ? (
              <PreviewFrame
                blocks={draft}
                css={previewCss}
                device={device}
                theme={theme}
                lang={shownLang}
                focus={focus}
                height={sheetSize.height}
                onPick={(kind) => {
                  setSheet(false);
                  expand(kind, true);
                }}
              />
            ) : null}
          </div>
        </div>
      ) : null}
      {asking ? (
        <div className="dialog-back" role="presentation" onClick={() => setAsking(false)}>
          <div className="dialog" role="dialog" aria-modal="true" aria-labelledby="lde-reset-h" onClick={(event) => event.stopPropagation()}>
            <h2 id="lde-reset-h">Вернуть стандартный лендинг?</h2>
            <p className="muted">Тексты, порядок и видимость блоков станут как при установке, свои картинки и свой CSS уйдут со страницы. На сайте это появится после сохранения.</p>
            <div className="dialog-actions">
              <button type="button" className="btn-main" onClick={resetAll} autoFocus>
                Вернуть
              </button>
              <button type="button" className="btn-line hov" onClick={() => setAsking(false)}>
                Отменить
              </button>
            </div>
          </div>
        </div>
      ) : null}
    </SettingsLayout>
  );
}
