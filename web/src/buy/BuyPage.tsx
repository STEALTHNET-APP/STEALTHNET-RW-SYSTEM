import { useEffect, useState, type FormEvent, type ReactNode } from 'react';
import { Link, Navigate, useLocation, useParams } from 'react-router';
import { api, ApiError } from '../lib/api';
import { BrandMark } from '../lib/brand';
import { Captcha } from '../lib/captcha';
import { guessLang, t, useApplied } from '../lib/i18n';
import { usePhone } from '../lib/media';
import { showTitle, useSite } from '../lib/site';
import { designOf, readStored, useSurface, useSystemTheme, type Theme } from '../lib/theme';
import type { Site } from '../lib/types';
import { BuyForm } from './BuyForm';
import { buyPath, emailFix, ENTERED_KEY, enterToken, pickFrom } from './model';
import { OrderView } from './OrderView';
import { useHuman } from './useHuman';
import './buy.css';

function Frame({ title, wide, children }: { title: () => string; wide?: boolean; children: (site: Site) => ReactNode }) {
  const site = useSite();
  const system = useSystemTheme();
  const phone = usePhone();
  const choice = site?.appearance.client_theme;
  const stored = readStored('sn.client.theme') ?? readStored('sn.site.theme');
  const personal: Theme | null = stored === 'dark' || stored === 'light' ? stored : null;
  const theme: Theme = choice === 'dark' || choice === 'light' ? choice : (personal ?? system);
  useSurface(phone ? 'cabinet-phone' : 'cabinet', theme, designOf(site?.appearance.client ?? 'accent'));
  const ready = useApplied(site ? guessLang(site) : null);
  useEffect(() => {
    if (ready) {
      showTitle(site, (known) => `${title()} — ${known.brand_name}`);
    }
  }, [ready, site, title]);
  if (!site || !ready) {
    return <main className="by by-page" aria-busy="true" />;
  }
  return (
    <main className="by by-page">
      <div className={wide ? 'by-box wide' : 'by-box'}>
        <Link to="/" className="by-brand">
          <BrandMark name={site.brand_name} logo={site.logo_url} className="by-mark" />
          <span>{site.brand_name}</span>
        </Link>
        <section className="by-card">{children(site)}</section>
      </div>
    </main>
  );
}

const buyTitle = () => t('Оформление подписки');
const orderTitle = () => t('Ваш заказ');
const resendTitle = () => t('Получить ключ ещё раз');
const enterTitle = () => t('Вход в кабинет');

export function BuyPage() {
  const { search } = useLocation();
  const pick = pickFrom(search);
  const [member, setMember] = useState<boolean | null>(null);
  useEffect(() => {
    api('/api/client/me')
      .then(() => setMember(true))
      .catch(() => setMember(false));
  }, []);
  if (!pick) {
    return <Navigate to="/#plans" replace />;
  }
  if (member) {
    return <Navigate to={buyPath(pick, false)} replace />;
  }
  return (
    <Frame title={buyTitle}>
      {(site) =>
        site.client_access?.guest_buy === true ? (
          <>
            <h1 id="by-title">{t('Оформление подписки')}</h1>
            {member === null ? null : <BuyForm site={site} pick={pick} headingId="by-title" />}
          </>
        ) : (
          <Navigate to={buyPath(pick, false)} replace />
        )
      }
    </Frame>
  );
}

export function OrderPage() {
  const { id = '' } = useParams();
  return (
    <Frame title={orderTitle} wide>
      {(site) => <OrderView site={site} id={id} />}
    </Frame>
  );
}

function ResendForm({ site }: { site: Site }) {
  const [email, setEmail] = useState('');
  const [sent, setSent] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const human = useHuman(site);
  const fix = emailFix(email);
  const send = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    setSent(false);
    try {
      await api('/api/public/buy/resend', { method: 'POST', body: { email: email.trim(), ...human.body } });
      setSent(true);
    } catch (err) {
      setError(human.refused(err) ? t('Пройдите проверку и отправьте ещё раз') : err instanceof ApiError ? err.message : t('Письмо не отправилось. Попробуйте ещё раз.'));
    } finally {
      setBusy(false);
    }
  };
  return (
    <form className="by-col" onSubmit={(event) => void send(event)} noValidate>
      <h1>{t('Получить ключ ещё раз')}</h1>
      <div className="by-field">
        <label htmlFor="by-resend">{t('Почта, указанная при покупке')}</label>
        <input id="by-resend" className="by-input" type="email" autoComplete="email" value={email} aria-invalid={error !== null} onChange={(event) => setEmail(event.target.value)} />
        {fix ? (
          <button type="button" className="by-link" onClick={() => setEmail(fix)}>
            {t('Исправить на {email}', { email: fix })}
          </button>
        ) : null}
      </div>
      {human.widget ? <Captcha widget={human.widget} round={human.round} onToken={human.setToken} onExpire={() => human.setToken(null)} /> : null}
      {error ? (
        <p className="by-error" role="alert">
          {error}
        </p>
      ) : null}
      <button type="submit" className="by-btn" disabled={busy || !email.trim() || !human.ready}>
        {busy ? t('Отправляем…') : t('Отправить письмо')}
      </button>
      {sent ? (
        <div className="by-sent" role="status">
          <p className="by-soft">{t('Если на эту почту есть покупка, которой ещё нет в кабинете, письмо придёт в течение нескольких минут. Проверьте папку «Спам».')}</p>
          <p className="by-soft">{t('Если вы уже входили по письму или добавили покупку в кабинет, письма не будет: ключ в кабинете.')}</p>
          <Link className="by-link" to="/cabinet">
            {t('Войти в кабинет')}
          </Link>
        </div>
      ) : null}
      <p className="by-muted">
        {t('Ошиблись в адресе? Напишите в поддержку, понадобятся время и сумма оплаты.')}{' '}
        {site.support_url ? (
          <a href={site.support_url} target="_blank" rel="noreferrer">
            {t('Поддержка')}
          </a>
        ) : null}
      </p>
    </form>
  );
}

export function ResendPage() {
  return <Frame title={resendTitle}>{(site) => <ResendForm site={site} />}</Frame>;
}

function takeToken(): string | null {
  const token = enterToken(window.location.hash);
  if (window.location.hash) {
    window.history.replaceState(window.history.state, '', window.location.pathname);
  }
  return token;
}

let held: string | null = null;

function EnterForm() {
  const [token] = useState(() => {
    held = takeToken() ?? held;
    return held;
  });
  const [busy, setBusy] = useState(false);
  const [known, setKnown] = useState(false);
  const [error, setError] = useState<string | null>(token ? null : t('Откройте ссылку из письма целиком или получите письмо ещё раз.'));
  const enter = async () => {
    setBusy(true);
    setError(null);
    try {
      const answer = await api<{ known: boolean }>('/api/public/buy/enter', { method: 'POST', body: { token } });
      if (!answer.known) {
        try {
          window.sessionStorage.setItem(ENTERED_KEY, '1');
        } catch {
          window.location.replace('/cabinet');
          return;
        }
        window.location.replace('/cabinet');
        return;
      }
      setKnown(true);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : t('Войти не получилось. Попробуйте ещё раз.'));
    }
    setBusy(false);
  };
  if (known) {
    return (
      <div className="by-col">
        <h1>{t('У этой почты уже есть кабинет')}</h1>
        <p className="by-soft">{t('Войдите как обычно, и кабинет предложит добавить покупку.')}</p>
        <Link className="by-btn" to="/cabinet">
          {t('Войти')}
        </Link>
      </div>
    );
  }
  return (
    <div className="by-col">
      <h1>{t('Вход в кабинет')}</h1>
      {error ? (
        <p className="by-soft" role="alert">
          {error}
        </p>
      ) : (
        <p className="by-soft">{t('В кабинете — подписка, устройства и продление. Ссылка срабатывает один раз.')}</p>
      )}
      {token ? (
        <button type="button" className="by-btn" disabled={busy} onClick={() => void enter()}>
          {busy ? t('Входим…') : t('Войти в кабинет')}
        </button>
      ) : null}
      {error ? (
        <Link className="by-link" to="/buy/resend">
          {t('Получить ключ ещё раз')}
        </Link>
      ) : null}
    </div>
  );
}

export function EnterPage() {
  return <Frame title={enterTitle}>{() => <EnterForm />}</Frame>;
}
