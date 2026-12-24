import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Link, useLocation, useNavigate, useSearchParams } from 'react-router';
import { api, ApiError } from '../lib/api';
import { count, dateLong, days as dayCount, MINUS, type Money } from '../lib/format';
import { t } from '../lib/i18n';
import { planWithTerm } from '../lib/planTerm';
import { promoCut, promoOf, promoQuoteNote, promoTitle } from '../lib/promo';
import { leftoverText, momentText, movedText, pausedUntil } from '../lib/renewalRules';
import { supportTickets } from '../lib/support';
import { clientMoney, paymentHint } from './clientMoney';
import { AutopayTick } from './AutopayTick';
import { autopayOn, methodToPay } from './autopay';
import { answerTargets, buyStep, mayAsk, renewable, startOffers, stepKey } from './buyAsk';
import { BuyAsk, BuyWhich, WayBack } from './BuyWays';
import { Card, useCabinet } from './CabinetApp';
import { CancelPaymentButton, CancelPaymentError } from './CancelPayment';
import type { PayResult } from './extras';
import { gbText, ladderText, linesOf, periodGb, periodLimit, resetPlan, stars, termsTraffic, transitionText, type Catalog, type Quote, type QuoteLineView, TARIFF_BLOCKED, type TariffOffer } from './model';
import { waitTitle, type PaymentProgress } from './payments';
import { checkPromo, handedCode, mineTitle, promoFailText, useMinePromo } from './promo';
import { CABINET_SUB_KEY, useSubs } from './SubSwitch';
import { fullCategory, fullNote, NEWEST, newTargetNote, ownName, payTargets, remember, resolveTarget, subName, subState, targetTitle, targetView, withAsked, type PayTarget } from './subs';
import { freshPlans, hiddenNote, linkedTarget, openFor, plansFor, ruledFlat, ruledTargets, sellableTargets } from './renewPlans';
import { usePayWait, type PayWait } from './usePayWait';
import { methodKey } from '../lib/methods';
import { PayIcon } from '../lib/PayIcon';
import type { PayState } from '../lib/payWatch';
import { categoryOffers, categoryPick, deviceChoice, devicesNow, firstPick, flatFirst, flatPlans, flatTerm, forSale, offerById, offerCategories, offeredDevices, ownOf, plansNote, renewsCurrent, SHORT_PERIOD_DAYS, tariffPick, targetPick, termNote, type OfferPick } from '../lib/offers';
import { usePaymentConsent } from './Consent';
import { PayerPhone, usePayerPhone } from '../lib/payerPhone';
import { ReceiptEmail, useReceiptEmail } from '../lib/receiptEmail';
import { TariffNote, TgSpan } from '../lib/TgText';
import { usePlainPay } from '../lib/themeStyles';

const PAYMENT_KEY = 'sn.cabinet.payment';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function waitText(state: PayState): string {
  switch (state) {
    case 'paid':
      return t('Обновляем подписку…');
    case 'late':
      return t('Подписка обновится в ближайшее время, второй раз платить не нужно.');
    case 'review':
      return t('Проверяем платёж, подписка обновится в ближайшее время.');
    case 'failed':
      return t('Деньги не списаны или возвращены. Попробуйте ещё раз или выберите другой способ.');
    case 'ready':
      return t('Подписка обновлена.');
    case 'waiting':
      return t('Как только платёжная система подтвердит оплату, подписка обновится сама.');
  }
}

function monthsLabel(months: number, daysCount: number): string {
  return daysCount >= 28 ? count(months, 'месяц', 'месяца', 'месяцев') : count(daysCount, 'день', 'дня', 'дней');
}

function Waiting({ wait, bill, state }: { wait: PayWait; bill: PaymentProgress; state: PayState }) {
  return (
    <div className="cb-stack">
      <Card className="cb-wait" label={t('Оплата')}>
        <h1 className="cb-h1">{waitTitle(state)}</h1>
        <p className="cb-ink2" role="status">
          {waitText(state)}
        </p>
        {state === 'paid' ? null : (
          <div className="cb-btns">
            <Link to="/cabinet" className="cb-main">
              {t('В кабинет')}
            </Link>
            {state === 'waiting' && bill.pay_url ? (
              <a className="cb-second" href={bill.pay_url}>
                {t('Вернуться к оплате')}
              </a>
            ) : null}
            {state === 'waiting' && bill.status === 'pending' ? <CancelPaymentButton id={bill.payment_id} state={wait.cancel} /> : null}
            {state === 'failed' ? (
              <button type="button" className="cb-second" onClick={wait.drop}>
                {t('Выбрать заново')}
              </button>
            ) : null}
          </div>
        )}
        <CancelPaymentError state={wait.cancel} />
      </Card>
    </div>
  );
}

export function Pay() {
  usePlainPay();
  const { me, site } = useCabinet();
  const consent = usePaymentConsent(site);
  const receipt = useReceiptEmail(me);
  const payer = usePayerPhone();
  const navigate = useNavigate();
  const location = useLocation();
  const [params] = useSearchParams();
  const [catalog, setCatalog] = useState<Catalog | null>(null);
  const subs = useSubs();
  const multi = me.multi_subscriptions === true;
  const [target, setTarget] = useState<PayTarget | null>(null);
  const [tariffId, setTariffId] = useState<number | null>(null);
  const [period, setPeriod] = useState<number | null>(null);
  const [devices, setDevices] = useState<number>(0);
  const promoOn = me.promo_codes === true;
  const [handed] = useState(() => (promoOn ? handedCode(location.state) : null));
  const [promoInput, setPromoInput] = useState(handed ?? '');
  const [promo, setPromo] = useState<string | null>(handed);
  const [promoError, setPromoError] = useState<string | null>(null);
  const [promoDays, setPromoDays] = useState<{ code: string; days: number } | null>(null);
  const [promoBusy, setPromoBusy] = useState(false);
  const mine = useMinePromo(promoOn && tariffId !== null, tariffId);
  const [quote, setQuote] = useState<Quote | null>(null);
  const [quoteError, setQuoteError] = useState<string | null>(null);
  const [tariffBlocked, setTariffBlocked] = useState(false);
  const [method, setMethod] = useState<string | null>(null);
  const [agreed, setAgreed] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const issued = useCallback(async (id: number | null) => {
    if (id !== null) {
      remember(CABINET_SUB_KEY, id);
    }
  }, []);
  const wait = usePayWait(PAYMENT_KEY, issued);
  const leaving = useRef(false);
  const seq = useRef(0);
  const touched = useRef(params.has('tariff'));
  const asking = mayAsk(me);
  const opened = useRef(!asking);
  const linked = useRef(false);

  useEffect(() => {
    api<Catalog>(params.get('payment') || asking ? '/api/client/catalog' : '/api/client/catalog?step=opened')
      .then(setCatalog)
      .catch((err) => setError(failText(err, t('Тарифы не загрузились'))));
  }, []);

  const list = subs.list ?? [];
  const options = me.options !== false;
  const common = useMemo(() => (catalog ? forSale(catalog.tariffs, catalog.currency, options) : []), [catalog, options]);
  const rule = (multi && catalog?.renewal) || null;
  const step = asking && (!catalog || subs.list === undefined) ? null : buyStep(me, list, freshPlans(common, rule), params, params.has('payment'));
  const answer = step?.at === 'plans' ? step.answer : null;
  const shown = step?.at === 'plans' || step?.at === 'plain';
  const key = stepKey(step);
  const [seen, setSeen] = useState(key);
  if (seen !== key) {
    setSeen(key);
    setTarget(null);
    setTariffId(null);
    setQuote(null);
    setQuoteError(null);
    setTariffBlocked(false);
    setError(null);
  }
  const base = offerById(common, tariffId);
  const full = useMemo(() => (rule ? null : fullCategory(list, multi, base?.category)), [rule, list, multi, base]);
  const each = site.trial?.each === true;
  const asked: PayTarget | null = params.get('sub') === 'new' ? 'new' : (subs.chosen?.subscription.id ?? null);
  const targets = useMemo(
    () => withAsked(rule ? ruledTargets(list, common, rule, each, answer) : answer === null ? sellableTargets(payTargets(list, multi, full, each), common) : answerTargets(list, full, each, answer), list, answer === null ? asked : null),
    [rule, common, list, multi, full, each, answer, asked],
  );

  useLayoutEffect(() => {
    if (shown && subs.list !== undefined && target === null) {
      setTarget(resolveTarget(targets, subs.list, multi, answer ?? asked));
    }
  }, [shown, subs.list, target, targets, multi, answer, asked]);

  useEffect(() => {
    if (opened.current || !shown || params.has('payment')) {
      return;
    }
    opened.current = true;
    api('/api/client/catalog?step=opened').catch(() => undefined);
  }, [shown, params]);

  const scrolled = useRef(key);
  useEffect(() => {
    if (scrolled.current !== key) {
      scrolled.current = key;
      seq.current += 1;
      window.scrollTo(0, 0);
    }
  }, [key]);

  const live = subs.list === undefined || target === null ? undefined : targetView(list, target, multi);
  const plain = useMemo(() => plansFor(common, rule, target, list), [common, rule, target, list]);
  const offers = useMemo(() => offeredDevices(plain, live, options), [plain, live, options]);
  const picked = offerById(offers, tariffId);

  const categories = useMemo(() => offerCategories(offers), [offers]);
  const siblings = useMemo(() => categoryOffers(offers, picked?.category.id), [offers, picked]);
  const flat = useMemo(() => (catalog ? (rule ? ruledFlat(plain, offers, catalog.currency) : flatPlans(offers, catalog.currency)) : null), [catalog, rule, plain, offers]);
  const featured = catalog?.featured ?? null;

  const current = live ? offerById(offers, live.subscription.tariff_id) : null;
  const own = ownOf(live);

  useLayoutEffect(() => {
    if (!catalog || live === undefined || tariffId !== null) {
      return;
    }
    const link = { tariffId: Number(params.get('tariff')), periodId: Number(params.get('period')) };
    if (target !== null && answer === null && !linked.current) {
      const base = targets.includes(target) ? target : resolveTarget(targets, list, multi, asked);
      const next = linkedTarget(list, common, rule, targets, base, link.tariffId);
      if (next !== target) {
        setTarget(next);
        return;
      }
    }
    const start = flat
      ? flatFirst(startOffers(list, flat, answer, link.tariffId), ownOf(live), link, featured)
      : firstPick(startOffers(list, offers, answer, link.tariffId), ownOf(live), link, featured);
    if (!start) {
      return;
    }
    linked.current = true;
    setTariffId(start.tariffId);
    setPeriod(start.periodId);
    setDevices(start.devices);
  }, [catalog, flat, live, tariffId, offers, params, featured, answer, subs.list, rule, target, targets, asked]);

  useLayoutEffect(() => {
    if (target !== null && tariffId !== null && !picked) {
      setTariffId(null);
    }
  }, [target, tariffId, picked]);

  const offer: TariffOffer | null = picked;
  const included = offer?.tariff.devices.included ?? 0;
  const extra = offer?.tariff.devices.extra ?? null;
  const devs = offer ? deviceChoice(offer, own) : null;
  const free = devs?.free ?? included;
  const maxDevices = free + (devs?.sellable ?? 0);
  const now = offer ? devicesNow(offer, own) : null;
  const fewer = now !== null && devices < now;
  const periodOffer = offer?.periods.find((p) => p.period_id === period) ?? null;
  const rows = flat ? flat.flatMap((o) => o.periods.slice(0, 1).map((p) => ({ offer: o, period: p }))) : offer ? offer.periods.map((p) => ({ offer, period: p })) : [];
  const offerPromo = promoOf(rows.map((row) => row.period));
  const description = offer ? plansNote(flat, offer) : '';
  const subscriptionId = typeof target === 'number' ? target : null;
  const pause = pausedUntil(live?.renewal_from, renewsCurrent(current, offer), live?.subscription.kind === 'trial');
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

  const chooseTarget = (next: PayTarget) => {
    if (next === target) {
      return;
    }
    setTarget(next);
    const nextView = targetView(list, next, multi);
    apply(targetPick(offeredDevices(plansFor(common, rule, next, list), nextView, options), ownOf(nextView), choice, featured));
    if (typeof next === 'number') {
      remember(CABINET_SUB_KEY, next);
    }
  };

  const moveTo = (next: PayTarget) => {
    const nextView = targetView(list, next, multi);
    setTarget(next);
    const nextOffer = offerById(offeredDevices(openFor(common, next), nextView, options), tariffId);
    if (nextOffer) {
      const kept = deviceChoice(nextOffer, ownOf(nextView));
      setDevices(kept.free + kept.suggested);
    }
  };

  const keptId = typeof answer === 'number' ? answer : (subs.chosen?.subscription.id ?? null);
  useEffect(() => {
    if (!full || target === null || full.some((v) => v.subscription.id === target)) {
      return;
    }
    const next = full.find((v) => v.subscription.id === keptId) ?? full[0];
    if (next) {
      moveTo(next.subscription.id);
    }
  }, [full, target, keptId, common, options, tariffId]);

  useEffect(() => {
    if (answer !== null && !full && target !== null && !targets.includes(target)) {
      moveTo(resolveTarget(targets, list, multi, answer));
    }
  }, [answer, full, target, targets]);

  useEffect(() => {
    if (!offer || !periodOffer) {
      return;
    }
    const mine = ++seq.current;
    if (pause) {
      setQuote(null);
      setQuoteError(null);
      return;
    }
    const timer = window.setTimeout(async () => {
      try {
        const q = await api<Quote>(`/api/client/quote${method ? '?step=checkout' : touched.current ? '?step=picked' : ''}`, {
          method: 'POST',
          body: {
            tariff_id: offer.tariff.id,
            period_id: periodOffer.period_id,
            extra_devices: Math.max(0, devices - free),
            subscription_id: subscriptionId,
            promo_code: promo,
          },
        });
        if (mine !== seq.current) {
          return;
        }
        setQuote(q);
        setTariffBlocked(false);
        setQuoteError(null);
        setPromoError(null);
      } catch (err) {
        if (mine !== seq.current) {
          return;
        }
        if (promo && err instanceof ApiError && (err.code.startsWith('promo') || err.code === 'module.invalid')) {
          setPromoError(err.message);
          setPromo(null);
          return;
        }
        const refused = err instanceof ApiError && err.code === TARIFF_BLOCKED;
        setTariffBlocked(refused);
        if (refused) {
          setQuote(null);
        }
        setQuoteError(failText(err, t('Сумма не посчиталась')));
      }
    }, 150);
    return () => window.clearTimeout(timer);
  }, [offer, periodOffer, devices, free, subscriptionId, promo, method !== null, pause]);

  const methods = quote?.methods ?? [];
  const chosen = methods.find((m) => methodKey(m) === method && !m.unavailable) ?? methods.find((m) => !m.unavailable) ?? null;
  const starsMode = chosen?.kind === 'stars';

  useEffect(() => {
    if (leaving.current && wait.state === 'ready') {
      navigate('/cabinet');
    }
  }, [wait.state, navigate]);

  if (error && !catalog) {
    return (
      <p className="cb-error cb-pad" role="alert">
        {error}
      </p>
    );
  }
  const waiting = wait.bill && wait.state ? <Waiting wait={wait} bill={wait.bill} state={wait.state} /> : null;
  if ((step?.at === 'ask' || step?.at === 'which') && (waiting || !wait.checking)) {
    return waiting ?? (step.at === 'ask' ? <BuyAsk list={list} /> : <BuyWhich list={list} />);
  }
  if (!catalog || live === undefined) {
    return <p className="cb-muted cb-pad">{t('Загружаем тарифы…')}</p>;
  }
  if (offers.length === 0) {
    return <p className="cb-muted cb-pad">{t('Тарифов пока нет: оператор ещё не открыл продажи.')}</p>;
  }

  const blocked = me.client.status === 'blocked' || live?.status === 'blocked';
  const fromTrial = !!live && live.subscription.kind === 'trial';
  const sameCategory = renewsCurrent(current, offer);
  const switching = sameCategory === true && !fromTrial && !!current && !!offer && current.tariff.id !== offer.tariff.id;
  const change = !!live && !!offer && (fromTrial || (sameCategory === null ? quote?.kind === 'change' : !sameCategory));
  const transition = change && !fromTrial;
  const expired = live?.status === 'expired';
  const expire = live?.subscription.mirror.expire_at ?? null;
  const another = !live && list.length > 0;
  const title = !live ? (another ? t('Новая подписка') : t('Покупка подписки')) : fromTrial ? t('Оплата подписки') : transition ? t('Переход на другой тариф') : t('Продление подписки');
  const currentName = live && (list.length > 1 || ownName(live)) ? subName(live, list, site) : (current?.tariff.name ?? live?.tariff?.name ?? null);
  const nextName = offer?.tariff.name ?? t('новый тариф');
  const withSwitch = (text: string) => (switching ? `${text} ${t('Тариф сменится на «{name}».', { name: nextName })}` : text);
  const lead: { text: ReactNode; tone: string } = blocked
    ? { text: t('Подписка заблокирована, оплата недоступна. Напишите в поддержку.'), tone: 'bad' }
    : !live
      ? {
          text: another ? t('Подписка начнёт работать сразу после оплаты, у неё будет своя ссылка. Текущие подписки останутся как есть.') : t('Подписка начнёт работать сразу после оплаты.'),
          tone: 'muted',
        }
      : fromTrial
        ? {
            text: live.trial_name
              ? t('Пробный период «{trial}» закончится сразу после оплаты, тариф «{name}» начнёт действовать с даты оплаты.', { trial: live.trial_name, name: nextName })
              : t('Пробный период закончится сразу после оплаты, тариф «{name}» начнёт действовать с даты оплаты.', { name: nextName }),
            tone: 'muted',
          }
        : transition
          ? {
              text: (
                <>
                  <strong>{t('Будет переход на тариф «{name}».', { name: nextName })}</strong> {transitionText(currentName)}
                </>
              ),
              tone: 'warn',
            }
          : pause
            ? {
                text: expire
                  ? t('Сейчас: {name} до {date}. Эту подписку уже продлевали, снова можно с {from}.', { name: currentName ?? t('текущий тариф'), date: dateLong(expire, true), from: dateLong(pause) })
                  : t('Эту подписку уже продлевали, снова можно с {from}.', { from: dateLong(pause) }),
                tone: 'muted',
              }
            : expired
            ? {
                text: withSwitch(
                  answer !== null && list.length > 1 && currentName
                    ? t('Подписка «{name}» закончилась {date}. Новый срок начнётся с даты оплаты.', { name: currentName, date: expire ? dateLong(expire, false) : '' })
                    : t('Подписка закончилась {date}. Новый срок начнётся с даты оплаты.', { date: expire ? dateLong(expire, false) : '' }),
                ),
                tone: 'muted',
              }
            : {
                text: withSwitch(
                  expire
                    ? t('Сейчас: {name} до {date}. Новый срок добавится к текущему.', { name: currentName ?? t('текущий тариф'), date: dateLong(expire, true) })
                    : t('Сейчас: {name}. Новый срок добавится к текущему.', { name: currentName ?? t('текущий тариф') }),
                ),
                tone: 'muted',
              };

  const limitNote = answer !== null && answer === target ? null : fullNote(full, offer?.category);
  const limit = offer ? periodLimit(offer, periodOffer) : 0;
  const trafficNote = limit ? t('Трафик: {traffic} {plan}.', { traffic: gbText(limit), plan: resetPlan(offer?.tariff.traffic.reset ?? 'no_reset') }) : null;

  const priceOf = clientMoney(site);
  const extraMonthly: Money | null = extra ? { minor: catalog.currency === 'RUB' ? (extra.monthly.rub ?? 0) : (extra.monthly.usd ?? 0), currency: catalog.currency } : null;

  const q = quote?.quote ?? null;
  const quoteNote = promoQuoteNote(quote?.promotion);
  const leftover = blocked ? null : leftoverText(quote?.leftover, gbText);
  const moved = blocked ? null : movedText(quote?.moved, gbText);
  const hidden = hiddenNote(common, target, offer, quote?.leaves_hidden);
  const totalText = starsMode && q?.stars ? stars(q.stars.total) : q ? priceOf(q.total) : '';
  const deviceCut = q ? (linesOf(q.lines, 'device_discount')[0] ?? null) : null;
  const ladder = ladderText(offer?.tariff.device_discounts);
  const cutText = (line: QuoteLineView) => `${MINUS}${starsMode && line.stars !== null ? stars(Math.abs(line.stars)) : priceOf({ minor: Math.abs(line.amount.minor), currency: line.amount.currency })}`;
  const after =
    quote?.expire_preview && !blocked
      ? change || switching || !live
        ? t('{name} будет действовать до {date}.', { name: offer?.tariff.name ?? t('Подписка'), date: dateLong(quote.expire_preview, true) })
        : t('Подписка продлится до {date}.', { date: dateLong(quote.expire_preview, true) })
      : null;

  const renewalNote =
    chosen?.method === 'subscription' && !blocked
      ? t('Дальше платёжная система будет сама списывать эту сумму в начале каждого срока. Отключить можно в кабинете и в боте, подписка доработает оплаченный срок.')
      : autopayOn(chosen, agreed) && chosen?.renewal && !blocked
        ? t('Автопродление включено: дальше {amount} {every}.', { amount: priceOf(chosen.renewal.amount), every: chosen.renewal.every })
        : null;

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
      const res = await api<PayResult>('/api/client/checkout', {
        method: 'POST',
        body: {
          email: email ?? undefined,
          phone: phone ?? undefined,
          payment_consents: consents,
          no_receipt: receipt.declined(chosen) || undefined,
          cart: { tariff_id: offer.tariff.id, period_id: periodOffer.period_id, extra_devices: Math.max(0, devices - free), subscription_id: subscriptionId, promo_code: promo },
          provider: chosen.provider,
          method: methodToPay(chosen, agreed),
          return_url: `${window.location.origin}/cabinet/pay`,
        },
      });
      consent.reset();
      if (another) {
        remember(CABINET_SUB_KEY, NEWEST);
      }
      if (res.type === 'redirect') {
        wait.leave(res.payment_id);
        window.location.href = res.pay_url;
        return;
      }
      leaving.current = true;
      wait.paid(res.payment_id);
    } catch (err) {
      if (!receipt.refused(err) && !payer.refused(err) && !consent.refused(err)) {
        setError(failText(err, t('Оплата не началась')));
      }
    } finally {
      setBusy(false);
    }
  };

  if (waiting) {
    return waiting;
  }

  return (
    <div className="cb-pay">
      <header className="cb-pay-head">
        {answer === null ? null : <WayBack several={renewable(list).length > 1} />}
        <h1 className="cb-title">{title}</h1>
        <p className={`cb-lead ${lead.tone}`}>{lead.text}</p>
        {limitNote ? <p className="cb-muted">{limitNote}</p> : null}
        {trafficNote ? <p className="cb-muted">{trafficNote}</p> : null}
      </header>
      <div className="cb-cols">
        <div className="cb-col left">
          {targets.length > 1 ? (
            <Card className="cb-pick" label={t('Что оплачиваем')}>
              <h2 className="cb-h2">{t('Что оплачиваем')}</h2>
              <div role="radiogroup" aria-label={t('Что оплачиваем')} className="cb-method-grid">
                {targets.map((item) => {
                  const view = typeof item === 'number' ? targetView(list, item, multi) : null;
                  const state = view ? subState(view, me.client.status === 'blocked', site) : null;
                  const note = state ? state.text : newTargetNote(list, multi);
                  return (
                    <button key={String(item)} type="button" role="radio" aria-checked={target === item} className="cb-method cb-target" onClick={() => chooseTarget(item)}>
                      <span className="cb-radio" aria-hidden="true" />
                      <span className="cb-method-text">
                        <strong>{targetTitle(view, list, multi, site)}</strong>
                        {note ? <span className={`cb-target-note ${state?.tone ?? 'muted'}`}>{note}</span> : null}
                      </span>
                    </button>
                  );
                })}
              </div>
            </Card>
          ) : null}
          <Card className="cb-pick" label={flat ? t('Срок') : t('Тариф и срок')}>
            <div className="cb-row wrap">
              <h2 className="cb-h2">{flat ? t('Срок') : t('Тариф и срок')}</h2>
              {!flat && categories.length > 1 ? (
                <div role="group" aria-label={t('Тип тарифа')} className={categories.length > 3 ? 'cb-cats many' : 'cb-cats'}>
                  {categories.map((c) => (
                    <button key={c.id} type="button" aria-pressed={offer?.category.id === c.id} onClick={() => pickOffer(categoryPick(offers, c.id, own, choice, featured))}>
                      {c.name}
                    </button>
                  ))}
                </div>
              ) : null}
            </div>
            {!flat && siblings.length > 1 ? (
              <div role="group" aria-label={t('Тариф')} className={siblings.length > 3 ? 'cb-cats cb-tariffs many' : 'cb-cats cb-tariffs'}>
                {siblings.map((o) => (
                  <button key={o.tariff.id} type="button" aria-pressed={offer?.tariff.id === o.tariff.id} onClick={() => pickOffer(tariffPick(offers, o.tariff.id, own, choice, featured))}>
                    {o.tariff.name}
                  </button>
                ))}
              </div>
            ) : null}
            {hidden ? (
              <p className={hidden.own ? 'cb-muted' : 'cb-leftover'} role="note">
                {hidden.text}
              </p>
            ) : null}
            {description ? <TariffNote html={description} className="cb-desc" toggleClass="cb-more" /> : null}
            {offerPromo ? <p className="cb-sale">{promoTitle(offerPromo)}</p> : null}
            <div role="radiogroup" aria-label={t('Срок')} className={starsMode ? 'cb-terms wide' : 'cb-terms'}>
              {rows.map(({ offer: o, period: p }) => {
                const save = starsMode ? p.stars_savings_percent : p.savings_percent;
                const monthly = flat ? p.days >= SHORT_PERIOD_DAYS : !!save;
                const better = !!save && !p.promotion;
                const note = termNote(flat, o);
                return (
                  <button
                    key={`${o.tariff.id}:${p.period_id}`}
                    type="button"
                    role="radio"
                    aria-checked={offer?.tariff.id === o.tariff.id && period === p.period_id}
                    className="cb-term-card"
                    onClick={() => (flat ? pickOffer(flatTerm(flat, o.tariff.id, choice, own)) : takePeriod(p.period_id))}
                  >
                    <span className="cb-term-name">{monthsLabel(p.months, p.days)}</span>
                    {termsTraffic(o) ? <span className="cb-term-gb">{periodGb(o, p)}</span> : null}
                    {p.promotion ? (
                      <span className="cb-term-old">
                        <s>{starsMode && p.promotion.full_stars ? stars(p.promotion.full_stars) : priceOf(p.promotion.full_price)}</s> <strong>{promoCut(p.promotion.percent)}</strong>
                      </span>
                    ) : null}
                    <span className="cb-term-price">{starsMode && p.stars ? stars(p.stars) : priceOf(p.price)}</span>
                    {monthly || better ? (
                      <span className="cb-term-save">
                        {monthly ? <span className="cb-muted">{t('{price} в месяц', { price: starsMode && p.stars_per_month ? stars(p.stars_per_month) : priceOf(p.per_month) })}</span> : null}
                        {better ? <strong>{t('Выгоднее на {percent}%', { percent: save })}</strong> : null}
                      </span>
                    ) : null}
                    {note ? <TgSpan html={note} className="cb-term-note" /> : null}
                  </button>
                );
              })}
            </div>
          </Card>

          {pause ? null : extra && extra.max > 0 ? (
            <Card className="cb-devs" label={t('Устройства')}>
              <span className="cb-devs-text">
                <h2 className="cb-h2">{t('Устройства')}</h2>
                <span className="cb-muted">
                  {free === included
                    ? t('В тариф входят {included}, ещё {max} можно докупить по {price} в месяц.', {
                        included,
                        max: extra.max,
                        price: starsMode && extra.monthly_stars ? stars(extra.monthly_stars) : extraMonthly ? priceOf(extraMonthly) : '',
                      })
                    : t('Без доплаты остаётся {free}, ещё {max} можно докупить по {price} в месяц.', {
                        free,
                        max: extra.max,
                        price: starsMode && extra.monthly_stars ? stars(extra.monthly_stars) : extraMonthly ? priceOf(extraMonthly) : '',
                      })}
                </span>
                {ladder ? <span className="cb-muted">{ladder}</span> : null}
                {deviceCut ? (
                  <span className="cb-devs-cut" aria-live="polite">
                    {deviceCut.label}
                  </span>
                ) : null}
                {fewer && now !== null ? (
                  <span className="cb-devs-cut" aria-live="polite">
                    {t('Устройств станет меньше: {n} вместо {now}.', { n: devices, now })}
                  </span>
                ) : null}
              </span>
              <span className="cb-stepper">
                <button type="button" aria-label={t('Меньше устройств')} aria-disabled={devices <= free} onClick={() => devices > free && takeDevices(devices - 1)}>
                  {MINUS}
                </button>
                <span aria-live="polite">{devices}</span>
                <button type="button" aria-label={t('Больше устройств')} aria-disabled={devices >= maxDevices} onClick={() => devices < maxDevices && takeDevices(devices + 1)}>
                  +
                </button>
              </span>
            </Card>
          ) : offer && now !== null && (devices !== included || fewer) ? (
            <Card className="cb-devs" label={t('Устройства')}>
              <span className="cb-devs-text">
                <h2 className="cb-h2">{t('Устройства')}</h2>
                {fewer ? (
                  <span className="cb-devs-cut">{t('Устройств станет меньше: {n} вместо {now}.', { n: devices, now })}</span>
                ) : (
                  <span className="cb-muted">{t('Останутся как сейчас, без доплаты.')}</span>
                )}
              </span>
              <span className="cb-stepper">
                <span>{devices}</span>
              </span>
            </Card>
          ) : null}

          {pause || tariffBlocked ? null : (
            <Card className="cb-methods" label={t('Способ оплаты')}>
              <h2 className="cb-h2">{t('Способ оплаты')}</h2>
              {methods.length === 0 && quote ? <p className="cb-muted">{t('Здесь пока нет способов оплаты. Напишите в поддержку — подскажем, как оплатить.')}</p> : null}
              <div role="radiogroup" aria-label={t('Способ оплаты')} className="cb-method-grid">
                {methods.map((m) => {
                  const off = !!m.unavailable;
                  const sel = chosen === m;
                  const hint = paymentHint(site, m, me.balance);
                  return (
                    <button
                      key={methodKey(m)}
                      type="button"
                      role="radio"
                      aria-checked={sel}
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
              <AutopayTick chosen={chosen} agreed={agreed} onChange={setAgreed} disabled={busy} />
            </Card>
          )}
        </div>

        <div className="cb-col right">
          {pause && !blocked ? (
            <Card className="cb-total" label={t('Продление')}>
              <h2 className="cb-h2">{t('Продлить можно с {date}', { date: momentText(pause) })}</h2>
              <p className="cb-muted">{t('До этой даты новый срок не добавить. Подписка работает как обычно.')}</p>
              <Link to="/cabinet" className="cb-second">
                {t('В кабинет')}
              </Link>
            </Card>
          ) : (
            <Card className="cb-total" label={t('Итого')}>
              <h2 className="cb-h2">{t('Итого')}</h2>
              {q && offer && periodOffer
                ? (() => {
                    const periodLine = q.lines.find((l) => l.kind.type === 'period') ?? null;
                    const extraLines = linesOf(q.lines, 'extra_devices');
                    const extraStars = extraLines.reduce((sum, l) => sum + (l.stars ?? 0), 0);
                    const extraMinor = extraLines.reduce((sum, l) => sum + l.amount.minor, 0);
                    return (
                      <>
                        <div className="cb-line">
                          <span>{flat ? monthsLabel(periodOffer.months, periodOffer.days) : planWithTerm(offer.tariff.name, monthsLabel(periodOffer.months, periodOffer.days), periodOffer.days)}{termsTraffic(offer) ? ` · ${periodGb(offer, periodOffer)}` : ''}</span>
                          <span className="num">{periodLine ? (starsMode && periodLine.stars !== null ? stars(periodLine.stars) : priceOf(periodLine.amount)) : ''}</span>
                        </div>
                        {extra && extra.max > 0 ? (
                          <div className="cb-line">
                            <span>{t('Доп. устройства: {n}', { n: Math.max(0, devices - free) })}</span>
                            <span className="num">{starsMode ? stars(extraStars) : priceOf({ minor: extraMinor, currency: q.currency })}</span>
                          </div>
                        ) : null}
                      </>
                    );
                  })()
                : null}
              {q
                ? [...linesOf(q.lines, 'promotion'), ...linesOf(q.lines, 'device_discount'), ...linesOf(q.lines, 'adjustment')]
                    .filter((line) => (starsMode ? (line.stars ?? 0) !== 0 : line.amount.minor !== 0))
                    .map((line) => (
                      <div key={`${line.kind.type}:${line.label}`} className="cb-line">
                        <span>{line.label}</span>
                        <span className="num">{cutText(line)}</span>
                      </div>
                    ))
                : null}
              {promoOn || promo ? (
                <form
                  className="cb-promo"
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
                  <label className="cb-promo-field">
                    <span className="sr-only">{t('Промокод')}</span>
                    <input
                      value={promoInput}
                      onChange={(e) => {
                        setPromoInput(e.target.value.toUpperCase());
                        setPromoDays(null);
                      }}
                      placeholder={t('Промокод')}
                      maxLength={40}
                      disabled={!!promo || promoBusy}
                    />
                  </label>
                  <button type="submit" className="cb-second" disabled={promoBusy}>
                    {promo ? t('Убрать') : promoBusy ? t('Проверяем…') : t('Применить')}
                  </button>
                </form>
              ) : null}
              {mine && !promo ? (
                <button
                  type="button"
                  className="cb-second"
                  onClick={() => {
                    setPromoError(null);
                    setPromoDays(null);
                    setPromoInput(mine.code);
                    setPromo(mine.code);
                  }}
                >
                  {mineTitle(mine, priceOf)}
                </button>
              ) : null}
              {promoError ? <p className="cb-error">{promoError}</p> : null}
              {quoteNote ? <p className="cb-muted">{quoteNote}</p> : null}
              {promoDays ? (
                <div className="cb-ask" role="status">
                  <p>{t('Промокод {code} добавляет {days} к подписке, при оплате он не нужен.', { code: promoDays.code, days: dayCount(promoDays.days) })}</p>
                  <span className="cb-ask-btns">
                    <button type="button" className="cb-main sm" onClick={() => navigate(subs.link('/cabinet'), { state: { promo: promoDays.code } })}>
                      {t('Добавить дни')}
                    </button>
                  </span>
                </div>
              ) : null}
              <div className="cb-due">
                <strong>{t('К оплате')}</strong>
                <span className="cb-due-sum">{totalText}</span>
              </div>
              {moved ? (
                <p className="cb-muted" role="status">
                  {moved}
                </p>
              ) : null}
              {leftover ? (
                <p className="cb-leftover" role="status">
                  {leftover}
                </p>
              ) : null}
              {quoteError ? (
                <p className="cb-error" role="alert">
                  {quoteError}
                </p>
              ) : null}
              {error ? (
                <p className="cb-error" role="alert">
                  {error}
                </p>
              ) : null}
              {receipt.asks(chosen) ? <ReceiptEmail value={receipt.email} onChange={receipt.change} error={receipt.error} disabled={busy} ask={receipt.question(chosen)} /> : null}
              {payer.asks(chosen) ? <PayerPhone value={payer.phone} onChange={payer.change} error={payer.error} disabled={busy} /> : null}
              {!blocked && consent.tick(busy)}
              {blocked ? (
                supportTickets(site) ? (
                  <Link className="cb-main big" to="/cabinet/help">
                    {t('Написать в поддержку')}
                  </Link>
                ) : site.support_url ? (
                  <a className="cb-main big" href={site.support_url} target="_blank" rel="noreferrer">
                    {t('Написать в поддержку')}
                  </a>
                ) : null
              ) : (
                <button type="button" className="cb-main big" onClick={() => void pay()} disabled={busy || !chosen || !q}>
                  {busy ? t('Открываем оплату…') : transition ? t('Перейти и оплатить {amount}', { amount: totalText }) : t('Оплатить {amount}', { amount: totalText })}
                </button>
              )}
              {after ? <p className="cb-small cb-muted">{after}</p> : null}
              {renewalNote ? <p className="cb-small cb-muted">{renewalNote}</p> : null}
            </Card>
          )}
        </div>
      </div>
    </div>
  );
}
