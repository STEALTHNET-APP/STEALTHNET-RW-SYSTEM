import { Fragment, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { useLocation, useNavigate } from 'react-router';
import { api, ApiError } from '../lib/api';
import { count, days as dayCount, MINUS, type Money } from '../lib/format';
import { t } from '../lib/i18n';
import { clientMoney, paymentHint } from '../cabinet/clientMoney';
import { AutopayTick } from '../cabinet/AutopayTick';
import { methodToPay } from '../cabinet/autopay';
import { answerTargets, askedSub, buyStep, mayAsk, payingSearch, renewable, startOffers, stepKey } from '../cabinet/buyAsk';
import { gbText, isPersonal, ladderText, linesOf, periodGb, periodLimit, resetPlan, stars, termsTraffic, transitionText, type Catalog, type Quote, TARIFF_BLOCKED, type TariffOffer } from '../cabinet/model';
import { checkPromo, handedCode, mineTitle, promoFailText, useMinePromo } from '../cabinet/promo';
import { fullCategory, fullNote, NEWEST, newTargetNote, ownName, payTargets, remember, resolveTarget, subName, subState, targetTitle, targetView, withAsked, type PayTarget } from '../cabinet/subs';
import { freshPlans, hiddenNote, openFor, plansFor, ruledFlat, ruledTargets, sellableTargets } from '../cabinet/renewPlans';
import { useWayBack } from '../cabinet/useWayBack';
import { BackHead, MINI_SUB_KEY, useMini } from './MiniApp';
import { MiniAsk, MiniWhich } from './MiniWays';
import { inStars, planTotal } from './planPrices';
import { openExternal, webApp } from './telegram';
import { methodKey } from '../lib/methods';
import { PayIcon } from '../lib/PayIcon';
import { payTaken, stageOf } from '../lib/payWatch';
import { promoCut, promoOf, promoQuoteNote, promoTitle } from '../lib/promo';
import { leftoverText, momentText, movedText, pausedUntil } from '../lib/renewalRules';
import { categoryOffers, categoryPick, deviceChoice, devicesNow, firstPick, flatFirst, flatPlans, flatTerm, forSale, offerById, offerCategories, offeredDevices, ownOf, plansNote, renewsCurrent, SHORT_PERIOD_DAYS, tariffPick, targetPick, termNote, type OfferPick } from '../lib/offers';
import { PayerPhone, usePayerPhone } from '../lib/payerPhone';
import { ReceiptEmail, useReceiptEmail } from '../lib/receiptEmail';
import { TariffNote, TgSpan } from '../lib/TgText';
import { usePlainPay } from '../lib/themeStyles';

const PAY_STEP = 'pay';
const TAP_GUARD_MS = 450;

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function termName(months: number, daysCount: number): string {
  return daysCount >= 28 ? count(months, 'месяц', 'месяца', 'месяцев') : count(daysCount, 'день', 'дня', 'дней');
}

function payLabel(transition: boolean, total: string, telegram: boolean): string {
  if (transition) {
    return telegram ? t('Перейти и оплатить {amount} в Telegram', { amount: total }) : t('Перейти и оплатить {amount}', { amount: total });
  }
  return telegram ? t('Оплатить {amount} в Telegram', { amount: total }) : t('Оплатить {amount}', { amount: total });
}

function fromTerms(state: unknown): boolean {
  return typeof state === 'object' && state !== null && (state as { terms?: unknown }).terms === true;
}

export function MiniPlans() {
  usePlainPay();
  const { me, site, subs, view: shown, choose, payments, followPayment } = useMini();
  const money = clientMoney(site);
  const receipt = useReceiptEmail(me);
  const payer = usePayerPhone();
  const location = useLocation();
  const navigate = useNavigate();
  const params = new URLSearchParams(location.search);
  const paying = params.get('step') === PAY_STEP;
  const multi = me.multi_subscriptions === true;
  const asking = mayAsk(me);
  const [picked, setPicked] = useState<PayTarget | null>(null);
  const [catalog, setCatalog] = useState<Catalog | null>(null);
  const [tariffId, setTariffId] = useState<number | null>(null);
  const options = me.options !== false;
  const common = useMemo(() => (catalog ? forSale(catalog.tariffs, catalog.currency, options) : []), [catalog, options]);
  const rule = (multi && catalog?.renewal) || null;
  const step = asking && !catalog ? null : buyStep(me, subs, freshPlans(common, rule), params, paying);
  const answer = step?.at === 'plans' ? step.answer : null;
  const open = step?.at === 'plans' || step?.at === 'plain';
  const key = stepKey(step);
  const base = offerById(common, tariffId);
  const full = useMemo(() => (rule ? null : fullCategory(subs, multi, base?.category)), [rule, subs, multi, base]);
  const each = site.trial?.each === true;
  const asked = (asking ? askedSub(location.search) : null) ?? shown?.subscription.id ?? null;
  const targets = useMemo(
    () => withAsked(rule ? ruledTargets(subs, common, rule, each, answer) : answer === null ? sellableTargets(payTargets(subs, multi, full, each), common) : answerTargets(subs, full, each, answer), subs, answer === null ? asked : null),
    [rule, common, subs, multi, full, each, answer, asked],
  );
  const taken = answer !== null && picked !== null && !targets.includes(picked) ? null : picked;
  const wanted = taken ?? answer ?? asked;
  const target = full ? (wanted !== null && targets.includes(wanted) ? wanted : (targets[0] ?? 'new')) : resolveTarget(targets, subs, multi, wanted);
  const view = targetView(subs, target, multi);
  const plain = useMemo(() => plansFor(common, rule, target, subs), [common, rule, target, subs]);
  const offers = useMemo(() => offeredDevices(plain, view, options), [plain, view, options]);
  const chosenOffer = offerById(offers, tariffId);
  const [period, setPeriod] = useState<number | null>(null);
  const [devices, setDevices] = useState(0);
  const promoOn = me.promo_codes === true;
  const [handed] = useState(() => (promoOn ? handedCode(location.state) : null));
  const [promoOpen, setPromoOpen] = useState(handed !== null);
  const [promoInput, setPromoInput] = useState(handed ?? '');
  const [promo, setPromo] = useState<string | null>(handed);
  const [promoError, setPromoError] = useState<string | null>(null);
  const [promoDays, setPromoDays] = useState<{ code: string; days: number } | null>(null);
  const [promoBusy, setPromoBusy] = useState(false);
  const mine = useMinePromo(promoOn && paying && tariffId !== null, tariffId);
  const [quote, setQuote] = useState<Quote | null>(null);
  const [method, setMethod] = useState<string | null>(null);
  const [agreed, setAgreed] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [denied, setDenied] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [otherWallet, setOtherWallet] = useState<string | null>(null);
  const [bills, setBills] = useState<string[]>([]);
  const stage = stageOf(payments, bills);
  const paid = payTaken(stage);
  const seq = useRef(0);
  const armed = useRef(0);
  const reopened = useRef(paying);
  const scrolled = useRef(false);
  const touched = useRef(false);
  const opened = useRef(!asking);
  const toAsk = useWayBack(renewable(subs).length > 1);
  const [seen, setSeen] = useState(key);
  if (seen !== key) {
    setSeen(key);
    setPicked(null);
    setTariffId(null);
    setQuote(null);
    setDenied(null);
    setError(null);
  }

  useEffect(() => {
    api<Catalog>(asking ? '/api/client/catalog' : '/api/client/catalog?step=opened')
      .then(setCatalog)
      .catch((err) => setError(failText(err, t('Тарифы не загрузились'))));
  }, []);

  useEffect(() => {
    if (opened.current || !open) {
      return;
    }
    opened.current = true;
    api('/api/client/catalog?step=opened').catch(() => undefined);
  }, [open]);

  const categories = useMemo(() => offerCategories(offers), [offers]);
  const siblings = useMemo(() => categoryOffers(offers, chosenOffer?.category.id), [offers, chosenOffer]);
  const flat = useMemo(() => (catalog ? (rule ? ruledFlat(plain, offers, catalog.currency) : flatPlans(offers, catalog.currency)) : null), [catalog, rule, plain, offers]);
  const featured = catalog?.featured ?? null;
  const current = view ? offerById(offers, view.subscription.tariff_id) : null;
  const own = ownOf(view);

  useLayoutEffect(() => {
    if (!catalog || !open || tariffId !== null) {
      return;
    }
    const held = ownOf(view);
    const start = flat ? flatFirst(startOffers(subs, flat, answer, null), held, {}, featured) : firstPick(startOffers(subs, offers, answer, null), held, {}, featured);
    if (!start) {
      return;
    }
    setTariffId(start.tariffId);
    setPeriod(start.periodId);
    setDevices(start.devices);
  }, [catalog, open, flat, offers, tariffId, view, featured, answer, subs]);

  useLayoutEffect(() => {
    if (catalog && tariffId !== null && !chosenOffer) {
      setTariffId(null);
    }
  }, [catalog, tariffId, chosenOffer]);

  const toTerms = () => {
    if (fromTerms(location.state)) {
      navigate(-1);
      return;
    }
    navigate({ pathname: location.pathname, search: payingSearch(location.search, null) }, { replace: true });
  };

  const toPay = () => {
    setError(null);
    setNote(null);
    setOtherWallet(null);
    armed.current = performance.now() + TAP_GUARD_MS;
    navigate({ pathname: location.pathname, search: payingSearch(location.search, PAY_STEP) }, { state: { terms: true } });
  };

  useEffect(() => {
    if (reopened.current) {
      reopened.current = false;
      toTerms();
    }
  }, []);

  useEffect(() => {
    if (!scrolled.current) {
      scrolled.current = true;
      return;
    }
    seq.current += 1;
    window.scrollTo(0, 0);
  }, [paying, key]);

  const toHome = () => {
    window.scrollTo(0, 0);
    navigate('/app', { replace: true });
  };

  useEffect(() => {
    if (stage === 'ready') {
      toHome();
    }
  }, [stage]);

  const offer: TariffOffer | null = chosenOffer;
  const included = offer?.tariff.devices.included ?? 0;
  const extra = offer?.tariff.devices.extra ?? null;
  const devs = offer ? deviceChoice(offer, own) : null;
  const free = devs?.free ?? included;
  const maxDevices = free + (devs?.sellable ?? 0);
  const now = offer ? devicesNow(offer, own) : null;
  const fewer = now !== null && devices < now;
  const periodOffer = offer?.periods.find((p) => p.period_id === period) ?? null;
  const subscriptionId = typeof target === 'number' ? target : null;
  const pause = pausedUntil(view?.renewal_from, renewsCurrent(current, offer), view?.subscription.kind === 'trial');
  const another = !view && subs.length > 0;
  const choice: OfferPick | null = tariffId === null ? null : { tariffId, periodId: period, devices };

  const apply = (next: OfferPick | null) => {
    if (!next) {
      return;
    }
    setTariffId(next.tariffId);
    setPeriod(next.periodId);
    setDevices(next.devices);
  };

  const pickOffer = (next: OfferPick | null) => {
    touched.current = true;
    apply(next);
  };

  const takePeriod = (next: number) => {
    touched.current = true;
    setPeriod(next);
  };

  const takeDevices = (next: number) => {
    touched.current = true;
    setDevices(next);
  };

  const forced = full && typeof target === 'number' && target !== wanted ? target : null;
  useEffect(() => {
    const held = forced === null ? undefined : subs.find((v) => v.subscription.id === forced);
    const heldOffer = offerById(offeredDevices(openFor(common, forced), held, options), tariffId);
    if (held && heldOffer) {
      const kept = deviceChoice(heldOffer, ownOf(held));
      setDevices(kept.free + kept.suggested);
    }
  }, [forced, common, options, tariffId, subs]);

  const counted = useRef(target);
  useEffect(() => {
    const moved = counted.current !== target;
    counted.current = target;
    const kept = answer !== null && moved && chosenOffer ? deviceChoice(chosenOffer, own) : null;
    if (kept) {
      setDevices(kept.free + kept.suggested);
    }
  }, [answer, target]);

  const pickTarget = (next: PayTarget) => {
    if (next === target) {
      return;
    }
    setPicked(next);
    const nextView = targetView(subs, next, multi);
    apply(targetPick(offeredDevices(plansFor(common, rule, next, subs), nextView, options), ownOf(nextView), choice, featured));
    if (typeof next === 'number') {
      choose(next);
    }
  };

  useEffect(() => {
    if (!offer || !periodOffer) {
      return;
    }
    const mine = ++seq.current;
    if (pause) {
      setQuote(null);
      setError(null);
      return;
    }
    const timer = window.setTimeout(async () => {
      try {
        const q = await api<Quote>(`/api/client/quote${paying ? '?step=checkout' : touched.current ? '?step=picked' : ''}`, {
          method: 'POST',
          body: { tariff_id: offer.tariff.id, period_id: periodOffer.period_id, extra_devices: Math.max(0, devices - free), subscription_id: subscriptionId, promo_code: promo },
        });
        if (mine === seq.current) {
          setQuote(q);
          setDenied(null);
          setPromoError(null);
        }
      } catch (err) {
        if (mine !== seq.current) {
          return;
        }
        if (err instanceof ApiError && err.code === TARIFF_BLOCKED) {
          setQuote(null);
          setDenied(err.message);
          return;
        }
        if (promo) {
          setPromoError(failText(err, t('Промокод не подошёл')));
          setPromo(null);
          return;
        }
        setError(failText(err, t('Сумма не посчиталась')));
      }
    }, 150);
    return () => window.clearTimeout(timer);
  }, [offer, periodOffer, devices, free, subscriptionId, promo, paying, pause]);

  const methods = quote?.methods ?? [];
  const chosen = methods.find((m) => methodKey(m) === method && !m.unavailable) ?? methods.find((m) => !m.unavailable) ?? null;
  const starsMode = inStars(paying, chosen?.kind);
  const inTelegramWallet = chosen?.provider === 'gram' && webApp() !== null;
  const q = quote?.quote ?? null;
  const totalText = planTotal(paying, chosen?.kind, q, money);
  const fromTrial = !!view && view.subscription.kind === 'trial';
  const sameCategory = renewsCurrent(current, offer);
  const switching = sameCategory === true && !fromTrial && !!current && !!offer && current.tariff.id !== offer.tariff.id;
  const change = !!view && !!offer && (fromTrial || (sameCategory === null ? quote?.kind === 'change' : !sameCategory));
  const transition = change && !fromTrial;
  const currentName = view && (subs.length > 1 || ownName(view)) ? subName(view, subs, site) : (current?.tariff.name ?? view?.tariff?.name ?? null);
  const limitBytes = offer ? periodLimit(offer, periodOffer) : 0;
  const extraMonthly: Money | null = extra && catalog ? { minor: catalog.currency === 'RUB' ? (extra.monthly.rub ?? 0) : (extra.monthly.usd ?? 0), currency: catalog.currency } : null;
  const limitNote = answer !== null && answer === target ? null : fullNote(full, offer?.category);
  const ladder = ladderText(offer?.tariff.device_discounts);
  const deviceCut = q ? (linesOf(q.lines, 'device_discount')[0] ?? null) : null;
  const adjustments = q ? linesOf(q.lines, 'adjustment') : [];
  const promoLines = adjustments.filter((line) => !isPersonal(line));
  const saleLines = q ? [...linesOf(q.lines, 'promotion'), ...adjustments.filter(isPersonal)] : [];
  const quoteNote = promoQuoteNote(quote?.promotion);
  const leftover = leftoverText(quote?.leftover, gbText) ?? movedText(quote?.moved, gbText);
  const hidden = hiddenNote(common, target, offer, quote?.leaves_hidden);
  const leaving = hidden && !hidden.own ? hidden.text : null;
  const rows = flat ? flat.flatMap((o) => o.periods.slice(0, 1).map((p) => ({ offer: o, period: p }))) : offer ? offer.periods.map((p) => ({ offer, period: p })) : [];
  const offerPromo = promoOf(rows.map((row) => row.period));
  const description = offer ? plansNote(flat, offer) : '';
  const promoMinor = promoLines.reduce((sum, line) => sum - line.amount.minor, 0);
  const promoStars = promoLines.reduce((sum, line) => sum - (line.stars ?? 0), 0);
  const promoCutShown = !!q && (starsMode ? promoStars > 0 : promoMinor > 0);
  const empty = !!catalog && offers.length === 0;
  const anyDevices = offers.some((o) => (o.tariff.devices.extra?.max ?? 0) > 0);
  const named = !flat && (categories.length > 1 || siblings.length > 1);
  const renewing = typeof target === 'number' ? targetView(subs, target, multi) : null;
  const answered = answer !== null && targets.length < 2 && renewing ? targetTitle(renewing, subs, multi, site) : null;
  const summary = [named && offer ? offer.tariff.name : null, periodOffer ? termName(periodOffer.months, periodOffer.days) : null, offer && periodOffer && termsTraffic(offer) ? periodGb(offer, periodOffer) : null, count(devices, 'устройство', 'устройства', 'устройств'), totalText || null]
    .filter((part): part is string => !!part)
    .join(' · ');
  const problem = paid ? null : stage === 'failed' ? t('Оплата не прошла. Попробуйте ещё раз или выберите другой способ.') : error;
  const status = stage === 'late' ? t('Оплата принята. Подписка обновится в ближайшее время, второй раз платить не нужно.') : paid ? t('Оплачено. Обновляем подписку…') : stage === 'failed' ? null : note;
  const title = paying ? t('Оплата') : empty ? t('Тарифы') : !catalog || anyDevices ? t('Срок и устройства') : t('Срок подписки');

  const applyPromo = async () => {
    const code = promoInput.trim().toUpperCase();
    if (!code || promoBusy) {
      return;
    }
    setPromoBusy(true);
    setPromoError(null);
    setPromoDays(null);
    try {
      const found = await checkPromo(code, offer?.tariff.id ?? null);
      if (found.type === 'days') {
        setPromoDays({ code: found.code, days: found.days });
        return;
      }
      setPromoInput(found.code);
      setPromo(found.code);
    } catch (err) {
      setPromoError(promoFailText(err, true));
    } finally {
      setPromoBusy(false);
    }
  };

  const pay = async () => {
    if (!offer || !periodOffer || !chosen || paid || performance.now() < armed.current) {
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
    setOtherWallet(null);
    if (another) {
      remember(MINI_SUB_KEY, NEWEST);
    }
    try {
      const res = await api<{ type: 'redirect'; payment_id: string; pay_url: string } | { type: 'completed'; payment_id: string }>('/api/client/checkout', {
        method: 'POST',
        body: {
          email: email ?? undefined,
          phone: phone ?? undefined,
          no_receipt: receipt.declined(chosen) || undefined,
          cart: { tariff_id: offer.tariff.id, period_id: periodOffer.period_id, extra_devices: Math.max(0, devices - free), subscription_id: subscriptionId, promo_code: promo },
          provider: chosen.provider,
          method: methodToPay(chosen, agreed),
        },
      });
      setBills((ids) => [...ids, res.payment_id]);
      followPayment(res.payment_id, res.type === 'completed');
      if (res.type === 'redirect') {
        if (inTelegramWallet) {
          try {
            const sent = await api<{ chat_url: string }>(`/api/client/payments/${res.payment_id}/telegram`, { method: 'POST' });
            setOtherWallet(res.pay_url);
            setNote(t('Счёт отправлен в чат с ботом. Нажмите там «Оплатить в Telegram» — кошелёк откроется с готовой суммой.'));
            openExternal(sent.chat_url);
            return;
          } catch (err) {
            setError(failText(err, t('Счёт в чат не отправился, открываем другой кошелёк')));
          }
        }
        openExternal(res.pay_url);
        setNote(t('Оплата открылась в новом окне. Когда она пройдёт, подписка обновится сама.'));
      }
    } catch (err) {
      if (!receipt.refused(err) && !payer.refused(err)) {
        setError(failText(err, t('Оплата не началась')));
      }
    } finally {
      setBusy(false);
    }
  };

  if (!step) {
    return (
      <main className="mn-page plans">
        <BackHead title={t('Тарифы')} />
        <p className="mn-muted">{error ?? t('Загружаем тарифы…')}</p>
      </main>
    );
  }
  if (step.at === 'ask') {
    return <MiniAsk />;
  }
  if (step.at === 'which') {
    return <MiniWhich />;
  }

  if (paying) {
    return (
      <main className="mn-page plans">
        <BackHead title={title} sub={t('Шаг {n} из {total}', { n: 2, total: 2 })} onBack={toTerms} />
        {offer && periodOffer ? (
          <button type="button" className="mn-card mn-picked press" onClick={toTerms}>
            <span className="mn-picked-text">
              <strong className="num">{summary}</strong>
              {targets.length > 1 || answer !== null ? <span>{renewing ? t('Продлить «{name}»', { name: subName(renewing, subs, site) }) : t('Новая подписка')}</span> : null}
            </span>
            <span className="mn-picked-edit">{t('Изменить')}</span>
          </button>
        ) : null}
        {saleLines.length > 0 || quoteNote || promoCutShown || leftover || leaving ? (
          <div className="mn-notes">
            {saleLines.map((line) => (
              <span key={line.label}>
                {line.label}: {MINUS}
                {starsMode && line.stars !== null ? stars(Math.abs(line.stars)) : money({ minor: Math.abs(line.amount.minor), currency: line.amount.currency })}
              </span>
            ))}
            {quoteNote ? <span>{quoteNote}</span> : null}
            {leftover ? <span className="mn-notes-strong">{leftover}</span> : null}
            {leaving ? <span className="mn-notes-strong">{leaving}</span> : null}
            {promoCutShown && q ? (
              <span>{t('Скидка по промокоду: {amount}', { amount: `${MINUS}${starsMode ? stars(promoStars) : money({ minor: promoMinor, currency: q.currency })}` })}</span>
            ) : null}
          </div>
        ) : null}
        <div className="mn-pay">
          <div className="mn-pay-head">
            <h2>{t('Способ оплаты')}</h2>
          </div>
          {q && methods.length === 0 ? (
            <p className="mn-muted small">
              {t('В мини-приложении оплатить сейчас нельзя.')}{' '}
              <button type="button" className="mn-link press" onClick={() => openExternal(`${window.location.origin}/cabinet/pay${asking ? `?sub=${target}` : ''}`)}>
                {t('Оплатить в кабинете на сайте')}
              </button>
            </p>
          ) : null}
          {methods.length > 0 ? (
            <div role="radiogroup" aria-label={t('Способ оплаты')} className="mn-terms">
              {methods.map((m) => {
                const hint = paymentHint(site, m, me.balance, q?.stars?.total ?? null);
                return (
                  <Fragment key={methodKey(m)}>
                    <button type="button" role="radio" aria-checked={chosen === m} className="mn-term mn-method press" disabled={!!m.unavailable} onClick={() => setMethod(methodKey(m))}>
                      <span className="mn-dot" aria-hidden="true" />
                      <PayIcon of={m} currency={site.currency} />
                      <span className="mn-term-text">
                        <strong className="mn-method-name">{m.title}</strong>
                        {hint ? <span className="mn-term-sub">{hint}</span> : null}
                      </span>
                    </button>
                    {chosen === m ? <AutopayTick chosen={chosen} agreed={agreed} onChange={setAgreed} disabled={busy || paid} mini /> : null}
                  </Fragment>
                );
              })}
            </div>
          ) : null}
        </div>
        {promoOn || promo || promoError || promoDays ? (
          <div className="mn-pay">
            {mine && !promo ? (
              <button
                type="button"
                className="mn-btn2 press"
                onClick={() => {
                  setPromoError(null);
                  setPromoDays(null);
                  setPromoInput(mine.code);
                  setPromo(mine.code);
                }}
              >
                {mineTitle(mine, money)}
              </button>
            ) : null}
            {promoOn || promo ? (
              <button type="button" className="mn-link mn-promo-toggle" aria-expanded={promoOpen} onClick={() => setPromoOpen(!promoOpen)}>
                {promo ? t('Промокод {code}', { code: promo }) : t('Есть промокод?')}
              </button>
            ) : null}
            {promoOpen && (promoOn || promo) ? (
              <form
                className="mn-promo"
                onSubmit={(e) => {
                  e.preventDefault();
                  if (promo) {
                    setPromo(null);
                    setPromoInput('');
                    return;
                  }
                  void applyPromo();
                }}
              >
                <input
                  value={promoInput}
                  onChange={(e) => {
                    setPromoInput(e.target.value.toUpperCase());
                    setPromoDays(null);
                  }}
                  placeholder={t('Промокод')}
                  aria-label={t('Промокод')}
                  disabled={!!promo || promoBusy}
                />
                <button type="submit" className="mn-btn2 press" disabled={promoBusy}>
                  {promo ? t('Убрать') : promoBusy ? t('Проверяем…') : t('Применить')}
                </button>
              </form>
            ) : null}
            {promoError ? <p className="mn-error">{promoError}</p> : null}
            {promoDays ? (
              <p className="mn-note" role="status">
                {t('Промокод {code} добавляет {days} к подписке, при оплате он не нужен.', { code: promoDays.code, days: dayCount(promoDays.days) })}{' '}
                <button type="button" className="mn-link press" onClick={() => navigate('/app/promo', { state: { promo: promoDays.code } })}>
                  {t('Добавить дни')}
                </button>
              </p>
            ) : null}
          </div>
        ) : null}
        {receipt.asks(chosen) ? <ReceiptEmail value={receipt.email} onChange={receipt.change} error={receipt.error} disabled={busy} ask={receipt.question(chosen)} mini /> : null}
        {payer.asks(chosen) ? <PayerPhone value={payer.phone} onChange={payer.change} error={payer.error} disabled={busy} mini /> : null}
        {problem && catalog ? <p className="mn-error">{problem}</p> : null}
        {status ? (
          <p role="status" className="mn-note">
            {status}
            {otherWallet && !paid ? (
              <>
                {' '}
                <button type="button" className="mn-link press" onClick={() => openExternal(otherWallet)}>
                  {t('Оплатить другим кошельком')}
                </button>
              </>
            ) : null}
          </p>
        ) : null}
        {stage === 'late' ? (
          <button type="button" className="mn-main mn-paybtn press" onClick={toHome}>
            {t('На главную')}
          </button>
        ) : (
          <button type="button" className="mn-main mn-paybtn press" onClick={() => void pay()} disabled={busy || paid || !chosen || !q}>
            {paid ? t('Оплачено') : busy ? t('Открываем оплату…') : payLabel(transition, totalText, inTelegramWallet)}
          </button>
        )}
      </main>
    );
  }

  return (
    <main className="mn-page plans">
      <BackHead title={title} sub={empty ? undefined : t('Шаг {n} из {total}', { n: 1, total: 2 })} onBack={answer === null ? undefined : toAsk} />
      {targets.length > 1 ? (
        <section aria-label={t('Что оплачиваем')} className="mn-pay">
          <div className="mn-pay-head">
            <h2>{t('Что оплачиваем')}</h2>
          </div>
          <div role="radiogroup" aria-label={t('Что оплачиваем')} className="mn-terms">
            {targets.map((item) => {
              const v = typeof item === 'number' ? targetView(subs, item, multi) : null;
              const state = v ? subState(v, me.client.status === 'blocked', site) : null;
              const note = state ? state.text : newTargetNote(subs, multi);
              return (
                <button key={String(item)} type="button" role="radio" aria-checked={target === item} className="mn-term press" onClick={() => pickTarget(item)}>
                  <span className="mn-dot" aria-hidden="true" />
                  <span className="mn-term-text">
                    <strong className="mn-target-name">{targetTitle(v, subs, multi, site)}</strong>
                    {note ? <span className={`mn-term-sub ${state?.tone ?? ''}`}>{note}</span> : null}
                  </span>
                </button>
              );
            })}
          </div>
        </section>
      ) : null}
      {!catalog ? <p className="mn-muted">{error ?? t('Загружаем тарифы…')}</p> : null}
      {empty ? <p className="mn-muted">{t('Тарифов пока нет.')}</p> : null}
      {!flat && categories.length > 1 ? (
        <div role="group" aria-label={t('Тип тарифа')} className={categories.length > 3 ? 'mn-seg flow many' : 'mn-seg flow'}>
          {categories.map((c) => (
            <button key={c.id} type="button" aria-pressed={offer?.category.id === c.id} onClick={() => pickOffer(categoryPick(offers, c.id, own, choice, featured))}>
              {c.name}
            </button>
          ))}
        </div>
      ) : null}
      {!flat && siblings.length > 1 ? (
        <div role="group" aria-label={t('Тариф')} className={siblings.length > 3 ? 'mn-seg flow many' : 'mn-seg flow'}>
          {siblings.map((o) => (
            <button key={o.tariff.id} type="button" aria-pressed={offer?.tariff.id === o.tariff.id} onClick={() => pickOffer(tariffPick(offers, o.tariff.id, own, choice, featured))}>
              {o.tariff.name}
            </button>
          ))}
        </div>
      ) : null}
      {description ? <TariffNote html={description} className="mn-desc" toggleClass="mn-more" onLink={openExternal} /> : null}
      {hidden ? (
        <div className="mn-notes" role="note">
          <span className={hidden.own ? undefined : 'mn-notes-strong'}>{hidden.text}</span>
        </div>
      ) : null}
      {transition && offer ? (
        <div className="mn-card mn-move" role="note">
          <strong>{t('Будет переход на тариф «{name}»', { name: offer.tariff.name })}</strong>
          <span>{transitionText(currentName)}</span>
        </div>
      ) : null}
      {pause ? (
        <div className="mn-card mn-move" role="note">
          <strong>{t('Продлить можно с {date}', { date: momentText(pause) })}</strong>
          <span>{t('Эту подписку уже продлевали недавно.')} {t('До этой даты новый срок не добавить. Подписка работает как обычно.')}</span>
        </div>
      ) : null}
      {(fromTrial && offer) || another || switching || limitBytes || limitNote || leftover || answered ? (
        <div className="mn-notes">
          {answered ? <span className="mn-notes-strong">{answered}</span> : null}
          {leftover ? <span className="mn-notes-strong">{leftover}</span> : null}
          {limitNote ? <span>{limitNote}</span> : null}
          {switching && offer ? <span>{t('Тариф сменится на «{name}»', { name: offer.tariff.name })}</span> : null}
          {fromTrial && offer ? (
            <span>
              {view.trial_name
                ? t('Пробный период «{trial}» закончится сразу после оплаты, тариф «{name}» начнёт действовать с даты оплаты', { trial: view.trial_name, name: offer.tariff.name })
                : t('Пробный период закончится сразу после оплаты, тариф «{name}» начнёт действовать с даты оплаты', { name: offer.tariff.name })}
            </span>
          ) : null}
          {another ? <span>{t('У новой подписки будет своя ссылка, текущие подписки останутся как есть')}</span> : null}
          {limitBytes ? (
            <span>
              {t('Трафик: {traffic} {reset}', { traffic: gbText(limitBytes), reset: resetPlan(offer?.tariff.traffic.reset ?? 'no_reset') })}
            </span>
          ) : null}
        </div>
      ) : null}
      {offerPromo ? <p className="mn-sale">{promoTitle(offerPromo)}</p> : null}
      {rows.length > 0 ? (
        <div role="radiogroup" aria-label={t('Срок')} className="mn-terms">
          {rows.map(({ offer: o, period: p }) => {
            const save = p.savings_percent;
            const note = termNote(flat, o);
            return (
              <button
                key={`${o.tariff.id}:${p.period_id}`}
                type="button"
                role="radio"
                aria-checked={offer?.tariff.id === o.tariff.id && period === p.period_id}
                className="mn-term press"
                onClick={() => (flat ? pickOffer(flatTerm(flat, o.tariff.id, choice, own)) : takePeriod(p.period_id))}
              >
                <span className="mn-dot" aria-hidden="true" />
                <span className="mn-term-text">
                  <span className="mn-term-top">
                    <strong>{termsTraffic(o) ? `${termName(p.months, p.days)} · ${periodGb(o, p)}` : termName(p.months, p.days)}</strong>
                    <span className="mn-term-price">
                      {p.promotion ? <s className="mn-old num">{money(p.promotion.full_price)}</s> : null}
                      <strong className="num">{money(p.price)}</strong>
                    </span>
                  </span>
                  <span className="mn-term-sub">
                    {p.days < SHORT_PERIOD_DAYS ? null : t('{price} в месяц', { price: money(p.per_month) })}
                    {p.promotion ? (
                      <span className="mn-save">
                        {p.days < SHORT_PERIOD_DAYS ? '' : ' · '}
                        {promoCut(p.promotion.percent)}
                      </span>
                    ) : null}
                    {save && !p.promotion ? <span className="mn-save"> · {t('выгоднее на {percent}%', { percent: save })}</span> : null}
                  </span>
                  {note ? <TgSpan html={note} className="mn-term-note" /> : null}
                </span>
              </button>
            );
          })}
        </div>
      ) : null}
      {pause ? null : extra && extra.max > 0 ? (
        <div className="mn-card mn-devs">
          <span className="mn-devs-text">
            <strong>{t('Устройства')}</strong>
            <span>
              {free === included ? t('{included} в тарифе, ещё до {max}', { included, max: extra.max }) : t('{free} без доплаты, ещё до {max}', { free, max: extra.max })}{' '}
              <span style={{ whiteSpace: 'nowrap' }}>
                {t('по {price} в месяц', { price: extraMonthly ? money(extraMonthly) : '' })}
              </span>
            </span>
            {ladder && !deviceCut ? <span>{ladder}</span> : null}
            {deviceCut ? (
              <span className="mn-devs-cut" aria-live="polite">
                {deviceCut.label}
              </span>
            ) : null}
            {fewer && now !== null ? (
              <span className="mn-devs-cut" aria-live="polite">
                {t('Устройств станет меньше: {n} вместо {now}.', { n: devices, now })}
              </span>
            ) : null}
          </span>
          <span className="mn-stepper">
            <button type="button" className="mn-circ press" aria-label={t('Меньше устройств')} aria-disabled={devices <= free} onClick={() => devices > free && takeDevices(devices - 1)}>
              {MINUS}
            </button>
            <span aria-live="polite">{devices}</span>
            <button type="button" className="mn-circ press" aria-label={t('Больше устройств')} aria-disabled={devices >= maxDevices} onClick={() => devices < maxDevices && takeDevices(devices + 1)}>
              +
            </button>
          </span>
        </div>
      ) : offer && now !== null && (devices !== included || fewer) ? (
        <div className="mn-card mn-devs">
          <span className="mn-devs-text">
            <strong>{t('Устройства')}</strong>
            {fewer ? <span className="mn-devs-cut">{t('Устройств станет меньше: {n} вместо {now}.', { n: devices, now })}</span> : <span>{t('Останутся как сейчас, без доплаты.')}</span>}
          </span>
          <span className="mn-stepper">
            <span>{devices}</span>
          </span>
        </div>
      ) : null}
      {error && catalog ? <p className="mn-error">{error}</p> : null}
      {denied ? (
        <p className="mn-error" role="alert">
          {denied}
        </p>
      ) : null}
      {offer ? (
        <button type="button" className="mn-main mn-paybtn press" onClick={toPay} disabled={!q || !periodOffer || pause !== null}>
          {pause ? t('Пока не продлить') : totalText ? t('Далее · {amount}', { amount: totalText }) : t('Далее')}
        </button>
      ) : null}
    </main>
  );
}
