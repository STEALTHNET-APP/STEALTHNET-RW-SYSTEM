import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Link, useSearchParams } from 'react-router';
import { api } from '../lib/api';
import { MINUS } from '../lib/format';
import { t } from '../lib/i18n';
import { methodKey } from '../lib/methods';
import { PayIcon } from '../lib/PayIcon';
import { defaultPeriod } from '../lib/offers';
import { promoCut, promoOf, promoQuoteNote, promoTitle } from '../lib/promo';
import { clientMoney, paymentHint } from './clientMoney';
import { Card, useCabinet } from './CabinetApp';
import { CancelGift } from './CancelGift';
import { CancelPaymentButton, CancelPaymentError } from './CancelPayment';
import type { ItemQuote, PayResult } from './extras';
import { codeDaysText, failText, firstTarget, giftItem, giftName, giftState, giftUntil, GIFTS, limitNote, planText, shareLink, targetBody, term, type GiftOffers, type GiftTarget, type MyGift, type RedeemPreview, type Redeemed } from './gifting';
import { periodGb, stars, termsTraffic, type QuoteLineView } from './model';
import { waitTitle } from './payments';
import { usePayWait, type PayWait } from './usePayWait';
import { payTaken, type PayState } from '../lib/payWatch';
import { useGiftPromo } from './giftPromo';
import { usePaymentConsent } from './Consent';
import { PayerPhone, usePayerPhone } from '../lib/payerPhone';
import { ReceiptEmail, useReceiptEmail } from '../lib/receiptEmail';
import { TariffNote } from '../lib/TgText';
import { usePlainPay } from '../lib/themeStyles';

const PAYMENT_KEY = 'sn.cabinet.gift';

function waitText(state: PayState): string {
  switch (state) {
    case 'paid':
      return t('Готовим код подарка…');
    case 'late':
      return t('Код подарка появится здесь в ближайшее время, второй раз платить не нужно.');
    case 'review':
      return t('Проверяем платёж. Код подарка появится в списке ниже, как только проверка закончится.');
    case 'failed':
      return t('Деньги не списаны или возвращены. Попробуйте ещё раз или выберите другой способ.');
    case 'ready':
      return t('Код подарка появится в списке ниже через несколько секунд.');
    case 'waiting':
      return t('Как только платёжная система подтвердит оплату, код появится здесь.');
  }
}

function useMine() {
  const [mine, setMine] = useState<MyGift[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const refresh = useCallback(async () => {
    setMine(await api<MyGift[]>(`${GIFTS}/mine`));
    setError(null);
  }, []);
  const load = useCallback(async () => {
    try {
      await refresh();
    } catch (err) {
      setError(failText(err, t('Подарки не загрузились')));
    }
  }, [refresh]);
  useEffect(() => {
    void load();
  }, [load]);
  return { mine, error, load, refresh };
}

function ShareButtons({ gift }: { gift: MyGift }) {
  const [note, setNote] = useState<string | null>(null);
  const link = gift.links.bot ?? gift.links.cabinet;
  const copy = async (text: string, done: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setNote(done);
    } catch {
      setNote(t('Не получилось скопировать, выделите код вручную'));
    }
  };
  return (
    <span className="cb-gift-acts">
      <button type="button" className="cb-second sm" onClick={() => void copy(gift.code, t('Код скопирован'))}>
        {t('Скопировать код')}
      </button>
      {link ? (
        <button
          type="button"
          className="cb-second sm"
          onClick={() =>
            void shareLink(link, t('Дарю подписку «{name}» на {term}. Код: {code}', { name: gift.tariff_name, term: gift.term, code: gift.code })).then((r) =>
              setNote(r === 'copied' ? t('Ссылка скопирована') : r === 'failed' ? t('Не получилось поделиться, скопируйте код') : null),
            )
          }
        >
          {t('Поделиться ссылкой')}
        </button>
      ) : null}
      {note ? (
        <span className="cb-small cb-muted" role="status">
          {note}
        </span>
      ) : null}
    </span>
  );
}

type MineProps = { mine: MyGift[] | null; error: string | null; onCanceled: (gift: MyGift) => void; onStale: () => void };

function MineCard({ mine, error, onCanceled, onStale }: MineProps) {
  const [note, setNote] = useState<string | null>(null);
  if (error) {
    return (
      <p className="cb-error" role="alert">
        {error}
      </p>
    );
  }
  if (!mine || mine.length === 0) {
    return null;
  }
  return (
    <Card className="cb-paylist" label={t('Мои подарки')}>
      <h2 className="cb-h2 cb-gift-h">{t('Мои подарки')}</h2>
      {note ? (
        <p className="cb-result cb-gift-note" role="status">
          {note}
        </p>
      ) : null}
      <ul className="cb-payrows">
        {mine.map((g) => {
          const state = giftState(g);
          return (
            <li key={g.id} className="cb-payrow cb-giftrow">
              <span className="cb-payrow-main">
                <strong>
                  {t('«{name}» на {term}', { name: g.tariff_name, term: g.term })}
                </strong>
                <span className="cb-small cb-muted">
                  {t('Код')} <span className="mono cb-gift-code">{g.code}</span>
                </span>
              </span>
              <span className="cb-payrow-side">
                <span className={`cb-small cb-status ${state.tone}`}>{state.text}</span>
              </span>
              {g.others_only && g.status === 'active' ? <span className="cb-small cb-muted cb-gift-note">{t('Активировать этот подарок сможет только другой человек.')}</span> : null}
              {g.status === 'active' ? <ShareButtons gift={g} /> : null}
              {g.refund ? (
                <div className="cb-gift-cancel">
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
                  />
                </div>
              ) : null}
            </li>
          );
        })}
      </ul>
    </Card>
  );
}

function RedeemCard({ code, onClose, onDone }: { code: string; onClose: () => void; onDone: () => void }) {
  const { reload, site } = useCabinet();
  const [preview, setPreview] = useState<RedeemPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [target, setTarget] = useState<GiftTarget>('auto');
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<Redeemed | null>(null);

  useEffect(() => {
    let alive = true;
    setPreview(null);
    setError(null);
    api<RedeemPreview>(`${GIFTS}/preview`, {
      method: 'POST',
      body: targetBody(code, 'auto'),
    })
      .then((p) => {
        if (!alive) {
          return;
        }
        setPreview(p);
        setTarget(firstTarget(p));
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
      setDone(
        await api<Redeemed>(`${GIFTS}/redeem`, {
          method: 'POST',
          body: targetBody(code, target),
        }),
      );
      await reload();
      onDone();
    } catch (err) {
      setError(failText(err, t('Подарок не активировался')));
    } finally {
      setBusy(false);
    }
  };

  if (done) {
    return (
      <Card className="cb-wait cb-gift-card" label={t('Подарок активирован')}>
        <h1 className="cb-h1">{t('Подарок активирован')}</h1>
        <p className="cb-ink2">
          {t('Подписка «{name}» на {term} будет готова через минуту.', { name: done.gift.tariff, term: done.gift.term })}
        </p>
        <div className="cb-btns">
          <Link to="/cabinet" className="cb-main">
            {t('К подписке')}
          </Link>
        </div>
      </Card>
    );
  }

  const choose = preview ? preview.multi && preview.choices.length > 0 && !preview.current : false;
  const plan = preview ? planText(preview, target) : null;

  return (
    <Card className="cb-wait cb-gift-card" label={t('Подарок для вас')}>
      <h1 className="cb-h1">{preview ? t('Подарок для вас') : t('Подарок')}</h1>
      {!preview && !error ? <p className="cb-muted">{t('Проверяем код…')}</p> : null}
      {preview ? (
        <>
          <p className="cb-ink2">
            {t('Подписка «{name}» на {term}.', { name: preview.gift.tariff, term: preview.gift.term })}
          </p>
          {limitNote(preview) ? <p className="cb-muted">{limitNote(preview)}</p> : null}
          {choose ? (
            <div role="radiogroup" aria-label={t('Куда зачесть подарок')} className="cb-method-grid">
              {preview.choices.map((c) => (
                <button key={c.subscription_id} type="button" role="radio" aria-checked={target === c.subscription_id} className="cb-method cb-target" onClick={() => setTarget(c.subscription_id)}>
                  <span className="cb-radio" aria-hidden="true" />
                  <span className="cb-method-text">
                    <strong>{t('Продлить «{name}»', { name: giftName(c, site.appearance.subscription_names) })}</strong>
                    <span className="cb-target-note muted">{giftUntil(c, site.appearance.subscription_names)}</span>
                  </span>
                </button>
              ))}
              {preview.new_allowed !== false ? (
                <button type="button" role="radio" aria-checked={target === 'new'} className="cb-method cb-target" onClick={() => setTarget('new')}>
                  <span className="cb-radio" aria-hidden="true" />
                  <span className="cb-method-text">
                    <strong>{t('Новая подписка')}</strong>
                    <span className="cb-target-note muted">{t('Со своей ссылкой, текущие останутся как есть')}</span>
                  </span>
                </button>
              ) : null}
            </div>
          ) : plan ? (
            <p className={`cb-lead ${plan.tone}`}>{plan.text}</p>
          ) : null}
          {preview.gift.own ? <p className="cb-small cb-muted">{t('Это ваш подарок: после активации код другу уже не пригодится.')}</p> : null}
        </>
      ) : null}
      {error ? (
        <p className="cb-error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="cb-btns">
        {preview ? (
          <button type="button" className="cb-main" onClick={() => void activate()} disabled={busy}>
            {busy ? t('Активируем…') : t('Активировать подарок')}
          </button>
        ) : null}
        <button type="button" className="cb-second" onClick={onClose} disabled={busy}>
          {preview ? t('Не сейчас') : t('Ввести другой код')}
        </button>
      </div>
    </Card>
  );
}

function CodeForm({ onCode }: { onCode: (code: string) => void }) {
  const [value, setValue] = useState('');
  return (
    <Card className="cb-total cb-gift-code-card" label={t('Есть код подарка')}>
      <h2 className="cb-h2">{t('Есть код подарка?')}</h2>
      <form
        className="cb-promo"
        onSubmit={(e) => {
          e.preventDefault();
          const code = value.trim();
          if (code) {
            onCode(code);
          }
        }}
      >
        <label className="cb-promo-field">
          <span className="sr-only">{t('Код подарка')}</span>
          <input value={value} onChange={(e) => setValue(e.target.value.toUpperCase())} placeholder="ABCD-EFGH-JKLM" maxLength={64} autoComplete="off" spellCheck={false} />
        </label>
        <button type="submit" className="cb-second">
          {t('Активировать')}
        </button>
      </form>
    </Card>
  );
}

function PaidCard({ wait, newest }: { wait: PayWait; newest: MyGift | null }) {
  const { bill, state } = wait;
  if (!bill || !state) {
    return null;
  }
  return (
    <Card className="cb-wait cb-gift-card" label={t('Оплата подарка')}>
      <h1 className="cb-h1">{state === 'ready' ? t('Подарок оплачен') : waitTitle(state)}</h1>
      {state === 'ready' && newest ? (
        <>
          <p className="cb-ink2">
            {t('«{name}» на {term}. Отправьте другу код или ссылку — он активирует подарок в боте или здесь, в кабинете.', { name: newest.tariff_name, term: newest.term })}
          </p>
          <p className="cb-gift-big mono">{newest.code}</p>
          <ShareButtons gift={newest} />
        </>
      ) : (
        <p className="cb-ink2" role="status">
          {waitText(state)}
        </p>
      )}
      {state === 'paid' || state === 'late' ? null : (
        <div className="cb-btns">
          {state === 'waiting' && bill.pay_url ? (
            <a className="cb-second" href={bill.pay_url}>
              {t('Вернуться к оплате')}
            </a>
          ) : null}
          {state === 'waiting' && bill.status === 'pending' ? (
            <CancelPaymentButton id={bill.payment_id} state={wait.cancel} />
          ) : (
            <button type="button" className="cb-second" onClick={wait.drop}>
              {state === 'ready' ? t('Подарить ещё') : t('Выбрать заново')}
            </button>
          )}
        </div>
      )}
      <CancelPaymentError state={wait.cancel} />
    </Card>
  );
}

export function GiftsPage() {
  usePlainPay();
  const { me, reload, site } = useCabinet();
  const money = clientMoney(site);
  const consent = usePaymentConsent(site);
  const receipt = useReceiptEmail(me);
  const payer = usePayerPhone();
  const [params, setParams] = useSearchParams();
  const code = params.get('code');
  const { mine, error: mineError, load: loadMine, refresh } = useMine();
  const [offers, setOffers] = useState<GiftOffers | null>(null);
  const [offersError, setOffersError] = useState<string | null>(null);
  const [tariff, setTariff] = useState<number | null>(null);
  const [period, setPeriod] = useState<number | null>(null);
  const [quote, setQuote] = useState<ItemQuote | null>(null);
  const [quoteError, setQuoteError] = useState<string | null>(null);
  const [method, setMethod] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const promo = useGiftPromo(me.promo_codes === true);
  const promoRefused = promo.refused;
  const wait = usePayWait(PAYMENT_KEY, refresh);
  const taken = wait.state !== null && wait.state !== 'review' && payTaken(wait.state);
  const seq = useRef(0);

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
      .catch((err) => setOffersError(failText(err, t('Тарифы для подарка не загрузились'))));
  }, []);

  const list = offers?.offers ?? [];
  const offer = list.find((o) => o.tariff.id === tariff) ?? null;
  const giftPromo = promoOf(offer?.periods);
  const periodOffer = offer?.periods.find((p) => p.period_id === period) ?? null;

  useEffect(() => {
    if (!offer || !periodOffer) {
      setQuote(null);
      return;
    }
    const mine = ++seq.current;
    const timer = window.setTimeout(async () => {
      try {
        const q = await api<ItemQuote>('/api/client/items/quote', {
          method: 'POST',
          body: giftItem(offer.tariff.id, periodOffer.period_id, promo.code),
        });
        if (mine === seq.current) {
          setQuote(q);
          setQuoteError(null);
        }
      } catch (err) {
        if (mine === seq.current) {
          if (promoRefused(err)) {
            return;
          }
          setQuote(null);
          setQuoteError(failText(err, t('Сумма не посчиталась')));
        }
      }
    }, 150);
    return () => window.clearTimeout(timer);
  }, [offer, periodOffer, promo.code, promoRefused]);

  useEffect(() => {
    if (taken) {
      window.scrollTo(0, 0);
    }
  }, [taken]);

  const methods = quote?.methods ?? [];
  const chosen = methods.find((m) => methodKey(m) === method && !m.unavailable) ?? methods.find((m) => !m.unavailable) ?? null;
  const starsMode = chosen?.kind === 'stars';
  const q = quote?.quote ?? null;
  const totalText = starsMode && q?.stars ? stars(q.stars.total) : q ? money(q.total) : '';
  const lineText = (line: QuoteLineView) => (starsMode && line.stars !== null ? `${line.stars < 0 ? MINUS : ''}${stars(Math.abs(line.stars))}` : money(line.amount));
  const cuts = q ? q.lines.filter((line) => line.kind.type === 'promotion' || line.kind.type === 'adjustment') : [];
  const promoNote = promoQuoteNote(quote?.promotion);
  const promoShown = promo.code !== null || promo.error !== null || (offers?.promo === true && me.promo_codes === true);
  const giftFull = q && cuts.length > 0 ? (q.lines.find((line) => line.kind.type === 'period') ?? null) : null;
  const newest = useMemo<MyGift | null>(() => mine?.[0] ?? null, [mine]);

  const pay = async () => {
    if (!offer || !periodOffer || !chosen) {
      return;
    }
    const email = receipt.take(chosen);
    const phone = payer.take(chosen);
    const consents = consent.take();
    if (email === false || phone === false || consents === false) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const res = await api<PayResult>('/api/client/items/checkout', {
        method: 'POST',
        body: {
          email: email ?? undefined,
          phone: phone ?? undefined,
          payment_consents: consents,
          no_receipt: receipt.declined(chosen) || undefined,
          item: giftItem(offer.tariff.id, periodOffer.period_id, promo.code),
          provider: chosen.provider,
          method: chosen.method ?? undefined,
          return_url: `${window.location.origin}/cabinet/gifts`,
        },
      });
      consent.reset();
      if (res.type === 'redirect') {
        wait.leave(res.payment_id);
        window.location.href = res.pay_url;
        return;
      }
      wait.paid(res.payment_id);
    } catch (err) {
      if (!promo.refused(err) && !receipt.refused(err) && !payer.refused(err) && !consent.refused(err)) {
        setError(failText(err, t('Оплата не началась')));
      }
    } finally {
      setBusy(false);
    }
  };

  const openCode = (value: string) => setParams({ code: value });
  const closeCode = () => setParams({});
  const blocked = me.client.status === 'blocked';
  const canceled = (gift: MyGift) => {
    if (wait.state === 'ready' && gift.id === newest?.id) {
      wait.drop();
    }
    void loadMine();
    void reload();
  };

  return (
    <div className="cb-pay cb-gifts">
      {code ? <RedeemCard code={code} onClose={closeCode} onDone={() => void loadMine()} /> : null}
      {code ? null : <PaidCard wait={wait} newest={newest} />}

      {code || taken ? null : (
        <>
          <header className="cb-pay-head">
            <h1 className="cb-title">{t('Подписка в подарок')}</h1>
            <p className="cb-lead muted">{t('Выберите тариф и срок, оплатите — и получите код. Друг активирует его в боте или в кабинете.')} {offers ? codeDaysText(offers.code_days) : null}</p>
          </header>

          {offersError ? (
            <p className="cb-error" role="alert">
              {offersError}
            </p>
          ) : null}
          {offers && list.length === 0 ? <p className="cb-muted">{t('Сейчас подарить подписку нельзя: нет тарифов для подарка.')}</p> : null}

          {list.length ? (
            <div className="cb-cols">
              <div className="cb-col left">
                <Card className="cb-pick" label={t('Тариф и срок')}>
                  <div className="cb-row wrap">
                    <h2 className="cb-h2">{t('Тариф и срок')}</h2>
                    {list.length > 1 ? (
                      <div role="group" aria-label={t('Тариф')} className={list.length > 3 ? 'cb-cats many' : 'cb-cats'}>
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
                  </div>
                  {offer?.tariff.description ? <TariffNote html={offer.tariff.description} className="cb-desc" toggleClass="cb-more" /> : null}
                  {giftPromo ? <p className="cb-sale">{promoTitle(giftPromo)}</p> : null}
                  <div role="radiogroup" aria-label={t('Срок')} className={starsMode ? 'cb-terms wide' : 'cb-terms'}>
                    {offer?.periods.map((p) => (
                      <button key={p.period_id} type="button" role="radio" aria-checked={period === p.period_id} className="cb-term-card" onClick={() => setPeriod(p.period_id)}>
                        <span className="cb-term-name">{term(p.days)}</span>
                        {termsTraffic(offer) ? <span className="cb-term-gb">{periodGb(offer, p)}</span> : null}
                        {p.promotion ? (
                          <span className="cb-term-old">
                            <s>{starsMode && p.promotion.full_stars ? stars(p.promotion.full_stars) : money(p.promotion.full_price)}</s> <strong>{promoCut(p.promotion.percent)}</strong>
                          </span>
                        ) : null}
                        <span className="cb-term-price">{starsMode && p.stars ? stars(p.stars) : money(p.price)}</span>
                      </button>
                    ))}
                  </div>
                </Card>

                <Card className="cb-methods" label={t('Способ оплаты')}>
                  <h2 className="cb-h2">{t('Способ оплаты')}</h2>
                  {methods.length === 0 && quote ? <p className="cb-muted">{t('Здесь пока нет способов оплаты. Напишите в поддержку — подскажем, как оплатить.')}</p> : null}
                  <div role="radiogroup" aria-label={t('Способ оплаты')} className="cb-method-grid">
                    {methods.map((m) => {
                      const off = !!m.unavailable;
                      const hint = paymentHint(site, m, me.balance);
                      return (
                        <button
                          key={methodKey(m)}
                          type="button"
                          role="radio"
                          aria-checked={chosen === m}
                          aria-disabled={off ? true : undefined}
                          className={off ? 'cb-method off' : 'cb-method'}
                          onClick={() => !off && setMethod(methodKey(m))}
                        >
                          <span className="cb-radio" aria-hidden="true" />
                          <PayIcon of={m} currency={site.currency} />
                          <span className="cb-method-text">
                            <strong>{m.title}</strong>
                            <span>{hint}</span>
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </Card>
              </div>

              <div className="cb-col right">
                <Card className="cb-total" label={t('Итого')}>
                  <h2 className="cb-h2">{t('Итого')}</h2>
                  {q && offer && periodOffer ? (
                    <div className="cb-line">
                      <span>
                        {t('Подарок: «{name}» на {term}', { name: offer.tariff.name, term: term(periodOffer.days) })}
                        {termsTraffic(offer) ? ` · ${periodGb(offer, periodOffer)}` : ''}
                      </span>
                      <span className="num">{giftFull ? lineText(giftFull) : totalText}</span>
                    </div>
                  ) : null}
                  {cuts.map((line) => (
                    <div key={line.label} className="cb-line">
                      <span>{line.label}</span>
                      <span className="num">{lineText(line)}</span>
                    </div>
                  ))}
                  {promoShown ? (
                    <form
                      className="cb-promo"
                      onSubmit={(e) => {
                        e.preventDefault();
                        void promo.submit(offer?.tariff.id ?? null);
                      }}
                    >
                      <label className="cb-promo-field">
                        <span className="sr-only">{t('Промокод')}</span>
                        <input
                          value={promo.input}
                          onChange={(e) => promo.type(e.target.value)}
                          placeholder={t('Промокод')}
                          maxLength={40}
                          autoComplete="off"
                          spellCheck={false}
                          disabled={promo.code !== null || promo.busy}
                        />
                      </label>
                      <button type="submit" className="cb-second" disabled={promo.busy || busy}>
                        {promo.code ? t('Убрать') : promo.busy ? t('Проверяем…') : t('Применить')}
                      </button>
                    </form>
                  ) : null}
                  {promo.error ? (
                    <p className="cb-error" role="alert">
                      {promo.error}
                    </p>
                  ) : null}
                  {promoNote ? <p className="cb-muted">{promoNote}</p> : null}
                  <div className="cb-due">
                    <strong>{t('К оплате')}</strong>
                    <span className="cb-due-sum">{totalText}</span>
                  </div>
                  {quote?.others_only ? <p className="cb-ink2">{t('Активировать этот подарок сможет только другой человек.')}</p> : null}
                  {quoteError || error ? (
                    <p className="cb-error" role="alert">
                      {error ?? quoteError}
                    </p>
                  ) : null}
                  {receipt.asks(chosen) ? <ReceiptEmail value={receipt.email} onChange={receipt.change} error={receipt.error} disabled={busy} ask={receipt.question(chosen)} /> : null}
                  {payer.asks(chosen) ? <PayerPhone value={payer.phone} onChange={payer.change} error={payer.error} disabled={busy} /> : null}
                  {consent.tick(busy)}
                  <button type="button" className="cb-main big" onClick={() => void pay()} disabled={busy || blocked || !chosen || !q}>
                    {busy ? t('Открываем оплату…') : t('Оплатить подарок {amount}', { amount: totalText })}
                  </button>
                  <p className="cb-small cb-muted">{t('Код придёт сразу после оплаты: здесь, в «Моих подарках», и сообщением в Telegram.')}</p>
                </Card>
                <CodeForm onCode={openCode} />
              </div>
            </div>
          ) : (
            <CodeForm onCode={openCode} />
          )}
        </>
      )}

      <MineCard mine={mine} error={mineError} onCanceled={canceled} onStale={() => void loadMine()} />
    </div>
  );
}
