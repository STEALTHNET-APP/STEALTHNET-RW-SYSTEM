import { useCallback, useEffect, useRef, useState } from 'react';
import { useSearchParams } from 'react-router';
import { api } from '../lib/api';
import { MINUS } from '../lib/format';
import { t } from '../lib/i18n';
import { methodKey } from '../lib/methods';
import { PayIcon } from '../lib/PayIcon';
import { defaultPeriod } from '../lib/offers';
import { payTaken, stageOf } from '../lib/payWatch';
import { planWithTerm } from '../lib/planTerm';
import { promoCut, promoOf, promoQuoteNote, promoTitle } from '../lib/promo';
import { balanceShortfall, clientMoney } from '../cabinet/clientMoney';
import { CancelGift } from '../cabinet/CancelGift';
import type { ItemQuote, PayResult } from '../cabinet/extras';
import { codeDaysText, failText, firstTarget, giftItem, giftName, giftState, giftUntil, GIFTS, limitNote, planText, targetBody, term, type GiftOffers, type GiftTarget, type MyGift, type RedeemPreview, type Redeemed } from '../cabinet/gifting';
import { useGiftPromo } from '../cabinet/giftPromo';
import { periodGb, stars, termsTraffic, type QuoteLineView } from '../cabinet/model';
import { BackHead, useMini } from './MiniApp';
import { openExternal, webApp } from './telegram';
import { PayerPhone, usePayerPhone } from '../lib/payerPhone';
import { ReceiptEmail, useReceiptEmail } from '../lib/receiptEmail';
import { usePayWatch } from '../lib/usePayWatch';
import { usePlainPay } from '../lib/themeStyles';

function Redeem({ code, onClose, onRetry }: { code: string; onClose: () => void; onRetry: () => void }) {
  const { reload, site } = useMini();
  const [preview, setPreview] = useState<RedeemPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [target, setTarget] = useState<GiftTarget>('auto');
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<Redeemed | null>(null);

  useEffect(() => {
    let alive = true;
    api<RedeemPreview>(`${GIFTS}/preview`, { method: 'POST', body: targetBody(code, 'auto') })
      .then((p) => {
        if (alive) {
          setPreview(p);
          setTarget(firstTarget(p));
        }
      })
      .catch((err) => alive && setError(failText(err, t('Подарок не нашёлся'))));
    return () => {
      alive = false;
    };
  }, [code]);

  const activate = async () => {
    setBusy(true);
    setError(null);
    try {
      setDone(await api<Redeemed>(`${GIFTS}/redeem`, { method: 'POST', body: targetBody(code, target) }));
      window.setTimeout(() => void reload(), 2000);
    } catch (err) {
      setError(failText(err, t('Подарок не активировался')));
    } finally {
      setBusy(false);
    }
  };

  if (done) {
    return (
      <div className="mn-card mn-pad">
        <strong>{t('Подарок активирован')}</strong>
        <span className="mn-ink2">
          {t('Подписка «{name}» на {term} будет готова через минуту.', { name: done.gift.tariff, term: done.gift.term })}
        </span>
      </div>
    );
  }

  const choose = preview ? preview.multi && preview.choices.length > 0 && !preview.current : false;
  const plan = preview ? planText(preview, target) : null;

  return (
    <div className="mn-card mn-pad">
      <strong>{preview ? t('Подарок для вас') : t('Подарок')}</strong>
      {!preview && !error ? <span className="mn-muted">{t('Проверяем код…')}</span> : null}
      {preview ? (
        <span className="mn-ink2">
          {t('Подписка «{name}» на {term}.', { name: preview.gift.tariff, term: preview.gift.term })}
        </span>
      ) : null}
      {preview && limitNote(preview) ? <span className="mn-muted small">{limitNote(preview)}</span> : null}
      {preview && choose ? (
        <div role="radiogroup" aria-label={t('Куда зачесть подарок')} className="mn-terms">
          {preview.choices.map((c) => (
            <button key={c.subscription_id} type="button" role="radio" aria-checked={target === c.subscription_id} className="mn-term press" onClick={() => setTarget(c.subscription_id)}>
              <span className="mn-dot" aria-hidden="true" />
              <span className="mn-term-text">
                <strong>{c.tariff || c.number ? t('Продлить «{name}»', { name: giftName(c, site.appearance.subscription_names) }) : t('Продлить «подписку»')}</strong>
                {c.number ? <span className="mn-term-note">{giftUntil(c, site.appearance.subscription_names)}</span> : null}
              </span>
            </button>
          ))}
          {preview.new_allowed !== false ? (
            <button type="button" role="radio" aria-checked={target === 'new'} className="mn-term press" onClick={() => setTarget('new')}>
              <span className="mn-dot" aria-hidden="true" />
              <span className="mn-term-text">
                <strong>{t('Новая подписка')}</strong>
              </span>
            </button>
          ) : null}
        </div>
      ) : null}
      {plan && !choose ? <span className={`mn-tone ${plan.tone === 'warn' ? 'warn' : 'muted'}`}>{plan.text}</span> : null}
      {preview?.gift.own ? <span className="mn-muted small">{t('Это ваш подарок: после активации код другу уже не пригодится.')}</span> : null}
      {error ? <p className="mn-error">{error}</p> : null}
      {preview ? (
        <button type="button" className="mn-main sm press" onClick={() => void activate()} disabled={busy}>
          {busy ? t('Активируем…') : t('Активировать подарок')}
        </button>
      ) : null}
      <button type="button" className="mn-link press" onClick={preview ? onClose : onRetry} disabled={busy}>
        {preview ? t('Не сейчас') : t('Ввести другой код')}
      </button>
    </div>
  );
}

function CopyGift({ gift, className }: { gift: MyGift; className: string }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(gift.links.bot ?? gift.code);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  };
  return (
    <button type="button" className={`${className} press`} onClick={() => void copy()}>
      {copied ? t('Скопировано') : gift.links.bot ? t('Скопировать ссылку для друга') : t('Скопировать код')}
    </button>
  );
}

function Bought({ gift, onAgain }: { gift: MyGift | null; onAgain: () => void }) {
  return (
    <section className="mn-card mn-pad" aria-label={t('Подарок оплачен')}>
      <strong>{t('Подарок оплачен')}</strong>
      <span className="mn-ink2" role="status">
        {gift
          ? t('«{name}» на {term}. Отправьте другу код или ссылку, он активирует подарок в боте или в кабинете.', { name: gift.tariff_name, term: gift.term })
          : t('Код подарка придёт в чат с ботом и появится в «Моих подарках».')}
      </span>
      {gift ? (
        <>
          <strong className="mn-gift-big mono">{gift.code}</strong>
          <CopyGift key={gift.id} gift={gift} className="mn-main sm" />
        </>
      ) : null}
      <button type="button" className="mn-btn2 press" onClick={onAgain}>
        {t('Подарить ещё')}
      </button>
    </section>
  );
}

function Mine({ mine, onCanceled, onStale }: { mine: MyGift[]; onCanceled: (gift: MyGift) => void; onStale: () => void }) {
  const [note, setNote] = useState<string | null>(null);
  if (mine.length === 0) {
    return null;
  }
  return (
    <section aria-label={t('Мои подарки')} className="mn-gifts">
      <div className="mn-pay-head">
        <h2>{t('Мои подарки')}</h2>
      </div>
      {note ? (
        <p className="mn-note" role="status">
          {note}
        </p>
      ) : null}
      <div className="mn-card">
        {mine.map((g) => {
          const state = giftState(g);
          return (
            <div key={g.id} className="mn-gift">
              <span className="mn-gift-top">
                <strong>
                  {t('«{name}» на {term}', { name: g.tariff_name, term: g.term })}
                </strong>
                <span className="mono mn-gift-code">{g.code}</span>
              </span>
              <span className={`mn-tone ${state.tone}`}>{state.text}</span>
              {g.others_only && g.status === 'active' ? <span className="mn-muted small">{t('Активировать этот подарок сможет только другой человек.')}</span> : null}
              {g.status === 'active' ? <CopyGift gift={g} className="mn-link" /> : null}
              {g.refund ? (
                <CancelGift
                  gift={g}
                  refund={g.refund}
                  onCanceled={(gift, text) => {
                    setNote(text);
                    onCanceled(gift);
                  }}
                  onRefused={(text) => {
                    setNote(text);
                    onStale();
                  }}
                  mini
                />
              ) : null}
            </div>
          );
        })}
      </div>
    </section>
  );
}

export function MiniGifts() {
  usePlainPay();
  const { me, reload, site } = useMini();
  const money = clientMoney(site);
  const receipt = useReceiptEmail(me);
  const payer = usePayerPhone();
  const [params, setParams] = useSearchParams();
  const code = params.get('code');
  const [offers, setOffers] = useState<GiftOffers | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [mine, setMine] = useState<MyGift[]>([]);
  const [tariff, setTariff] = useState<number | null>(null);
  const [period, setPeriod] = useState<number | null>(null);
  const [quote, setQuote] = useState<ItemQuote | null>(null);
  const [method, setMethod] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [codeInput, setCodeInput] = useState('');
  const [codeOpen, setCodeOpen] = useState(false);
  const promo = useGiftPromo(me.promo_codes === true);
  const promoRefused = promo.refused;
  const [promoOpen, setPromoOpen] = useState(promo.code !== null);
  const separate = Boolean(code || codeOpen) && offers?.separate_redeem === true;
  const seq = useRef(0);

  const loadMine = useCallback(async () => setMine(await api<MyGift[]>(`${GIFTS}/mine`)), []);
  const settle = useCallback(async () => {
    await loadMine();
    await reload();
  }, [loadMine, reload]);
  const [payments, followPayment] = usePayWatch(settle);
  const [bills, setBills] = useState<string[]>([]);
  const stage = stageOf(payments, bills);
  const paid = payTaken(stage);
  const issued = stage === 'ready';

  useEffect(() => {
    api<GiftOffers>(`${GIFTS}/offers`)
      .then((o) => {
        setOffers(o);
        const first = o.offers[0];
        if (first) {
          setTariff(first.tariff.id);
          setPeriod(defaultPeriod(first.periods, o.featured)?.period_id ?? null);
        }
      })
      .catch((err) => setLoadError(failText(err, t('Подарки сейчас недоступны'))));
    loadMine().catch(() => undefined);
  }, [loadMine]);

  useEffect(() => {
    if (issued) {
      window.scrollTo(0, 0);
    }
  }, [issued]);

  const list = offers?.offers ?? [];
  const offer = list.find((o) => o.tariff.id === tariff) ?? null;
  const giftPromo = promoOf(offer?.periods);
  const periodOffer = offer?.periods.find((p) => p.period_id === period) ?? null;

  useEffect(() => {
    if (separate || !offer || !periodOffer) {
      setQuote(null);
      return;
    }
    const mine = ++seq.current;
    const timer = window.setTimeout(async () => {
      try {
        const q = await api<ItemQuote>('/api/client/items/quote', { method: 'POST', body: giftItem(offer.tariff.id, periodOffer.period_id, promo.code) });
        if (mine === seq.current) {
          setQuote(q);
          setError(null);
        }
      } catch (err) {
        if (mine === seq.current) {
          if (promoRefused(err)) {
            setPromoOpen(true);
            return;
          }
          setQuote(null);
          setError(failText(err, t('Сумма не посчиталась')));
        }
      }
    }, 150);
    return () => window.clearTimeout(timer);
  }, [separate, offer, periodOffer, promo.code, promoRefused]);

  const methods = quote?.methods ?? [];
  const chosen = methods.find((m) => methodKey(m) === method && !m.unavailable) ?? methods.find((m) => !m.unavailable) ?? null;
  const starsMode = chosen?.kind === 'stars';
  const inTelegramWallet = chosen?.provider === 'gram' && webApp() !== null;
  const q = quote?.quote ?? null;
  const totalText = starsMode && q?.stars ? stars(q.stars.total) : q ? money(q.total) : '';
  const lineText = (line: QuoteLineView) => (starsMode && line.stars !== null ? `${line.stars < 0 ? MINUS : ''}${stars(Math.abs(line.stars))}` : money(line.amount));
  const cuts = q ? q.lines.filter((line) => line.kind.type === 'promotion' || line.kind.type === 'adjustment') : [];
  const full = q?.lines.find((line) => line.kind.type === 'period') ?? null;
  const promoNote = promoQuoteNote(quote?.promotion);
  const promoShown = promo.code !== null || promo.error !== null || (offers?.promo === true && me.promo_codes === true);
  const balanceShort = methods.find((m) => m.kind === 'balance' && m.unavailable?.type === 'insufficient_balance');
  const problem = paid ? null : stage === 'failed' ? t('Оплата не прошла. Попробуйте ещё раз или выберите другой способ.') : error;
  const status = stage === 'late' ? t('Оплата принята. Код подарка появится здесь и придёт в чат с ботом, второй раз платить не нужно.') : paid ? t('Оплачено. Готовим код подарка…') : stage === 'failed' ? null : note;

  const again = () => {
    setBills([]);
    setNote(null);
  };

  const stale = () => void loadMine().catch(() => undefined);
  const canceled = (gift: MyGift) => {
    if (issued && gift.id === mine[0]?.id) {
      again();
    }
    stale();
    void reload();
  };

  const pay = async () => {
    if (!offer || !periodOffer || !chosen || paid) {
      return;
    }
    const email = receipt.take(chosen);
    const phone = payer.take(chosen);
    if (email === false || phone === false) {
      return;
    }
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const res = await api<PayResult>('/api/client/items/checkout', {
        method: 'POST',
        body: { email: email ?? undefined, phone: phone ?? undefined, no_receipt: receipt.declined(chosen) || undefined, item: giftItem(offer.tariff.id, periodOffer.period_id, promo.code), provider: chosen.provider, method: chosen.method ?? undefined },
      });
      setBills((ids) => [...ids, res.payment_id]);
      followPayment(res.payment_id, res.type === 'completed');
      if (res.type === 'redirect') {
        if (inTelegramWallet) {
          try {
            const sent = await api<{ chat_url: string }>(`/api/client/payments/${res.payment_id}/telegram`, { method: 'POST' });
            setNote(t('Счёт отправлен в чат с ботом. Нажмите там «Оплатить в Telegram». Код подарка придёт туда же.'));
            openExternal(sent.chat_url);
            return;
          } catch (err) {
            setError(failText(err, t('Счёт в чат не отправился, открываем другой кошелёк')));
          }
        }
        openExternal(res.pay_url);
        setNote(t('Оплата открылась в новом окне. Когда она пройдёт, код подарка появится здесь и придёт в чат с ботом.'));
        return;
      }
      void reload();
    } catch (err) {
      if (promo.refused(err)) {
        setPromoOpen(true);
      } else if (!receipt.refused(err) && !payer.refused(err)) {
        setError(failText(err, t('Оплата не началась')));
      }
    } finally {
      setBusy(false);
    }
  };

  const closeCode = () => {
    setCodeOpen(false);
    if (code) {
      setParams({}, { replace: separate });
    }
  };
  const retryCode = () => {
    setCodeInput('');
    setCodeOpen(true);
    setParams({}, { replace: true });
  };
  const redeem = code ? <Redeem key={code} code={code} onClose={closeCode} onRetry={separate ? retryCode : closeCode} /> : null;
  const form = codeOpen ? (
    <form
      className="mn-promo"
      onSubmit={(e) => {
        e.preventDefault();
        if (codeInput.trim()) {
          setParams({ code: codeInput.trim() });
          setCodeOpen(false);
        }
      }}
    >
      <input value={codeInput} onChange={(e) => setCodeInput(e.target.value.toUpperCase())} placeholder="ABCD-EFGH-JKLM" aria-label={t('Код подарка')} autoComplete="off" spellCheck={false} />
      <button type="submit" className="mn-btn2 press">
        {t('Активировать')}
      </button>
    </form>
  ) : null;

  if (separate) {
    return (
      <main className="mn-page">
        <BackHead title={t('Подарки')} onBack={closeCode} />
        {redeem ?? form}
      </main>
    );
  }

  if (loadError) {
    return (
      <main className="mn-page">
        <BackHead title={t('Подарки')} />
        <p className="mn-error">{loadError}</p>
      </main>
    );
  }

  if (issued) {
    return (
      <main className="mn-page">
        <BackHead title={t('Подарки')} />
        <Bought gift={mine[0] ?? null} onAgain={again} />
        {redeem}
        <Mine mine={mine} onCanceled={canceled} onStale={stale} />
      </main>
    );
  }

  return (
    <main className="mn-page plans">
      <BackHead title={t('Подарки')} />
      {redeem ?? form ?? (
        <button type="button" className="mn-link press mn-gift-has" onClick={() => setCodeOpen(true)}>
          {t('Есть код подарка?')}
        </button>
      )}

      <p className="mn-notes">
        <span>{t('Выберите тариф и срок, оплатите — и получите код. Друг активирует его в боте или в кабинете.')}</span>
        {offers ? <span>{codeDaysText(offers.code_days)}</span> : null}
      </p>

      {offers === null ? <p className="mn-muted">{t('Загружаем…')}</p> : null}
      {offers && list.length === 0 ? <p className="mn-muted">{t('Сейчас подарить подписку нельзя: нет тарифов для подарка.')}</p> : null}

      {list.length > 1 ? (
        <div role="group" aria-label={t('Тариф')} className={list.length > 3 ? 'mn-seg flow many' : 'mn-seg flow'}>
          {list.map((o) => (
            <button
              key={o.tariff.id}
              type="button"
              aria-pressed={tariff === o.tariff.id}
              onClick={() => {
                setTariff(o.tariff.id);
                const keep = o.periods.find((p) => p.months === periodOffer?.months) ?? defaultPeriod(o.periods, offers?.featured);
                setPeriod(keep?.period_id ?? null);
              }}
            >
              {o.tariff.name}
            </button>
          ))}
        </div>
      ) : null}

      {giftPromo ? <p className="mn-sale">{promoTitle(giftPromo)}</p> : null}
      {offer ? (
        <div role="radiogroup" aria-label={t('Срок')} className="mn-terms">
          {offer.periods.map((p) => (
            <button key={p.period_id} type="button" role="radio" aria-checked={period === p.period_id} className="mn-term press" onClick={() => setPeriod(p.period_id)}>
              <span className="mn-dot" aria-hidden="true" />
              <span className="mn-term-text">
                <span className="mn-term-top">
                  <strong>
                    {list.length === 1 ? planWithTerm(offer.tariff.name, term(p.days), p.days) : term(p.days)}
                    {termsTraffic(offer) ? ` · ${periodGb(offer, p)}` : ''}
                  </strong>
                  <span className="mn-term-price">
                    {p.promotion ? <s className="mn-old num">{starsMode && p.promotion.full_stars ? stars(p.promotion.full_stars) : money(p.promotion.full_price)}</s> : null}
                    <strong className="num">{starsMode && p.stars ? stars(p.stars) : money(p.price)}</strong>
                  </span>
                </span>
                {p.promotion ? <span className="mn-term-sub">{promoCut(p.promotion.percent)}</span> : null}
              </span>
            </button>
          ))}
        </div>
      ) : null}

      {offer ? (
        <>
          <div className="mn-pay">
            <div className="mn-pay-head">
              <h2>{t('Оплата')}</h2>
            </div>
            {q && methods.length === 0 ? <p className="mn-muted small">{t('В мини-приложении оплатить сейчас нельзя. Подарок можно купить в боте или в кабинете на сайте.')}</p> : null}
            <div role="radiogroup" aria-label={t('Способ оплаты')} className="mn-chips">
              {methods.map((m) => (
                <button key={methodKey(m)} type="button" role="radio" aria-checked={chosen === m} className="mn-chip mn-pay-chip press" disabled={!!m.unavailable} onClick={() => setMethod(methodKey(m))}>
                  <PayIcon of={m} currency={site.currency} />
                  <span className="mn-chip-name">{m.title}</span>
                </button>
              ))}
            </div>
            {balanceShort?.unavailable?.type === 'insufficient_balance' ? <p className="mn-muted small">{balanceShortfall(site, balanceShort.unavailable, me.balance)}</p> : null}
            {problem ? <p className="mn-error">{problem}</p> : null}
            {status ? (
              <p role="status" className="mn-note">
                {status}
              </p>
            ) : null}
          </div>
          {promoShown ? (
            <div className="mn-pay">
              <button type="button" className="mn-link mn-promo-toggle" aria-expanded={promoOpen} onClick={() => setPromoOpen(!promoOpen)}>
                {promo.code ? t('Промокод {code}', { code: promo.code }) : t('Есть промокод?')}
              </button>
              {promoOpen ? (
                <form
                  className="mn-promo"
                  onSubmit={(e) => {
                    e.preventDefault();
                    void promo.submit(offer.tariff.id);
                  }}
                >
                  <input
                    value={promo.input}
                    onChange={(e) => promo.type(e.target.value)}
                    placeholder={t('Промокод')}
                    aria-label={t('Промокод')}
                    maxLength={40}
                    autoComplete="off"
                    spellCheck={false}
                    disabled={promo.code !== null || promo.busy}
                  />
                  <button type="submit" className="mn-btn2 press" disabled={promo.busy || busy}>
                    {promo.code ? t('Убрать') : promo.busy ? t('Проверяем…') : t('Применить')}
                  </button>
                </form>
              ) : null}
              {promo.error ? (
                <p className="mn-error" role="alert">
                  {promo.error}
                </p>
              ) : null}
            </div>
          ) : null}
          {promo.code && full && cuts.length > 0 ? (
            <div className="mn-card mn-pad mn-gift-sum">
              <span>
                <span className="mn-ink2">{t('Без скидки')}</span>
                <span className="num">{lineText(full)}</span>
              </span>
              {cuts.map((line) => (
                <span key={line.label}>
                  <span className="mn-ink2">{line.label}</span>
                  <span className="num">{lineText(line)}</span>
                </span>
              ))}
              <strong>
                <span>{t('К оплате')}</span>
                <span className="num">{totalText}</span>
              </strong>
            </div>
          ) : null}
          {promoNote ? <p className="mn-muted small">{promoNote}</p> : null}
          {quote?.others_only ? <p className="mn-note">{t('Активировать этот подарок сможет только другой человек.')}</p> : null}
          {receipt.asks(chosen) ? <ReceiptEmail value={receipt.email} onChange={receipt.change} error={receipt.error} disabled={busy} ask={receipt.question(chosen)} mini /> : null}
          {payer.asks(chosen) ? <PayerPhone value={payer.phone} onChange={payer.change} error={payer.error} disabled={busy} mini /> : null}
          <button type="button" className="mn-main mn-paybtn press" onClick={() => void pay()} disabled={busy || paid || !chosen || !q}>
            {paid ? t('Оплачено') : busy ? t('Открываем оплату…') : inTelegramWallet ? t('Подарить за {amount} в Telegram', { amount: totalText }) : t('Подарить за {amount}', { amount: totalText })}
          </button>
        </>
      ) : null}

      <Mine mine={mine} onCanceled={canceled} onStale={stale} />
    </main>
  );
}
