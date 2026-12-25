import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Link, Navigate, Route, Routes, useLocation } from 'react-router';
import { api, ApiError, CONSENT_EVENT } from '../lib/api';
import { BrandMark } from '../lib/brand';
import { documentTitle } from '../lib/documents';
import { extIcon, extPath, useExtButtons } from '../lib/extModules';
import { useModuleCards } from '../lib/moduleCards';
import { avatarColor } from '../lib/format';
import { Icon, type IconName } from '../lib/icons';
import { applyLang, guessLang, msg, NATIVE, otherLang, rememberLang, siteLangs, t, useApplied, useLang, type Lang } from '../lib/i18n';
import { useMedia, usePhone } from '../lib/media';
import { styleFile, useOwnStyles } from '../lib/ownStyles';
import { maintenanceOf, useMaintenanceWatch } from '../lib/maintenance';
import { DEFAULT_SITE, showTitle, useSite } from '../lib/site';
import { supportLink, supportScreen, supportTickets } from '../lib/support';
import { useSupportUnread } from '../lib/supportUnread';
import { designOf, readStored, useSurface, useSystemTheme, writeStored, type Theme } from '../lib/theme';
import { useThemeStyles } from '../lib/themeStyles';
import type { Site } from '../lib/types';
import { siteFriendsName } from '../mini/config';
import { clientMoney } from './clientMoney';
import { AddonsPage } from './Addons';
import { ConsentGate } from './Consent';
import { DevicesPage } from './Devices';
import { ExtModulePage } from './ExtModule';
import { FriendsPage } from './Friends';
import { InvitedListPage } from './Invited';
import { GiftsPage } from './Gifts';
import { HelpPage } from './Help';
import { Login } from './Login';
import { keepWay } from './loginWay';
import { CabinetMaintenance } from './Maintenance';
import { partOf, type Part } from './parts';
import { photoUrl, type ClientMe } from './model';
import { NewsBell, NewsCard, NewsPage } from './News';
import type { News } from './newsDesk';
import { Pay } from './Pay';
import { ForcedPassword } from './ForcedPassword';
import { LinkLogin } from './LinkLogin';
import { PaymentsHistory } from './PaymentHistory';
import { RoulettePage } from './Roulette';
import { CARRY_PAGE, CarryoverPage } from './Carryover';
import { showEntry, useCarryover } from '../lib/carryover';
import { SecurityPage } from './Security';
import { SubscriptionPage } from './Subscription';
import { TopUpPage } from './TopUp';
import { SurveyCorner } from './SurveyCorner';
import { useSurvey } from '../lib/survey/useSurvey';
import { CookieLink } from '../lib/visits/CookieLink';
import { useNews, type DropNews } from './useNews';
import './cabinet.css';
import './amber.css';

const THEME_KEY = 'sn.client.theme';

type State = { kind: 'loading' } | { kind: 'guest' } | { kind: 'blocked' } | { kind: 'in'; me: ClientMe } | { kind: 'error'; message: string };

export type CabinetCtx = {
  me: ClientMe;
  site: Site;
  reload: () => Promise<void>;
  logout: () => Promise<void>;
  theme: Theme;
  flipTheme: () => void;
  phone: boolean;
  lang: Lang;
  nextLang: Lang | null;
  switchLang: (next: Lang) => void;
  unread: number;
  setUnread: (tickets: number) => void;
  news: News | null;
  setNews: (news: News | null) => void;
  dropNews: DropNews;
};

const Ctx = createContext<CabinetCtx | null>(null);

export function useCabinet(): CabinetCtx {
  const value = useContext(Ctx);
  if (!value) {
    throw new Error('нет кабинета');
  }
  return value;
}

function storedTheme(): Theme | null {
  const value = readStored(THEME_KEY);
  return value === 'dark' || value === 'light' ? value : null;
}

export function CabinetApp() {
  const loadedSite = useSite();
  const site = loadedSite ?? DEFAULT_SITE;
  const system = useSystemTheme();
  const phone = usePhone();
  const { pathname } = useLocation();
  const [state, setState] = useState<State>({ kind: 'loading' });
  const maintenance = maintenanceOf(loadedSite);
  const inside = state.kind === 'in' && !state.me.must_link_login && !state.me.must_accept && !maintenance;
  const [unread, setUnread] = useSupportUnread(inside && supportTickets(site), pathname);
  const [news, setNews, dropNews] = useNews(inside);
  const [personal, setPersonal] = useState<Theme | null>(storedTheme);
  const [picked, setPicked] = useState<Lang | null>(null);
  const langs = siteLangs(loadedSite);
  const account = state.kind === 'in' && langs.includes(state.me.locale as Lang) ? (state.me.locale as Lang) : null;
  const wanted: Lang | null = loadedSite ? (picked && langs.includes(picked) ? picked : (account ?? guessLang(loadedSite))) : null;
  const ready = useApplied(wanted);
  const lang = useLang();
  const themed = useThemeStyles('cabinet');
  const styled = useOwnStyles(styleFile(loadedSite?.cabinet?.css, 'cabinet')) && themed;
  const opened = ready && styled && state.kind !== 'loading';
  useMaintenanceWatch(maintenance !== null);
  useEffect(() => {
    if (opened) {
      showTitle(loadedSite, (known) => t('Личный кабинет — {brand}', { brand: known.brand_name }));
    }
  }, [opened, lang, loadedSite]);

  const load = useCallback(async () => {
    try {
      const me = await api<ClientMe>('/api/client/me');
      setUnread(me.support_unread ?? 0);
      setNews(me.news ?? null);
      setState(me.client.status === 'blocked' ? { kind: 'blocked' } : { kind: 'in', me });
    } catch (err) {
      if (err instanceof ApiError && err.status === 401) {
        setState({ kind: 'guest' });
      } else if (err instanceof ApiError && err.status === 403) {
        setState({ kind: 'blocked' });
      } else {
        setState({ kind: 'error', message: err instanceof ApiError ? err.message : t('Сервер не ответил') });
      }
    }
  }, [setUnread, setNews]);

  useEffect(() => {
    void load();
    const ask = () => void load();
    window.addEventListener(CONSENT_EVENT, ask);
    return () => window.removeEventListener(CONSENT_EVENT, ask);
  }, [load]);

  const choice = site.appearance.client_theme;
  const fixed = choice === 'dark' || choice === 'light' ? choice : null;
  const theme: Theme = fixed ?? personal ?? system;
  useSurface(phone ? 'cabinet-phone' : 'cabinet', theme, designOf(site.appearance.client));

  const flipTheme = useCallback(() => {
    const next: Theme = theme === 'dark' ? 'light' : 'dark';
    writeStored(THEME_KEY, next);
    setPersonal(next);
  }, [theme]);

  const signedIn = state.kind === 'in';
  useEffect(() => {
    if (signedIn) {
      keepWay(null);
    }
  }, [signedIn]);

  const accountLocale = state.kind === 'in' ? state.me.locale : null;
  useEffect(() => {
    if (!signedIn || !picked || picked === accountLocale) {
      return;
    }
    api('/api/client/locale', { method: 'PUT', body: { locale: picked } })
      .then(() => load())
      .catch(() => undefined);
  }, [signedIn, picked, accountLocale, load]);

  const switchLang = useCallback((next: Lang) => {
    rememberLang(next);
    setPicked(next);
    void applyLang(next);
  }, []);

  const logout = useCallback(async () => {
    try {
      await api('/api/client/auth/logout', { method: 'POST', body: {} });
    } finally {
      setState({ kind: 'guest' });
    }
  }, []);

  const nextLang = otherLang(lang, langs);
  const ctx = useMemo<CabinetCtx | null>(
    () =>
      state.kind === 'in'
        ? { me: state.me, site, reload: load, logout, theme, flipTheme: fixed ? () => undefined : flipTheme, phone, lang, nextLang, switchLang, unread, setUnread, news, setNews, dropNews }
        : null,
    [state, site, load, logout, theme, flipTheme, fixed, phone, lang, nextLang, switchLang, unread, setUnread, news, setNews, dropNews],
  );

  if (state.kind === 'loading' || !ready || !styled) {
    return <div className="cb-blank" aria-busy="true" />;
  }
  if (maintenance) {
    return <CabinetMaintenance site={site} mode={maintenance} />;
  }
  if (state.kind === 'guest') {
    return <Login key={lang} site={site} onDone={() => void load()} langSwitch={nextLang ? { lang: nextLang, onPick: () => switchLang(nextLang) } : null} />;
  }
  if (state.kind === 'blocked') {
    return (
      <div className="cb-solo">
        <div className="cb-solo-box">
          <h1>{t('Доступ закрыт')}</h1>
          <p>{t('Аккаунт заблокирован. Если это ошибка, напишите в поддержку.')}</p>
          {site.support_url ? (
            <a className="cb-main" href={site.support_url}>
              {t('Написать в поддержку')}
            </a>
          ) : null}
        </div>
      </div>
    );
  }
  if (state.kind === 'in' && state.me.must_accept) {
    return <ConsentGate site={site} ask={state.me.must_accept} reload={load} onLogout={() => void logout()} />;
  }
  if (state.kind === 'in' && state.me.must_link_login) {
    return <LinkLogin site={site} phone={phone} onDone={() => void load()} onLogout={() => void logout()} />;
  }
  if (state.kind === 'in' && state.me.must_change_password) {
    return <ForcedPassword onDone={() => void load()} onLogout={() => void logout()} />;
  }
  if (state.kind === 'error' || !ctx) {
    return (
      <div className="cb-solo">
        <div className="cb-solo-box" role="alert">
          <h1>{t('Кабинет не открылся')}</h1>
          <p>{state.kind === 'error' ? state.message : t('Сервер не ответил')}</p>
          <button type="button" className="cb-main" onClick={() => void load()}>
            {t('Повторить')}
          </button>
        </div>
      </div>
    );
  }

  return <CabinetShell ctx={ctx} />;
}

const SIDE_QUERY = '(min-height: 521px)';

export function CabinetShell({ ctx }: { ctx: CabinetCtx }) {
  const { pathname } = useLocation();
  const amber = designOf(ctx.site.appearance.client) === 'c';
  const side = useMedia(SIDE_QUERY) && amber;
  const survey = useSurvey(ctx.me.surveys === true);
  return (
    <Ctx.Provider value={ctx}>
      <div key={ctx.lang} className={ctx.phone ? 'cb cb-phone' : side ? 'cb cb-side' : 'cb'}>
        {ctx.phone ? <PhoneHeader icons={amber} /> : side ? <SideHeader /> : <Header />}
        <main className="cb-main-area" data-part={partOf(pathname)}>
          <Routes>
            <Route index element={<SubscriptionPage />} />
            <Route path="pay" element={<Pay />} />
            <Route path="topup" element={<TopUpPage />} />
            <Route path="addons" element={<AddonsPage />} />
            <Route path="payments" element={<PaymentsHistory />} />
            <Route path="security" element={<SecurityPage />} />
            <Route path="devices" element={<DevicesPage />} />
            <Route path="friends" element={<FriendsPage />} />
            <Route path="friends/list" element={<InvitedListPage />} />
            <Route path="gifts" element={<GiftsPage />} />
            <Route path="roulette" element={<RoulettePage />} />
            <Route path="m/:module" element={<ExtModulePage />} />
            <Route path="carryover" element={<CarryoverPage />} />
            <Route path="help" element={<HelpPage />} />
            <Route path="help/:id" element={<HelpPage />} />
            <Route path="news" element={ctx.news ? <NewsPage /> : <Navigate to="/cabinet" replace />} />
            <Route path="*" element={<SubscriptionPage />} />
          </Routes>
        </main>
        <Footer />
        {survey ? <SurveyCorner desk={survey} /> : <NewsCard />}
      </div>
    </Ctx.Provider>
  );
}

type Tab = { key: string; label: string; name?: string; to: string; icon: IconName };

export function useFriendsName(): string {
  const { site, lang } = useCabinet();
  return siteFriendsName(site, lang, t('Друзья'));
}

function tabName(tab: Tab): string {
  return tab.name ?? t(tab.label);
}

const TABS: Tab[] = [
  { key: 'sub', label: msg('Подписка'), to: '/cabinet', icon: 'zap' },
  { key: 'pay', label: msg('Тарифы'), to: '/cabinet/pay', icon: 'tag' },
  { key: 'devices', label: msg('Устройства'), to: '/cabinet/devices', icon: 'laptop' },
  { key: 'friends', label: msg('Друзья'), to: '/cabinet/friends', icon: 'users' },
  { key: 'roulette', label: msg('Рулетка'), to: '/cabinet/roulette', icon: 'wheel' },
  { key: 'gifts', label: msg('Подарки'), to: '/cabinet/gifts', icon: 'gift' },
  { key: 'help', label: msg('Помощь'), to: '/cabinet/help', icon: 'chat' },
];

let referralKnown: boolean | null = null;
let giftsKnown: boolean | null = null;
let rouletteKnown: boolean | null = null;

const anyAnswer = () => true;

function useProbe(path: string, known: () => boolean | null, remember: (value: boolean) => void, accept: (body: unknown) => boolean = anyAnswer): boolean | null {
  const [value, setValue] = useState<boolean | null>(known());
  useEffect(() => {
    if (known() !== null) {
      return;
    }
    let alive = true;
    api(path)
      .then((body) => {
        const ok = accept(body);
        remember(ok);
        if (alive) {
          setValue(ok);
        }
      })
      .catch(() => {
        remember(false);
        if (alive) {
          setValue(false);
        }
      });
    return () => {
      alive = false;
    };
  }, [path, known, remember, accept]);
  return value;
}

const knowReferral = () => referralKnown;
const rememberReferral = (value: boolean) => {
  referralKnown = value;
};
const knowGifts = () => giftsKnown;
const rememberGifts = (value: boolean) => {
  giftsKnown = value;
};
const knowRoulette = () => rouletteKnown;
const rememberRoulette = (value: boolean) => {
  rouletteKnown = value;
};
const rouletteReady = (body: unknown) => (body as { ready?: unknown } | null)?.ready === true;

export function useTabs() {
  const { me, site } = useCabinet();
  const { pathname } = useLocation();
  const referral = useProbe('/api/client/m/referral/me', knowReferral, rememberReferral);
  const gifts = useProbe('/api/client/m/gifts/offers', knowGifts, rememberGifts);
  const roulette = useProbe('/api/client/m/roulette/state', knowRoulette, rememberRoulette, rouletteReady);
  const help = supportScreen(site) || supportLink(site) !== null;
  const shown: Record<string, boolean> = { friends: referral === true, gifts: gifts === true, roulette: roulette === true, help };
  const buttons = useExtButtons();
  const modules = useModuleCards(
    'cabinet',
    buttons,
    buttons.map((item) => item.module),
    { client: me.client.id, locale: me.locale ?? me.client.locale },
    pathname,
  );
  const own = modules.filter((item) => !item.pending).map((item): Tab => ({ key: `m/${item.module}`, label: item.button, to: extPath('/cabinet', item.module), icon: extIcon(item.icon) }));
  const friends = useFriendsName();
  const tabs = TABS.filter((t) => shown[t.key] ?? true).map((tab) => (tab.key === 'friends' ? { ...tab, name: friends } : tab));
  const at = tabs.findIndex((t) => t.key === 'help');
  return at < 0 ? [...tabs, ...own] : [...tabs.slice(0, at), ...own, ...tabs.slice(at)];
}

function useAnswered(): number {
  const { site, unread } = useCabinet();
  return supportTickets(site) ? unread : 0;
}

function AnswerDot({ tab, answered }: { tab: Tab; answered: number }) {
  if (tab.key !== 'help' || answered === 0) {
    return null;
  }
  return <span className="cb-tabdot" aria-label={answered === 1 ? t(', есть ответ поддержки') : t(', ответов поддержки: {n}', { n: answered })} />;
}

function TabLabel({ tab, answered }: { tab: Tab; answered: number }) {
  return (
    <>
      <span className="cb-tab-name">{tabName(tab)}</span>
      <AnswerDot tab={tab} answered={answered} />
    </>
  );
}

function currentTab(path: string): string {
  if (path.startsWith('/cabinet/m/')) {
    return path.slice('/cabinet/'.length);
  }
  if (path.startsWith('/cabinet/security')) {
    return 'security';
  }
  if (path.startsWith('/cabinet/topup') || path.startsWith('/cabinet/payments')) {
    return 'money';
  }
  if (path.startsWith('/cabinet/pay')) {
    return 'pay';
  }
  if (path.startsWith('/cabinet/devices')) {
    return 'devices';
  }
  if (path.startsWith('/cabinet/friends')) {
    return 'friends';
  }
  if (path.startsWith('/cabinet/gifts')) {
    return 'gifts';
  }
  if (path.startsWith('/cabinet/roulette')) {
    return 'roulette';
  }
  if (path.startsWith('/cabinet/help')) {
    return 'help';
  }
  if (path.startsWith('/cabinet/news')) {
    return 'news';
  }
  return 'sub';
}

function ThemeButton({ className, named, item }: { className: string; named?: boolean; item?: 'icon' | 'text' }) {
  const { theme, flipTheme, site } = useCabinet();
  const choice = site.appearance.client_theme;
  if (choice === 'dark' || choice === 'light') {
    return null;
  }
  const label = theme === 'dark' ? t('Светлая тема') : t('Тёмная тема');
  if (item) {
    return (
      <button type="button" className={className} onClick={flipTheme}>
        {item === 'icon' ? <Icon name={theme === 'dark' ? 'sun' : 'moon'} size={20} /> : null}
        {label}
      </button>
    );
  }
  return (
    <button type="button" className={className} aria-label={label} title={label} onClick={flipTheme}>
      <Icon name={theme === 'dark' ? 'sun' : 'moon'} size={named ? 22 : 20} />
      {named ? <span className="cb-side-name">{label}</span> : null}
    </button>
  );
}

function Brand({ small }: { small?: boolean }) {
  const { site } = useCabinet();
  return (
    <Link to="/cabinet" className={small ? 'cb-brand small' : 'cb-brand'} aria-label={t('{brand}, на главную', { brand: site.brand_name })}>
      <BrandMark name={site.brand_name} logo={site.logo_url} className="cb-mark" />
      <span className="cb-brand-name">{site.brand_name.toUpperCase()}</span>
    </Link>
  );
}

function useProfile() {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) {
      return;
    }
    const onDown = (event: MouseEvent) => {
      if (ref.current && !ref.current.contains(event.target as Node)) {
        setOpen(false);
      }
    };
    document.addEventListener('mousedown', onDown);
    return () => document.removeEventListener('mousedown', onDown);
  }, [open]);
  return { open, setOpen, ref };
}

function AvatarFace() {
  const { me } = useCabinet();
  const photo = photoUrl(me);
  const [failed, setFailed] = useState<string | null>(null);
  return (
    <>
      <Icon name="user" size={20} />
      {photo && failed !== photo ? <img className="cb-ava-img" src={photo} alt="" decoding="async" onError={() => setFailed(photo)} /> : null}
    </>
  );
}

function useCarryEntry(): boolean {
  return showEntry(useCarryover().state);
}

function ProfileMenu({ onClose }: { onClose: () => void }) {
  const { logout, nextLang, switchLang } = useCabinet();
  const carry = useCarryEntry();
  return (
    <div className="cb-pop" role="menu">
      <Link to="/cabinet/payments" role="menuitem" className="cb-pop-item plain hov" onClick={onClose}>
        <Icon name="receipt" size={18} />
        {t('История оплат')}
      </Link>
      <Link to="/cabinet/security" role="menuitem" className="cb-pop-item plain hov" onClick={onClose}>
        <Icon name="sliders" size={18} />
        {t('Безопасность')}
      </Link>
      {carry ? (
        <Link to={CARRY_PAGE} role="menuitem" className="cb-pop-item plain hov cb-carry-pop" onClick={onClose}>
          <Icon name="refresh" size={18} />
          {t('Перенести подписку')}
        </Link>
      ) : null}
      {nextLang ? (
        <button type="button" role="menuitem" className="cb-pop-item plain hov" lang={nextLang} onClick={() => switchLang(nextLang)}>
          <Icon name="globe" size={18} />
          {NATIVE[nextLang]}
        </button>
      ) : null}
      <button type="button" role="menuitem" className="cb-pop-item hov" onClick={() => void logout()}>
        <Icon name="logout" size={18} />
        {t('Выйти')}
      </button>
    </div>
  );
}

function Header() {
  const { me, site } = useCabinet();
  const money = clientMoney(site);
  const location = useLocation();
  const { open, setOpen, ref } = useProfile();
  const tab = currentTab(location.pathname);
  const tabs = useTabs();
  const answered = useAnswered();
  return (
    <header className="cb-head" data-part="header">
      <div className="cb-head-in">
        <Brand />
        <nav aria-label={t('Кабинет')} className="cb-tabs">
          {tabs.map((t) => (
            <Link key={t.key} to={t.to} className="cb-tab hov" aria-current={tab === t.key ? 'page' : undefined}>
              <TabLabel tab={t} answered={answered} />
            </Link>
          ))}
        </nav>
        <div className="cb-head-end">
          {site.client_access?.site_link ? (
            <a href="/" className="cb-tosite hov" aria-label={t('На сайт')} title={t('На сайт')}>
              <span className="cb-tosite-name">{t('На сайт')}</span>
              <span className="cb-tosite-icon">
                <Icon name="external" size={18} />
              </span>
            </a>
          ) : null}
          {me.balance_enabled !== false ? (
            <Link to="/cabinet/topup" className="cb-balance hov" aria-label={t('Баланс {amount}, пополнить', { amount: money(me.balance) })}>
              <span>{money(me.balance)}</span>
              <span className="cb-accent">{t('Пополнить')}</span>
            </Link>
          ) : me.balance.minor > 0 ? (
            <Link to="/cabinet/pay" className="cb-balance hov" aria-label={t('Остаток на балансе {amount}', { amount: money(me.balance) })}>
              <span>{money(me.balance)}</span>
            </Link>
          ) : null}
          <NewsBell className="cb-icon hov" size={20} />
          <ThemeButton className="cb-icon hov" />
          <div className="cb-prof" ref={ref}>
            <button type="button" className="cb-ava" aria-label={t('Профиль')} aria-expanded={open} onClick={() => setOpen((v) => !v)} style={{ background: avatarColor(me.client.id) }}>
              <AvatarFace />
            </button>
            {open ? <ProfileMenu onClose={() => setOpen(false)} /> : null}
          </div>
        </div>
      </div>
    </header>
  );
}

function SideHeader() {
  const { me, site } = useCabinet();
  const money = clientMoney(site);
  const { pathname } = useLocation();
  const { open, setOpen, ref } = useProfile();
  const tab = currentTab(pathname);
  const tabs = useTabs();
  const list = useRef<HTMLElement>(null);
  useEffect(() => {
    const box = list.current;
    const current = box?.querySelector<HTMLElement>('[aria-current="page"]');
    if (box && current) {
      box.scrollTop = current.offsetTop - box.offsetTop - (box.clientHeight - current.offsetHeight) / 2;
    }
  }, [tab, tabs.length]);
  const answered = useAnswered();
  const topUp = me.balance_enabled !== false;
  return (
    <header className="cb-head" data-part="header">
      <Brand />
      <nav ref={list} aria-label={t('Кабинет')} className="cb-tabs">
        {tabs.map((item) => (
          <Link key={item.key} to={item.to} className="cb-tab hov" aria-current={tab === item.key ? 'page' : undefined}>
            <Icon name={item.icon} size={22} />
            <span className="cb-side-name">{tabName(item)}</span>
            <AnswerDot tab={item} answered={answered} />
          </Link>
        ))}
      </nav>
      <div className="cb-head-end">
        {site.client_access?.site_link ? (
          <a href="/" className="cb-tosite hov">
            <Icon name="external" size={22} />
            <span className="cb-side-name">{t('На сайт')}</span>
          </a>
        ) : null}
        {topUp || me.balance.minor > 0 ? (
          <Link
            to={topUp ? '/cabinet/topup' : '/cabinet/pay'}
            className="cb-balance hov"
            aria-label={topUp ? t('Баланс {amount}, пополнить', { amount: money(me.balance) }) : t('Остаток на балансе {amount}', { amount: money(me.balance) })}
            aria-current={pathname.startsWith('/cabinet/topup') ? 'page' : undefined}
          >
            <Icon name="wallet" size={22} />
            <span className="cb-side-name">
              <span>{money(me.balance)}</span>
              {topUp ? <span className="cb-accent">{t('Пополнить')}</span> : null}
            </span>
          </Link>
        ) : null}
        <NewsBell className="cb-icon hov" size={22} named />
        <ThemeButton className="cb-icon hov" named />
        <div className="cb-prof" ref={ref}>
          <button type="button" className="cb-prof-btn hov" aria-expanded={open} onClick={() => setOpen((v) => !v)}>
            <span className="cb-ava" style={{ background: avatarColor(me.client.id) }}>
              <AvatarFace />
            </span>
            <span className="cb-side-name">{t('Профиль')}</span>
          </button>
          {open ? <ProfileMenu onClose={() => setOpen(false)} /> : null}
        </div>
      </div>
    </header>
  );
}

function PhoneHeader({ icons }: { icons: boolean }) {
  const { me, site, news, logout, nextLang, switchLang } = useCabinet();
  const money = clientMoney(site);
  const location = useLocation();
  const [open, setOpen] = useState(false);
  useEffect(() => {
    setOpen(false);
  }, [location.pathname, location.hash]);
  const tab = currentTab(location.pathname);
  const tabs = useTabs();
  const answered = useAnswered();
  const carry = useCarryEntry();
  return (
    <header className="cb-phead" data-part="header">
      <Brand small />
      <span className="cb-grow" />
      {me.balance_enabled !== false || me.balance.minor > 0 ? (
        <Link
          to={me.balance_enabled !== false ? '/cabinet/topup' : '/cabinet/pay'}
          className="cb-chip"
          aria-label={me.balance_enabled !== false ? t('Баланс {amount}, пополнить', { amount: money(me.balance) }) : t('Остаток на балансе {amount}', { amount: money(me.balance) })}
        >
          <span>{money(me.balance)}</span>
        </Link>
      ) : null}
      {news ? <NewsBell className="cb-circ" size={20} /> : <ThemeButton className="cb-circ" />}
      <button type="button" className="cb-circ cb-menu-btn" aria-label={answered > 0 ? t('Меню, есть ответ поддержки') : t('Меню')} aria-expanded={open} onClick={() => setOpen((v) => !v)}>
        <Icon name={open ? 'close' : 'menu'} size={20} />
        {answered > 0 && !open ? <span className="cb-tabdot on-btn" aria-hidden="true" /> : null}
      </button>
      {open ? (
        <nav aria-label={t('Разделы кабинета')} className="cb-menu">
          {tabs.map((t) => (
            <Link
              key={t.key}
              to={t.to}
              className="cb-menu-item"
              aria-current={tab === t.key ? 'page' : undefined}
              onClick={() => setOpen(false)}
            >
              {icons ? <Icon name={t.icon} size={20} /> : null}
              <TabLabel tab={t} answered={answered} />
            </Link>
          ))}
          <Link to="/cabinet/payments" className="cb-menu-item" aria-current={location.pathname.startsWith('/cabinet/payments') ? 'page' : undefined}>
            {icons ? <Icon name="receipt" size={20} /> : null}
            {t('История оплат')}
          </Link>
          <Link to="/cabinet/security" className="cb-menu-item" aria-current={location.pathname.startsWith('/cabinet/security') ? 'page' : undefined}>
            {icons ? <Icon name="sliders" size={20} /> : null}
            {t('Безопасность')}
          </Link>
          {carry ? (
            <Link to={CARRY_PAGE} className="cb-menu-item" aria-current={location.pathname.startsWith(CARRY_PAGE) ? 'page' : undefined}>
              {icons ? <Icon name="refresh" size={20} /> : null}
              {t('Перенести подписку')}
            </Link>
          ) : null}
          {site.client_access?.site_link ? (
            <a href="/" className="cb-menu-item">
              {icons ? <Icon name="external" size={20} /> : null}
              {t('На сайт')}
            </a>
          ) : null}
          {news ? <ThemeButton className="cb-menu-item" item={icons ? 'icon' : 'text'} /> : null}
          {nextLang ? (
            <button type="button" className="cb-menu-item" lang={nextLang} onClick={() => switchLang(nextLang)}>
              {icons ? <Icon name="globe" size={20} /> : null}
              {NATIVE[nextLang]}
            </button>
          ) : null}
          <button type="button" className="cb-menu-item" onClick={() => void logout()}>
            {icons ? <Icon name="logout" size={20} /> : null}
            {t('Выйти')}
          </button>
        </nav>
      ) : null}
    </header>
  );
}

function Footer() {
  const { site } = useCabinet();
  const link = supportLink(site);
  return (
    <footer className="cb-foot" data-part="footer">
      {supportScreen(site) ? (
        <Link to="/cabinet/help">{t('Помощь')}</Link>
      ) : link ? (
        <a href={link} target="_blank" rel="noreferrer">
          {t('Помощь')}
        </a>
      ) : site.bot_username ? (
        <a href={`https://t.me/${site.bot_username}`} target="_blank" rel="noreferrer">
          {t('Помощь')}
        </a>
      ) : null}
      {(site.documents ?? []).map((doc) => (
        <a key={doc.url} href={doc.url} target="_blank" rel="noreferrer noopener">
          {documentTitle(doc)}
        </a>
      ))}
      <CookieLink />
    </footer>
  );
}

export function Card({ id, part, className, children, label }: { id?: string; part?: Part; className?: string; children: ReactNode; label?: string }) {
  return (
    <section id={id} data-part={part} aria-label={label} className={className ? `cb-card ${className}` : 'cb-card'}>
      {children}
    </section>
  );
}
