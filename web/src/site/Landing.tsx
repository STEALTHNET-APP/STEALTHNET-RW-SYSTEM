import { Fragment, useEffect, useMemo, useState, type MouseEvent as ReactMouseEvent, type ReactNode } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../lib/api';
import { BrandMark } from '../lib/brand';
import { documentTitle } from '../lib/documents';
import { money } from '../lib/format';
import { joinAnd } from '../lib/geo';
import { applyLang, guessLang, otherLang, rememberLang, siteLangs, t, useApplied, useLang, type Lang } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { TariffNote, TgSpan, TgText } from '../lib/TgText';
import { usePhone } from '../lib/media';
import { styleFile, useOwnStyles, usePreviewStyles } from '../lib/ownStyles';
import { maintenanceOf, maintenanceText, untilText } from '../lib/maintenance';
import { sampleTitle } from '../lib/planTerm';
import { promoCut, promoOf, promoTitle } from '../lib/promo';
import { DEFAULT_SITE, showTitle, useSite } from '../lib/site';
import { designOf, readStored, useSurface, useSystemTheme, writeStored, type Theme } from '../lib/theme';
import { useThemeStyles } from '../lib/themeStyles';
import './landing.css';
import './amber.css';
import { FooterLine } from './FooterLine';
import { SiteHeader } from './SiteHeader';
import { Places } from './Places';
import { RowPlans } from './RowPlans';
import { useBuy } from './useBuy';
import { botLink, storedReferral } from '../lib/referral';
import { reportVisit, storedUtm } from '../lib/utm';
import { startParam } from '../lib/utmTags';
import { categoryOffers, categoryPick, defaultPeriod, flatDefault, flatOffers, offerById, offerCategories, SHORT_PERIOD_DAYS, tariffPick, type OfferPick } from '../lib/offers';
import { CookieLink } from '../lib/visits/CookieLink';
import {
  afterNote,
  appsNote,
  CTA_BUTTONS,
  ctaText,
  ctaTitle,
  DEFAULT_APPS,
  DEFAULT_TEXT,
  defaultBlocks,
  everywhere,
  featuredAt,
  findBlock,
  FOOTER_LINKS,
  HERO_BUTTONS,
  HERO_TITLE,
  heroLead,
  imageUrl,
  inTariff,
  isOn,
  isRow,
  landingContext,
  localize,
  menuLinks,
  normalizeBlocks,
  plansNote,
  PREVIEW_MESSAGES,
  resolveLinks,
  rowOffers,
  serverLines,
  serversLabel,
  serversNote,
  shownItems,
  termName,
  termNote,
  text,
  trialWord,
  visibleSections,
  withContent,
  type Block,
  type BlockKind,
  type LandingContext,
  type LandingImage,
  type Offer,
  type PreviewDraft,
  type PublicCatalog,
  type PublicLanding,
  type ResolvedLink,
  type ShownBlock,
} from './landingModel';

const THEME_KEY = 'sn.site.theme';
function Go({ link, className, label }: { link: ResolvedLink; className?: string; label?: string }) {
  return link.route ? (
    <Link to={link.href} className={className} aria-label={label}>
      {link.label}
    </Link>
  ) : (
    <a href={link.href} className={className} aria-label={label}>
      {link.label}
    </a>
  );
}

function Picture({ image, className }: { image: LandingImage; className: string }) {
  const src = imageUrl(image);
  if (!src) {
    return null;
  }
  return <img className={className} src={src} width={image.width} height={image.height} alt="" loading="lazy" decoding="async" draggable={false} />;
}

function Illustration({ offer }: { offer: Offer | null }) {
  return (
    <div className="ld-art" aria-hidden="true">
      <div className="ld-win">
        <div className="ld-win-bar">
          <span>{window.location.host}</span>
        </div>
        <div className="ld-win-body">
          <span className="ld-muted small">{t('Личный кабинет')}</span>
          <strong>{sampleTitle(offer?.tariff.name ?? null, t('3 месяца'))}</strong>
          <span className="ld-win-days">{t('90 дней')}</span>
          <span className="ld-win-bar2">
            <span />
          </span>
          <span className="ld-win-btns">
            <span className="ld-chip main">{t('Подключить устройство')}</span>
            <span className="ld-chip">{t('Продлить')}</span>
          </span>
        </div>
      </div>
      <div className="ld-phone-art">
        <div className="ld-screen">
          <span className="ld-screen-cap">{t('Мини-приложение в Telegram')}</span>
          <svg viewBox="0 0 130 130" width="130" height="130">
            <circle cx="65" cy="65" r="56" fill="none" stroke="rgba(255,255,255,.07)" strokeWidth="9" />
            <circle cx="65" cy="65" r="56" fill="none" stroke="var(--accent)" strokeWidth="9" />
          </svg>
          <span className="ld-screen-num">
            <strong>90</strong>
            <span>{t('дней')}</span>
          </span>
          <span className="ld-screen-btn">{t('Подключить')}</span>
          <span className="ld-screen-list">
            <span>{t('Продлить')}</span>
            <span>{t('Устройства 2/{n}', { n: offer?.tariff.devices.included ?? 3 })}</span>
          </span>
        </div>
      </div>
    </div>
  );
}

type Mode = 'live' | 'preview';

export function Landing() {
  return <LandingPage mode="live" />;
}

export function LandingPreview() {
  return <LandingPage mode="preview" />;
}

function usePreviewLang(wanted: Lang | null): boolean {
  const [applied, setApplied] = useState(false);
  useEffect(() => {
    if (!wanted) {
      return;
    }
    let alive = true;
    const done = () => {
      if (alive) {
        setApplied(true);
      }
    };
    applyLang(wanted).then(done, done);
    return () => {
      alive = false;
    };
  }, [wanted]);
  return applied;
}

function LandingPage({ mode }: { mode: Mode }) {
  const framed = mode === 'preview' && window.parent !== window;
  const loadedSite = useSite();
  const site = loadedSite ?? DEFAULT_SITE;
  const [picked, setPicked] = useState<Lang | null>(null);
  const [draftLang, setDraftLang] = useState<Lang>('ru');
  const langs = siteLangs(loadedSite);
  const liveReady = useApplied(mode === 'preview' ? null : loadedSite ? (picked && langs.includes(picked) ? picked : guessLang(loadedSite)) : null);
  const previewReady = usePreviewLang(mode === 'preview' ? draftLang : null);
  const ready = mode === 'preview' ? previewReady : liveReady;
  const lang = useLang();
  const nextLang = mode === 'preview' ? null : otherLang(lang, langs);
  const switchLang = (next: Lang) => {
    rememberLang(next);
    setPicked(next);
    void applyLang(next);
  };
  const system = useSystemTheme();
  const phone = usePhone();
  const [personal, setPersonal] = useState<Theme | null>(() => {
    if (framed) {
      return null;
    }
    const v = readStored(THEME_KEY);
    return v === 'dark' || v === 'light' ? v : null;
  });
  const [forced, setForced] = useState<Theme | null>(null);
  const [catalog, setCatalog] = useState<PublicCatalog | null>(null);
  const [tariffId, setTariffId] = useState<number | null>(null);
  const [term, setTerm] = useState<number | null>(null);
  const [blocks, setBlocks] = useState<Block[] | null>(null);
  const [cssHref, setCssHref] = useState<string | null>(null);
  const [draftCss, setDraftCss] = useState('');
  const [focus, setFocus] = useState<{ kind: BlockKind; at: number } | null>(null);

  const choice = site.appearance.client_theme;
  const fixed = choice === 'dark' || choice === 'light' ? choice : null;
  const theme: Theme = forced ?? fixed ?? personal ?? system;
  useSurface('landing', theme, designOf(site.appearance.client));
  const themed = useThemeStyles('landing');
  const styled = useOwnStyles(cssHref) && themed;
  const buy = useBuy(mode === 'live' ? loadedSite : null);
  const maintenance = mode === 'live' ? maintenanceOf(loadedSite) : null;
  usePreviewStyles(draftCss);
  const [opened, setOpened] = useState(false);
  const visible = blocks !== null && ready && (styled || opened);

  useEffect(() => {
    if (!framed) {
      showTitle(loadedSite, (known) => known.title ?? known.brand_name);
    }
  }, [framed, loadedSite]);

  useEffect(() => {
    if (mode !== 'preview') {
      reportVisit();
    }
  }, [mode]);

  useEffect(() => {
    api<PublicCatalog>('/api/public/catalog')
      .then((c) => setCatalog(c))
      .catch(() => setCatalog({ currency: site.currency, tariffs: [] }));
  }, [site.currency]);

  useEffect(() => {
    if (framed) {
      const origin = window.location.origin;
      const onMessage = (event: MessageEvent) => {
        if (event.origin !== origin || event.source !== window.parent) {
          return;
        }
        const data = event.data as PreviewDraft | null;
        if (!data || data.type !== PREVIEW_MESSAGES.draft) {
          return;
        }
        setBlocks(normalizeBlocks(data.blocks));
        setDraftLang(data.lang === 'en' ? 'en' : 'ru');
        setDraftCss(typeof data.css === 'string' ? data.css : '');
        setForced(data.theme === 'dark' || data.theme === 'light' ? data.theme : null);
        if (data.focus) {
          setFocus({ kind: data.focus, at: Date.now() });
        }
      };
      window.addEventListener('message', onMessage);
      window.parent.postMessage({ type: PREVIEW_MESSAGES.ready }, origin);
      return () => window.removeEventListener('message', onMessage);
    }
    let alive = true;
    const slow = window.setTimeout(() => setBlocks((current) => current ?? defaultBlocks()), 2500);
    api<PublicLanding>('/api/public/landing')
      .then((landing) => {
        if (alive) {
          setCssHref(mode === 'live' ? styleFile(landing.css, 'landing') : null);
          setBlocks(normalizeBlocks(landing.blocks));
        }
      })
      .catch((err: unknown) => {
        if (err instanceof ApiError && err.code === 'module.disabled') {
          window.location.replace(`/cabinet${window.location.search}`);
          return;
        }
        if (alive) {
          setBlocks((current) => current ?? defaultBlocks());
        }
      })
      .finally(() => window.clearTimeout(slow));
    return () => {
      alive = false;
      window.clearTimeout(slow);
    };
  }, [framed, mode]);

  useEffect(() => {
    if (visible) {
      setOpened(true);
    }
  }, [visible]);

  useEffect(() => {
    if (!focus) {
      return;
    }
    const target = focus.kind === 'hero' ? document.getElementById('top') : document.querySelector(`[data-block="${focus.kind}"]`);
    if (target) {
      window.scrollTo({ top: target.getBoundingClientRect().top + window.scrollY });
    }
  }, [focus, blocks]);

  const local = useMemo(() => (blocks ? localize(blocks, lang) : null), [blocks, lang]);
  const offers = useMemo(() => catalog?.tariffs ?? [], [catalog]);
  const flat = useMemo(() => flatOffers(offers, everywhere), [offers]);
  const categories = useMemo(() => offerCategories(offers), [offers]);
  const plansBlock = local ? findBlock(local, 'plans') : null;
  const featured = plansBlock?.featured ?? null;
  const row = useMemo(() => (plansBlock && isRow(plansBlock.layout) ? rowOffers(offers, plansBlock.order, plansBlock.hidden) : null), [plansBlock, offers]);
  const flatPick = flat ? flatDefault(flat, featured) : undefined;
  const offer = row ? (offerById(row, tariffId) ?? row.find((o) => featuredAt(o.periods, featured) >= 0) ?? row[0] ?? null) : (offerById(offers, tariffId) ?? (flat ? flatPick : offers[0]) ?? null);
  const siblings = useMemo(() => categoryOffers(offers, offer?.category.id), [offers, offer]);
  const currency = catalog?.currency ?? site.currency;
  const start = startParam(storedUtm(), storedReferral());
  const bot = site.bot_username ? botLink(site.bot_username, start) : null;
  const trial = site.trial?.enabled ? site.trial.days : 0;
  const selected = offer ? (offer.periods.find((p) => p.period_id === term) ?? defaultPeriod(offer.periods, featured) ?? null) : null;
  const shown: OfferPick | null = offer ? { tariffId: offer.tariff.id, periodId: selected?.period_id ?? null, devices: offer.tariff.devices.included } : null;
  const showPick = (next: OfferPick | null) => {
    if (next) {
      setTariffId(next.tariffId);
      setTerm(next.periodId);
    }
  };
  const listed = row ?? offers;
  const ctx: LandingContext = landingContext({ phone, currency, trial, bot, support: site.support_url, brand: site.brand_name, offer, offers: listed, botName: site.bot_username, botStart: start });

  const flipTheme = () => {
    const next: Theme = theme === 'dark' ? 'light' : 'dark';
    if (framed) {
      setForced(next);
      return;
    }
    writeStored(THEME_KEY, next);
    setPersonal(next);
  };
  const rootClass = phone ? 'ld ld-phone' : 'ld';

  if (!local || !visible) {
    return <div className={rootClass} aria-busy="true" />;
  }

  const serversLines = serverLines(listed);
  const page = catalog ? withContent(local, serversLines) : local;
  const sections = visibleSections(page);

  const onPreviewClick = (event: ReactMouseEvent<HTMLDivElement>) => {
    const target = event.target as HTMLElement;
    const anchor = target.closest('a');
    if (anchor) {
      event.preventDefault();
      const href = anchor.getAttribute('href') ?? '';
      const section = href.startsWith('#') && href.length > 1 ? document.getElementById(href.slice(1)) : null;
      if (section) {
        window.scrollTo({ top: section.getBoundingClientRect().top + window.scrollY });
      }
    }
    const kind = target.closest('[data-block]')?.getAttribute('data-block');
    if (kind) {
      window.parent.postMessage({ type: PREVIEW_MESSAGES.pick, kind }, window.location.origin);
    }
  };

  const header = (
    <SiteHeader
      site={site}
      phone={phone}
      home="#top"
      nav={menuLinks(page)}
      theme={theme}
      fixed={fixed !== null}
      onTheme={flipTheme}
      nextLang={nextLang}
      onLang={switchLang}
      bot={bot}
    />
  );

  const hero = findBlock(local, 'hero');
  const heroButtons = resolveLinks(hero.buttons, HERO_BUTTONS, ctx, sections);
  const lead = text(hero.lead, heroLead(phone));
  const note = hero.note ?? '';
  const art = hero.art ?? 'default';
  const [heroFirst, ...heroRest] = t(HERO_TITLE).split(' ');
  const heroSection = (
    <section key="hero" aria-labelledby="hero-h" className="ld-sec ld-hero" data-block="hero">
      <div className="ld-hero-text">
        <h1 id="hero-h">
          {hero.title === null || hero.title === undefined ? (
            <>
              {heroFirst}
              {heroRest.length ? (phone ? <br /> : ' ') : null}
              {heroRest.join(' ')}
            </>
          ) : (
            hero.title
          )}
        </h1>
        {lead ? <p className="ld-lead">{lead}</p> : null}
        {heroButtons.length ? (
          <div className="ld-cta">
            {heroButtons.map((link, i) => (
              <Go key={`${link.href}-${i}`} link={link} className={i === 0 ? 'ld-btn big' : 'ld-btn2 big'} />
            ))}
          </div>
        ) : null}
        {hero.note === null || hero.note === undefined ? (
          trial ? <p className="ld-muted">{t('Первые {days} бесплатно, оплата не нужна', { days: trialWord(trial) })}</p> : null
        ) : note ? (
          <p className="ld-muted">{note}</p>
        ) : null}
      </div>
      {art === 'default' && !phone ? <Illustration offer={offer} /> : null}
      {art === 'image' && hero.image ? (
        <div className="ld-pic">
          <Picture image={hero.image} className="ld-pic-img" />
        </div>
      ) : null}
    </section>
  );

  const render = (block: ShownBlock): ReactNode => {
    if (!isOn(block)) {
      return null;
    }
    switch (block.kind) {
      case 'hero':
        return heroSection;
      case 'features': {
        const items = shownItems('features', block.items, ctx, sections);
        return (
          <section key="features" id="ways" aria-labelledby="ways-h" className="ld-sec" data-block="features">
            <h2 id="ways-h">{text(block.title, t(DEFAULT_TEXT.featuresTitle)) || t(DEFAULT_TEXT.featuresTitle)}</h2>
            {items.length ? (
              <div className="ld-grid two">
                {items.map((item) => (
                  <div key={item.key} className="ld-item">
                    {item.image ? <Picture image={item.image} className="ld-item-pic" /> : null}
                    <h3>{item.title}</h3>
                    {item.text ? <p>{item.text}</p> : null}
                    {item.link ? <Go link={item.link} className="ld-link" /> : null}
                  </div>
                ))}
              </div>
            ) : null}
          </section>
        );
      }
      case 'steps': {
        const items = shownItems('steps', block.items, ctx, sections);
        return (
          <section key="steps" id="steps" aria-labelledby="steps-h" className="ld-sec" data-block="steps">
            <h2 id="steps-h">{text(block.title, t(DEFAULT_TEXT.stepsTitle)) || t(DEFAULT_TEXT.stepsTitle)}</h2>
            {items.length ? (
              <ol className="ld-grid three ld-steps">
                {items.map((item, i) => (
                  <li key={item.key} className="ld-item">
                    {phone ? <span className="ld-num num">{i + 1}</span> : <span className="ld-step">{t('Шаг {n}', { n: i + 1 })}</span>}
                    <h3>{item.title}</h3>
                    {item.text ? <p>{item.text}</p> : null}
                  </li>
                ))}
              </ol>
            ) : null}
          </section>
        );
      }
      case 'plans': {
        if (!offer) {
          return null;
        }
        if (row) {
          return (
            <RowPlans
              key="plans"
              block={block}
              row={row}
              phone={phone}
              title={text(block.title, t(DEFAULT_TEXT.plansTitle)) || t(DEFAULT_TEXT.plansTitle)}
              chosen={selected ? { offer, period: selected } : null}
              onPick={showPick}
              link={buy.link}
            />
          );
        }
        const plansText = text(block.text, '');
        const cards = (flat ?? [offer]).flatMap((o) => (flat ? o.periods.slice(0, 1) : o.periods).map((p) => ({ offer: o, period: p, note: termNote(flat, o) })));
        const marked = featuredAt(cards.map((c) => c.period), block.featured);
        const tag = text(block.featured_label, '').trim();
        const head = flat?.[0] ?? offer;
        const description = plansNote(flat, offer);
        const chosen = flat ? (cards.find((c) => c.offer.tariff.id === offer.tariff.id) ?? null) : selected ? { offer, period: selected } : null;
        const salePromo = promoOf(cards.map((c) => c.period));
        return (
          <section key="plans" id="plans" aria-labelledby="plans-h" className="ld-sec ld-plans" data-block="plans">
            <div className="ld-plans-head">
              <div>
                <h2 id="plans-h">{text(block.title, t(DEFAULT_TEXT.plansTitle)) || t(DEFAULT_TEXT.plansTitle)}</h2>
                {plansText ? <p className="ld-ink2 ld-plans-text">{plansText}</p> : null}
                {!phone && description ? <TariffNote html={description} className="ld-ink2 ld-desc" toggleClass="ld-more" /> : null}
              </div>
              {!flat && (categories.length > 1 || siblings.length > 1) ? (
                <div className="ld-plans-pick">
                  {categories.length > 1 ? (
                    <div role="group" aria-label={t('Тип тарифа')} className={categories.length > 3 ? 'ld-seg many' : 'ld-seg'}>
                      {categories.map((c) => (
                        <button key={c.id} type="button" aria-pressed={offer.category.id === c.id} onClick={() => showPick(categoryPick(offers, c.id, null, shown, featured))}>
                          {c.name}
                        </button>
                      ))}
                    </div>
                  ) : null}
                  {siblings.length > 1 ? (
                    <div role="group" aria-label={t('Тариф')} className={siblings.length > 3 ? 'ld-seg many' : 'ld-seg'}>
                      {siblings.map((o) => (
                        <button key={o.tariff.id} type="button" aria-pressed={offer.tariff.id === o.tariff.id} onClick={() => showPick(tariffPick(offers, o.tariff.id, null, shown, featured))}>
                          {o.tariff.name}
                        </button>
                      ))}
                    </div>
                  ) : null}
                </div>
              ) : null}
            </div>
            {phone && description.includes('\n') ? <TariffNote html={description} className="ld-ink2 ld-desc" toggleClass="ld-more" /> : null}
            <p className={phone ? 'ld-ink2' : 'ld-strong'}>
              {phone && description && !description.includes('\n') ? (
                <>
                  <TgText html={description} className="tgh-inline" />
                  {afterNote(description)}
                </>
              ) : null}
              <Places text={!flat && offers.length > 1 ? inTariff(head) : everywhere(head)} countries={head.countries} flags={block.flags} />
            </p>
            {salePromo ? <p className="ld-sale">{promoTitle(salePromo)}</p> : null}
            {phone ? (
              <>
                <div role="radiogroup" aria-label={t('Срок подписки')} className="ld-terms">
                  {cards.map(({ offer: o, period: p, note }, i) => (
                    <button
                      key={`${o.tariff.id}:${p.period_id}`}
                      type="button"
                      role="radio"
                      aria-checked={chosen?.offer.tariff.id === o.tariff.id && chosen.period.period_id === p.period_id}
                      className={`${i === marked ? 'ld-term featured' : 'ld-term'}${note ? ' noted' : ''}`}
                      onClick={() => (flat ? showPick({ tariffId: o.tariff.id, periodId: p.period_id, devices: o.tariff.devices.included }) : setTerm(p.period_id))}
                    >
                      <span className="ld-dot" aria-hidden="true" />
                      <span className="ld-term-name">
                        {termName(p.months, p.days)}
                        {i === marked && tag ? <span className="ld-term-tag">{tag}</span> : null}
                      </span>
                      <span className={p.promotion ? 'ld-term-price num sale' : 'ld-term-price num'}>
                        {p.promotion ? <s className="ld-old">{money(p.promotion.full_price)}</s> : null}
                        {money(p.price)}
                      </span>
                      <span className="ld-term-sub">
                        {p.days >= SHORT_PERIOD_DAYS ? t('{price} в месяц', { price: money(p.per_month) }) : null}
                        {p.promotion ? (
                          <span className="ld-save">
                            {p.days >= SHORT_PERIOD_DAYS ? ' · ' : ''}
                            {promoCut(p.promotion.percent)}
                          </span>
                        ) : null}
                        {p.savings_percent && !p.promotion ? <span className="ld-save"> · {t('выгоднее на {n}%', { n: p.savings_percent })}</span> : null}
                      </span>
                      {note ? <TgSpan html={note} className="ld-term-note" /> : null}
                    </button>
                  ))}
                </div>
                {chosen ? (
                  <Link {...buy.link(chosen.offer.tariff.id, chosen.period.period_id)} className="ld-btn big full">
                    {t('Купить за {price}', { price: money(chosen.period.price) })}
                  </Link>
                ) : null}
              </>
            ) : (
              <div className={cards.length > 2 ? 'ld-grid cards' : 'ld-grid cards few'}>
                {cards.map(({ offer: o, period: p, note }, i) => (
                  <div key={`${o.tariff.id}:${p.period_id}`} className={i === marked ? 'ld-card featured' : 'ld-card'}>
                    <span className="ld-card-name">
                      {termName(p.months, p.days)}
                      {i === marked && tag ? <span className="ld-card-tag">{tag}</span> : null}
                    </span>
                    {p.promotion ? (
                      <span className="ld-card-old">
                        <s className="ld-old">{money(p.promotion.full_price)}</s> <strong>{promoCut(p.promotion.percent)}</strong>
                      </span>
                    ) : null}
                    <span className="ld-card-price">{money(p.price)}</span>
                    {p.days >= SHORT_PERIOD_DAYS ? (
                      <span className="ld-muted">
                        {t('{price} в месяц', { price: money(p.per_month) })}
                        {p.savings_percent && !p.promotion ? <span className="ld-save"> · {t('выгоднее на {n}%', { n: p.savings_percent })}</span> : null}
                      </span>
                    ) : null}
                    {note ? <TariffNote html={note} className="ld-card-note" toggleClass="ld-more" /> : null}
                    <Link
                      {...buy.link(o.tariff.id, p.period_id)}
                      className={i === marked ? 'ld-btn mid' : 'ld-btn2 mid'}
                      aria-label={t('Выбрать: {plan}, {period}', { plan: o.tariff.name, period: termName(p.months, p.days) })}
                    >
                      {t('Выбрать')}
                    </Link>
                  </div>
                ))}
              </div>
            )}
          </section>
        );
      }
      case 'servers': {
        const apps = block.apps ?? DEFAULT_APPS;
        const sNote = text(block.servers_note, serversNote(phone));
        const aNote = text(block.apps_note, appsNote(phone));
        if (!serversLines.length && !apps.length) {
          return null;
        }
        return (
          <section key="servers" id="servers" aria-label={serversLabel(serversLines.length > 0, apps.length > 0)} className="ld-sec" data-block="servers">
            <div className="ld-grid two wide">
              {serversLines.length ? (
                <div className="ld-item">
                  <h2 className="ld-h2s">{text(block.servers_title, t(DEFAULT_TEXT.serversTitle)) || t(DEFAULT_TEXT.serversTitle)}</h2>
                  {phone ? (
                    <div className="ld-list">
                      {serversLines.map((l) => (
                        <span key={l.name}>
                          <strong>{l.name}</strong>
                          <span className="ld-ink2">
                            <Places text={l.text} countries={l.countries} flags={block.flags} />
                          </span>
                        </span>
                      ))}
                      {sNote ? <span className="ld-muted small">{sNote}</span> : null}
                    </div>
                  ) : (
                    <p>
                      {serversLines.map((l, i) => (
                        <Fragment key={l.name}>
                          {`${i ? ' ' : ''}${l.name}: `}
                          <Places text={`${l.text}.`} countries={l.countries} flags={block.flags} />
                        </Fragment>
                      ))}
                      {sNote ? ` ${sNote}` : ''}
                    </p>
                  )}
                </div>
              ) : null}
              {apps.length ? (
                <div className="ld-item">
                  <h2 className="ld-h2s">{text(block.apps_title, t(DEFAULT_TEXT.appsTitle)) || t(DEFAULT_TEXT.appsTitle)}</h2>
                  {phone ? (
                    <>
                      <div className="ld-apps">
                        {apps.map((a, i) => (
                          <span key={`${a}-${i}`}>{a}</span>
                        ))}
                      </div>
                      {aNote ? <span className="ld-muted small">{aNote}</span> : null}
                    </>
                  ) : (
                    <p>{[`${joinAnd(apps)}.`, aNote].filter(Boolean).join(' ')}</p>
                  )}
                </div>
              ) : null}
            </div>
          </section>
        );
      }
      case 'faq': {
        const items = shownItems('faq', block.items, ctx, sections);
        return (
          <section key="faq" id="faq" aria-labelledby="faq-h" className="ld-sec ld-faq" data-block="faq">
            <h2 id="faq-h">{text(block.title, t(DEFAULT_TEXT.faqTitle)) || t(DEFAULT_TEXT.faqTitle)}</h2>
            {items.map((item) => (
              <details key={item.key}>
                <summary>
                  <span>{item.title}</span>
                  <Icon name="chevron-down" size={20} />
                </summary>
                <p>{item.text}</p>
              </details>
            ))}
          </section>
        );
      }
      case 'cta': {
        const buttons = resolveLinks(block.buttons, CTA_BUTTONS, ctx, sections);
        const title = text(block.title, ctaTitle(trial, ctx.from)) || ctaTitle(trial, ctx.from);
        const body = text(block.text, ctaText(trial));
        return (
          <section key="cta" id="start" aria-labelledby="band-h" className="ld-sec ld-band-wrap" data-block="cta">
            <div className="ld-band">
              <div>
                <h2 id="band-h">{title}</h2>
                {body ? <p>{body}</p> : null}
              </div>
              {buttons.length ? (
                <span className="ld-band-btns">
                  {buttons.map((link, i) => (
                    <Go key={`${link.href}-${i}`} link={link} className={i === 0 ? 'ld-btn dark' : 'ld-btn2 dark'} />
                  ))}
                </span>
              ) : null}
            </div>
          </section>
        );
      }
      case 'footer':
        return null;
    }
  };

  const footer = findBlock(local, 'footer');
  const footerLinks = resolveLinks(footer.links, FOOTER_LINKS, ctx, sections);

  return (
    <div className={rootClass} id="top" onClickCapture={framed ? onPreviewClick : undefined}>
      {maintenance ? (
        <p className="ld-notice" role="status">
          {[maintenanceText(maintenance), untilText(maintenance.until)].filter(Boolean).join(' ')}
        </p>
      ) : null}
      {header}
      <main>{page.map(render)}</main>
      <footer className="ld-foot" data-block="footer">
        <span className="ld-foot-brand">
          <BrandMark name={site.brand_name} logo={site.logo_url} className="ld-mark sm" />
          <FooterLine text={footer.text} brand={site.brand_name} year={ctx.year} />
        </span>
        <nav aria-label={t('Ссылки')} className="ld-foot-nav">
          {footerLinks.map((link, i) => (
            <Go key={`${link.href}-${i}`} link={link} />
          ))}
          {(site.documents ?? []).map((doc) =>
            doc.page ? (
              <Link key={doc.url} to={doc.url}>
                {documentTitle(doc)}
              </Link>
            ) : (
              <a key={doc.url} href={doc.url} target="_blank" rel="noreferrer noopener">
                {documentTitle(doc)}
              </a>
            ),
          )}
          <CookieLink />
        </nav>
      </footer>
      {buy.window}
    </div>
  );
}

