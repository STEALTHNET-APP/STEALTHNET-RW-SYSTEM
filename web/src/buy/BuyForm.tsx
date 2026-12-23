import { Fragment, useEffect, useState, type FormEvent } from 'react';
import { Link } from 'react-router';
import { usePaymentConsent } from '../cabinet/Consent';
import { api, ApiError } from '../lib/api';
import { Captcha } from '../lib/captcha';
import { documentTitle, documentUrl } from '../lib/documents';
import { count, money, periodLabel } from '../lib/format';
import { t } from '../lib/i18n';
import { methodKey } from '../lib/methods';
import { PayIcon } from '../lib/PayIcon';
import { PHONE_HINT, PHONE_LABEL, usePayerPhone } from '../lib/payerPhone';
import { storedReferral } from '../lib/referral';
import type { Site } from '../lib/types';
import { storedUtm } from '../lib/utm';
import { buyPath, emailFix, type BuyPick, type BuyQuote } from './model';
import { useHuman } from './useHuman';
import './buy.css';

const GB = 1024 ** 3;

function cart(pick: BuyPick, promo: string | null) {
  return { tariff_id: pick.tariff, period_id: pick.period, ...(promo ? { promo_code: promo } : {}) };
}

function invited() {
  const referral = storedReferral();
  return referral ? { referral } : {};
}

export function BuyForm({ site, pick, headingId }: { site: Site; pick: BuyPick; headingId: string }) {
  const [quote, setQuote] = useState<BuyQuote | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [turn, setTurn] = useState(0);
  const [email, setEmail] = useState('');
  const [emailError, setEmailError] = useState<string | null>(null);
  const [method, setMethod] = useState<string | null>(null);
  const [promoOpen, setPromoOpen] = useState(false);
  const [promo, setPromo] = useState('');
  const [promoError, setPromoError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const consent = usePaymentConsent(site);
  const payer = usePayerPhone();
  const human = useHuman(site);

  useEffect(() => {
    let gone = false;
    setFailed(null);
    api<BuyQuote>('/api/public/buy/quote', { method: 'POST', body: { ...cart(pick, null), ...invited() } })
      .then((next) => !gone && setQuote(next))
      .catch((err: unknown) => !gone && setFailed(err instanceof ApiError ? err.message : t('Страница не загрузилась. Проверьте интернет и попробуйте ещё раз.')));
    return () => {
      gone = true;
    };
  }, [pick.tariff, pick.period, turn]);

  if (!quote) {
    return failed ? (
      <div className="by-col">
        <p className="by-error" role="alert">
          {failed}
        </p>
        <button type="button" className="by-btn line" onClick={() => setTurn((n) => n + 1)}>
          {t('Повторить')}
        </button>
      </div>
    ) : (
      <p className="by-muted" aria-busy="true">
        {t('Загружаем…')}
      </p>
    );
  }

  const chosen = quote.methods.find((m) => methodKey(m) === method) ?? quote.methods[0] ?? null;
  const fix = emailFix(email);
  const documents = site.documents ?? [];
  const limit = quote.traffic.limit_bytes;
  const spec = [count(quote.devices, 'устройство', 'устройства', 'устройств'), limit ? t('трафик {n} ГБ', { n: Math.round(limit / GB) }) : t('трафик без ограничений')].join(', ');

  const applyPromo = async () => {
    const code = promo.trim();
    if (busy || (!code && !quote.promo_code)) {
      return;
    }
    setBusy(true);
    setPromoError(null);
    try {
      setQuote(await api<BuyQuote>('/api/public/buy/quote', { method: 'POST', body: { ...cart(pick, code || null), ...invited(), ...human.body } }));
    } catch (err) {
      setPromoError(human.refused(err) ? t('Пройдите проверку ниже и повторите') : err instanceof ApiError ? err.message : t('Промокод не применился'));
    } finally {
      setBusy(false);
    }
  };

  const pay = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || !chosen) {
      return;
    }
    setError(null);
    if (!/^\S+@\S+\.\S+$/.test(email.trim())) {
      setEmailError(t('Укажите почту: на неё придёт ключ'));
      document.getElementById('by-email')?.focus();
      return;
    }
    const phone = payer.take(chosen);
    if (phone === false) {
      document.getElementById('by-phone')?.focus();
      return;
    }
    const accepted = consent.take();
    if (accepted === false) {
      return;
    }
    setBusy(true);
    try {
      const started = await api<{ order_id: string; pay_url: string }>('/api/public/buy', {
        method: 'POST',
        body: {
          ...cart(pick, quote.promo_code),
          email: email.trim(),
          provider: chosen.provider,
          method: chosen.method ?? undefined,
          phone: phone ?? undefined,
          accepted,
          consent: site.signup_consent ?? undefined,
          utm: storedUtm() ?? undefined,
          referral: storedReferral() ?? undefined,
          ...human.body,
        },
      });
      window.location.assign(started.pay_url);
    } catch (err) {
      setBusy(false);
      if (consent.refused(err) || payer.refused(err)) {
        return;
      }
      if (err instanceof ApiError && err.code === 'guest_buy.email') {
        setEmailError(err.message);
        return;
      }
      setError(human.refused(err) ? t('Пройдите проверку, и оплата откроется') : err instanceof ApiError ? err.message : t('Оплата не открылась. Попробуйте ещё раз.'));
    }
  };

  return (
    <form className="by-col wide" onSubmit={(event) => void pay(event)} noValidate aria-labelledby={headingId}>
      <div className="by-sum">
        <div>
          <strong>
            {quote.tariff}, {periodLabel(quote.days)}
          </strong>
          <span className="by-muted">{spec}</span>
        </div>
        <span className="by-price num">
          {quote.total.minor !== quote.price.minor ? <s>{money(quote.price)}</s> : null}
          {money(quote.total)}
        </span>
      </div>
      {quote.invitation ? (
        <p className="by-muted">
          {t('По приглашению новым клиентам скидка {percent}%.', { percent: quote.invitation.percent })}{' '}
          <Link className="by-link" to={buyPath(pick, false)}>
            {t('Зарегистрируйтесь')}
          </Link>
          {t(', и цена станет {price}.', { price: money(quote.invitation.total) })}
        </p>
      ) : null}
      <div className="by-field">
        <label htmlFor="by-email">{t('Почта')}</label>
        <input
          id="by-email"
          className="by-input"
          type="email"
          inputMode="email"
          autoComplete="email"
          autoCapitalize="none"
          spellCheck={false}
          value={email}
          aria-invalid={emailError !== null}
          aria-describedby="by-email-hint"
          onChange={(event) => {
            setEmail(event.target.value);
            setEmailError(null);
          }}
        />
        <span id="by-email-hint" className={emailError ? 'by-error' : 'by-muted'} role={emailError ? 'alert' : undefined}>
          {emailError ?? t('Сюда придут ключ подписки и вход в кабинет.')}
        </span>
        {fix ? (
          <button type="button" className="by-link" onClick={() => setEmail(fix)}>
            {t('Исправить на {email}', { email: fix })}
          </button>
        ) : null}
      </div>
      <div className="by-field">
        <span id="by-ways" className="by-label">
          {t('Способ оплаты')}
        </span>
        {quote.methods.length ? (
          <div role="radiogroup" aria-labelledby="by-ways" className="by-ways">
            {quote.methods.map((m) => (
              <label key={methodKey(m)} className="by-way">
                <PayIcon of={m} currency={site.currency} />
                <span>{m.title}</span>
                <input type="radio" name="by-way" checked={chosen === m} onChange={() => setMethod(methodKey(m))} />
              </label>
            ))}
          </div>
        ) : (
          <p className="by-muted">{t('Здесь пока нет способов оплаты. Напишите в поддержку — подскажем, как оплатить.')}</p>
        )}
      </div>
      {payer.asks(chosen) ? (
        <div className="by-field">
          <label htmlFor="by-phone">{t(PHONE_LABEL)}</label>
          <input
            id="by-phone"
            className="by-input"
            type="tel"
            inputMode="tel"
            autoComplete="tel"
            placeholder="+7 900 000-00-00"
            maxLength={32}
            value={payer.phone}
            disabled={busy}
            aria-invalid={payer.error !== null}
            aria-describedby="by-phone-hint"
            onChange={(event) => payer.change(event.target.value)}
          />
          <span id="by-phone-hint" className={payer.error ? 'by-error' : 'by-muted'} role={payer.error ? 'alert' : undefined}>
            {payer.error ?? t(PHONE_HINT)}
          </span>
        </div>
      ) : null}
      {promoOpen ? (
        <div className="by-field">
          <label htmlFor="by-promo">{t('Промокод')}</label>
          <span className="by-line">
            <input
              id="by-promo"
              className="by-input"
              autoComplete="off"
              autoCapitalize="characters"
              value={promo}
              aria-invalid={promoError !== null}
              onChange={(event) => {
                setPromo(event.target.value);
                setPromoError(null);
              }}
              onKeyDown={(event) => {
                if (event.key === 'Enter') {
                  event.preventDefault();
                  void applyPromo();
                }
              }}
            />
            <button type="button" className="by-btn line auto" onClick={() => void applyPromo()} disabled={busy}>
              {t('Применить')}
            </button>
          </span>
          {promoError ? (
            <span className="by-error" role="alert">
              {promoError}
            </span>
          ) : null}
        </div>
      ) : null}
      {consent.tick(busy)}
      {human.widget ? <Captcha widget={human.widget} round={human.round} onToken={human.setToken} onExpire={() => human.setToken(null)} /> : null}
      {error ? (
        <p className="by-error" role="alert">
          {error}
        </p>
      ) : null}
      <button type="submit" className="by-btn" disabled={busy || !chosen || !human.ready}>
        {busy ? t('Открываем оплату…') : t('Оплатить {price}', { price: money(quote.total) })}
      </button>
      <div className="by-acts">
        {promoOpen ? null : (
          <button type="button" className="by-link" onClick={() => setPromoOpen(true)}>
            {t('Ввести промокод')}
          </button>
        )}
        <Link className="by-link" to={buyPath(pick, false)}>
          {t('Уже есть аккаунт')}
        </Link>
      </div>
      {documents.length ? (
        <p className="by-muted">
          {t('Нажимая «Оплатить», вы принимаете документы:')}{' '}
          {documents.map((doc, index) => (
            <Fragment key={doc.url}>
              {index ? ', ' : ''}
              <a href={documentUrl(doc)} target="_blank" rel="noreferrer">
                {documentTitle(doc)}
              </a>
            </Fragment>
          ))}
        </p>
      ) : null}
    </form>
  );
}
