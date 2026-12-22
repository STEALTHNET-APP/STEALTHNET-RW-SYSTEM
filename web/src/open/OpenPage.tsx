import { lazy, Suspense, useCallback, useEffect, useRef, useState } from 'react';
import { guessConnectPlatform, local, PLATFORM_NAME, type LinkButton } from '../cabinet/connect';
import { api, ApiError } from '../lib/api';
import { appScheme } from '../lib/appScheme';
import { BrandMark } from '../lib/brand';
import { guessLang, locale, msg, siteLangs, t, useApplied, type Lang } from '../lib/i18n';
import { usePhone } from '../lib/media';
import { DEFAULT_SITE, useSite } from '../lib/site';
import { designOf, readStored, useSurface, useSystemTheme, type Theme } from '../lib/theme';
import { useThemeStyles } from '../lib/themeStyles';
import type { DevicePage } from './Guest';
import { pickApp, type PageApp, type PageApps, type Picked } from './pick';
import { sameVisit, takeVisit, watchStay, type KeyVisit, type Visit } from './visit';
import './open.css';

const guestPage = () => import('./Guest');
const Guest = lazy(guestPage);

type Opened = {
  name: string;
  link: string;
  subscription_url: string | null;
  install: LinkButton[];
  expires_in: number;
  locale: Lang;
};

type Connected = { locale: Lang; subscription_url: string; apps: PageApps };
type Chosen = Picked & { url: string };
type Answer = { kind: 'once'; view: Opened } | { kind: 'lasting'; chosen: Chosen } | { kind: 'device'; page: DevicePage };

type Failure = { text: string; again: boolean; title?: string; resend?: boolean };

const NO_LINK: Failure = { text: msg('Откройте «Подключение» в мини-приложении и нажмите кнопку ещё раз.'), again: false };
const EXPIRED: Failure = { text: msg('Ссылка устарела. Вернитесь в Telegram и нажмите кнопку ещё раз.'), again: false };
const VPN_DOWN = msg('Сервис VPN сейчас недоступен. Попробуйте через несколько минут.');

const TEXTS: Record<string, string> = {
  'app_link.expired': EXPIRED.text,
  'connect_link.expired': msg('Ссылка устарела. Получите новую в боте или в кабинете.'),
  'app_link.taken': msg('Эту ссылку уже открыли в другом окне. Вернитесь в Telegram и нажмите кнопку ещё раз.'),
  'app_link.no_app': msg('Эту кнопку убрали. Вернитесь в Telegram и откройте «Подключение» заново.'),
  'app_link.not_ready': msg('Подписка ещё не готова: ссылка появится, когда она заработает.'),
};

function deviceFailure(err: unknown): Failure {
  if (err instanceof ApiError && err.code === 'device_link.expired') {
    return { title: msg('Ссылка не работает'), text: msg('Попросите новую у того, кто её прислал.'), again: false };
  }
  if (err instanceof ApiError && err.code === 'device_link.email_expired') {
    return { title: msg('Ссылка не работает'), text: msg('Ссылка из письма устарела. Получите ключ ещё раз.'), again: false, resend: true };
  }
  return { ...failure(err), title: msg('Страница не открылась') };
}

function failure(err: unknown): Failure {
  if (!(err instanceof ApiError)) {
    return { text: msg('Страница не загрузилась. Проверьте интернет и попробуйте ещё раз.'), again: true };
  }
  const text = TEXTS[err.code] ?? (err.code.startsWith('remnawave.') ? VPN_DOWN : err.message);
  return { text, again: err.status === 0 || err.status === 429 || err.status >= 500 || err.code === 'app_link.not_ready' };
}

function clock(at: number): string {
  return new Date(at).toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' });
}

async function ask(visit: Visit): Promise<{ answer: Answer | null; locale: Lang }> {
  if ('token' in visit) {
    const view = await api<Opened>('/api/public/app-link', { method: 'POST', body: visit });
    return { answer: appScheme(view.link) ? { kind: 'once', view } : null, locale: view.locale };
  }
  if ('device' in visit) {
    const page = await guestPage().then((guest) => guest.askDevice(visit.device));
    return { answer: { kind: 'device', page }, locale: page.locale };
  }
  const { key, app, platform }: KeyVisit = visit;
  const page = await api<Connected>('/api/public/connect-link', { method: 'POST', body: { key } });
  const picked = pickApp(page.apps, app, platform, guessConnectPlatform());
  return { answer: { kind: 'lasting', chosen: { ...picked, url: page.subscription_url } }, locale: page.locale };
}

function useOpened() {
  const [visit, setVisit] = useState<Visit | null>(() => takeVisit(window));
  const [view, setView] = useState<Answer | null>(null);
  const [failed, setFailed] = useState<Failure | null>(visit ? null : NO_LINK);
  const [account, setAccount] = useState<Lang | null>(null);
  const [round, setRound] = useState(0);

  useEffect(() => {
    const onHash = () => {
      const next = takeVisit(window);
      if (next) {
        setVisit((known) => (sameVisit(known, next) ? known : next));
      }
    };
    window.addEventListener('hashchange', onHash);
    return () => window.removeEventListener('hashchange', onHash);
  }, []);

  useEffect(() => {
    if (!visit) {
      return;
    }
    let gone = false;
    setView((known) => (known?.kind === 'device' && 'device' in visit ? known : null));
    setFailed(null);
    ask(visit)
      .then(({ answer, locale: own }) => {
        if (!gone) {
          if (answer) {
            setAccount(own);
            setView(answer);
          } else {
            setFailed(NO_LINK);
          }
        }
      })
      .catch((err) => {
        if (!gone) {
          setView(null);
          setFailed('device' in visit ? deviceFailure(err) : failure(err));
        }
      });
    return () => {
      gone = true;
    };
  }, [visit, round]);

  useEffect(() => {
    if (view?.kind !== 'once') {
      return;
    }
    const timer = window.setTimeout(() => {
      setView(null);
      setFailed(EXPIRED);
    }, view.view.expires_in * 1000);
    return () => window.clearTimeout(timer);
  }, [view]);

  const again = useCallback(() => setRound((n) => n + 1), []);
  return { view, failed, account, again };
}

function Copy({ url, main }: { url: string; main?: boolean }) {
  const [state, setState] = useState<'idle' | 'done' | 'failed'>('idle');
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(url);
      setState('done');
      window.setTimeout(() => setState('idle'), 2000);
    } catch {
      setState('failed');
    }
  };
  return (
    <>
      <button type="button" className={main ? 'oa-btn' : 'oa-btn line'} onClick={() => void copy()}>
        {state === 'done' ? t('Скопировано') : t('Скопировать ссылку')}
      </button>
      {state === 'failed' ? (
        <p className="oa-sub" role="alert">
          {t('Браузер не дал скопировать: выделите ссылку вручную')}
          <span className="oa-url mono">{url}</span>
        </p>
      ) : null}
    </>
  );
}

function useLaunch(link: string | null) {
  const [stayed, setStayed] = useState(false);
  const started = useRef(false);
  const stop = useRef<(() => void) | null>(null);

  const watch = useCallback(() => {
    stop.current?.();
    setStayed(false);
    stop.current = watchStay(window, () => setStayed(true));
  }, []);

  useEffect(() => {
    if (!link) {
      return;
    }
    if (!started.current) {
      started.current = true;
      window.location.href = link;
    }
    watch();
    return () => stop.current?.();
  }, [link, watch]);

  return { stayed, watch };
}

function Stores({ list }: { list: LinkButton[] }) {
  return (
    <>
      {list.map((button) => (
        <a key={`${button.url}-${local(button.label)}`} className="oa-btn line" href={button.url} target="_blank" rel="noreferrer">
          {local(button.label)}
        </a>
      ))}
    </>
  );
}

function AppRow({ app, main }: { app: PageApp; main: boolean }) {
  return (
    <div className="oa-app">
      <span className="oa-app-name">
        {app.icon ? <img src={app.icon} alt="" width={28} height={28} /> : null}
        {app.name}
      </span>
      {app.link ? (
        <a className={main ? 'oa-btn' : 'oa-btn line'} href={app.link}>
          {t('Открыть {app}', { app: app.name })}
        </a>
      ) : null}
      <Stores list={app.install} />
    </div>
  );
}

function Lasting({ chosen }: { chosen: Chosen }) {
  const { app, here, list, platform, url } = chosen;
  const link = app?.link ?? null;
  const auto = link && appScheme(link) ? link : null;
  const { stayed, watch } = useLaunch(auto);
  const others = app && here ? [] : list.filter((item) => item !== app);
  const named = { app: app?.name ?? '' };
  const device = platform ? PLATFORM_NAME[platform] : null;
  const forDevice = device ? t('Приложения для {device}', { device }) : t('Все приложения');
  return (
    <>
      {app ? (
        <section className="oa-card" aria-live="polite">
          <h1 className="oa-title">{auto ? (stayed ? t('Не открылось?') : t('Открываем {app}', named)) : link ? t('Откройте {app}', named) : t('Добавьте ссылку в {app}', named)}</h1>
          <p className="oa-sub two">
            {auto
              ? stayed
                ? t('Нажмите «Открыть {app}» ещё раз или скопируйте ссылку.', named)
                : t('Разрешите открыть приложение, если браузер спросит.')
              : link
                ? t('Подписка добавится в приложение сама.')
                : t('Скопируйте ссылку и вставьте её в приложении.')}
          </p>
          {link ? (
            <a className="oa-btn" href={link} onClick={auto ? watch : undefined}>
              {t('Открыть {app}', named)}
            </a>
          ) : null}
          <Copy url={url} main={!link} />
          {here && app.install.length ? (
            <>
              <p className="oa-sub">{t('Приложение ещё не установлено? Установите его и вернитесь сюда.')}</p>
              <Stores list={app.install} />
            </>
          ) : null}
        </section>
      ) : null}
      {others.length ? (
        <section className="oa-card">
          {app ? <h2 className="oa-title small">{forDevice}</h2> : <h1 className="oa-title">{t('Выберите приложение')}</h1>}
          {app ? null : <p className="oa-sub">{t('Установите приложение и нажмите «Открыть»: подписка добавится сама.')}</p>}
          {others.map((item) => (
            <AppRow key={`${item.id}-${item.link ?? ''}`} app={item} main={!app} />
          ))}
          {app ? null : <Copy url={url} />}
        </section>
      ) : app ? null : (
        <section className="oa-card">
          <h1 className="oa-title">{t('Ссылка подписки')}</h1>
          <p className="oa-sub">{t('Скопируйте ссылку и вставьте её в приложении.')}</p>
          <Copy url={url} main />
        </section>
      )}
    </>
  );
}

function Launch({ view }: { view: Opened }) {
  const [until] = useState(() => Date.now() + view.expires_in * 1000);
  const { stayed, watch } = useLaunch(view.link);
  const named = { app: view.name };
  const help = view.subscription_url ? t('Нажмите «Открыть {app}» ещё раз или скопируйте ссылку.', named) : t('Нажмите «Открыть {app}» ещё раз.', named);
  return (
    <>
      <section className="oa-card" aria-live="polite">
        <h1 className="oa-title">{stayed ? t('Не открылось?') : t('Открываем {app}', named)}</h1>
        <p className="oa-sub two">{stayed ? help : t('Разрешите открыть приложение, если браузер спросит.')}</p>
        <a className="oa-btn" href={view.link} onClick={watch}>
          {t('Открыть {app}', named)}
        </a>
        {view.subscription_url ? <Copy url={view.subscription_url} /> : null}
        {stayed && view.install.length ? (
          <>
            <p className="oa-sub">{t('Приложение ещё не установлено? Установите его и вернитесь сюда.')}</p>
            <Stores list={view.install} />
          </>
        ) : null}
      </section>
      <p className="oa-note">{t('Страница работает до {time} и только в этом браузере.', { time: clock(until) })}</p>
    </>
  );
}

export function OpenPage() {
  const loadedSite = useSite();
  const site = loadedSite ?? DEFAULT_SITE;
  const system = useSystemTheme();
  const phone = usePhone();
  const choice = site.appearance.client_theme;
  const stored = readStored('sn.client.theme');
  const personal: Theme | null = stored === 'dark' || stored === 'light' ? stored : null;
  const theme: Theme = choice === 'dark' || choice === 'light' ? choice : (personal ?? system);
  useSurface(phone ? 'cabinet-phone' : 'cabinet', theme, designOf(site.appearance.client));
  const themed = useThemeStyles('connect');
  const { view, failed, account, again } = useOpened();
  const wanted = account && siteLangs(loadedSite).includes(account) ? account : loadedSite ? guessLang(loadedSite) : null;
  const ready = useApplied(loadedSite && (view || failed) ? wanted : null);
  const bot = site.bot_username ? `https://t.me/${site.bot_username.replace(/^@/, '')}` : null;

  if (!loadedSite || !themed) {
    return <main className="oa" aria-busy="true" />;
  }
  if (ready && view?.kind === 'device') {
    return (
      <Suspense fallback={<main className="oa" aria-busy="true" />}>
        <Guest page={view.page} site={site} phone={phone} onAgain={again} />
      </Suspense>
    );
  }
  return (
    <main className="oa" aria-busy={!ready}>
      <div className="oa-box">
        <div className="oa-brand">
          <BrandMark name={site.brand_name} logo={site.logo_url} className="oa-mark" />
          <span>{site.brand_name.toUpperCase()}</span>
        </div>
        {ready && view?.kind === 'once' ? <Launch key={view.view.link} view={view.view} /> : null}
        {ready && view?.kind === 'lasting' ? <Lasting key={`${view.chosen.url} ${view.chosen.app?.link ?? ''}`} chosen={view.chosen} /> : null}
        {ready && failed ? (
          <section className="oa-card">
            <h1 className="oa-title">{t(failed.title ?? msg('Приложение не открылось'))}</h1>
            <p className="oa-sub" role="alert">
              {t(failed.text)}
            </p>
            {failed.again ? (
              <button type="button" className="oa-btn" onClick={again}>
                {t('Повторить')}
              </button>
            ) : failed.resend ? (
              <a className="oa-btn" href="/buy/resend">
                {t('Получить ключ ещё раз')}
              </a>
            ) : bot && !failed.title ? (
              <a className="oa-btn" href={bot}>
                {t('Вернуться в бот')}
              </a>
            ) : null}
          </section>
        ) : null}
      </div>
    </main>
  );
}
