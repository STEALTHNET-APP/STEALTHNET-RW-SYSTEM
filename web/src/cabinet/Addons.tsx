import { useCallback, useEffect, useRef, useState } from 'react';
import { Link, useSearchParams } from 'react-router';
import { api, ApiError } from '../lib/api';
import { dateLong, MINUS } from '../lib/format';
import { t } from '../lib/i18n';
import { balanceShortfall, clientMoney } from './clientMoney';
import { addonItem, addonLadder, daysText, doneText, firstKind, leftoverText, offerUrl, spentText, type AddonChoice, type AddonKind, type AddonsOffer, type ItemQuote, type PayResult } from './extras';
import { Card, useCabinet } from './CabinetApp';
import { RemoveDevice } from './RemoveDevice';
import { CancelPaymentButton, CancelPaymentError } from './CancelPayment';
import { linesOf, stars } from './model';
import { waitTitle } from './payments';
import { SubSwitch, useSubs } from './SubSwitch';
import { ownName, subName } from './subs';
import { usePayWait } from './usePayWait';
import { methodKey } from '../lib/methods';
import { PayIcon } from '../lib/PayIcon';
import type { PayState } from '../lib/payWatch';
import { usePaymentConsent } from './Consent';
import { PayerPhone, usePayerPhone } from '../lib/payerPhone';
import { ReceiptEmail, useReceiptEmail } from '../lib/receiptEmail';
import { usePlainPay } from '../lib/themeStyles';

const ADDON_KEY = 'sn.cabinet.addon';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function waitText(state: PayState, done: string | null): string {
  switch (state) {
    case 'paid':
      return t('Обновляем лимит…');
    case 'late':
      return t('Лимит обновится в ближайшее время, второй раз платить не нужно.');
    case 'review':
      return t('Проверяем платёж, лимит обновится в ближайшее время.');
    case 'failed':
      return t('Деньги не списаны или возвращены. Попробуйте ещё раз или выберите другой способ.');
    case 'ready':
      return done ?? t('Лимит подписки обновлён.');
    case 'waiting':
      return t('Как только платёжная система подтвердит оплату, лимит обновится сам.');
  }
}

export function AddonsPage() {
  usePlainPay();
  const { me, site, phone } = useCabinet();
  const money = clientMoney(site);
  const consent = usePaymentConsent(site);
  const receipt = useReceiptEmail(me);
  const payer = usePayerPhone();
  const [params] = useSearchParams();
  const [asked] = useState(() => params.get('kind'));
  const subs = useSubs();
  const live = subs.list === undefined ? undefined : subs.chosen;
  const [offer, setOffer] = useState<AddonsOffer | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [kind, setKind] = useState<AddonKind>('devices');
  const [count, setCount] = useState(1);
  const [pack, setPack] = useState<number | null>(null);
  const [quote, setQuote] = useState<ItemQuote | null>(null);
  const [method, setMethod] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const [removed, setRemoved] = useState(0);
  const seq = useRef(0);

  const subscriptionId = live && live.status !== 'expired' ? live.subscription.id : null;
  const reloadSubs = subs.reload;
  const issued = useCallback(async () => {
    await reloadSubs();
    const next = subscriptionId === null ? null : await api<AddonsOffer>(offerUrl(subscriptionId)).catch(() => null);
    if (next) {
      setOffer(next);
      setCount(1);
    }
  }, [reloadSubs, subscriptionId]);
  const wait = usePayWait(ADDON_KEY, issued);

  useEffect(() => {
    if (subscriptionId === null) {
      return;
    }
    let alive = true;
    setOffer(null);
    setLoadError(null);
    setQuote(null);
    setCount(1);
    setError(null);
    setDone(null);
    setRemoved(0);
    api<AddonsOffer>(offerUrl(subscriptionId))
      .then((next) => {
        if (!alive) {
          return;
        }
        setOffer(next);
        setKind(firstKind(next, asked));
        setPack(next.traffic.offer?.packs[0]?.gb ?? null);
      })
      .catch((err) => {
        if (alive) {
          setLoadError(failText(err, t('Не удалось загрузить предложения')));
        }
      });
    return () => {
      alive = false;
    };
  }, [subscriptionId, asked]);

  const devices = offer?.devices.offer ?? null;
  const trafficOffer = offer?.traffic.offer ?? null;
  const choice: AddonChoice | null =
    kind === 'devices' ? (devices && devices.can_add > 0 ? { kind: 'devices', count: Math.min(count, devices.can_add) } : null) : trafficOffer && pack !== null ? { kind: 'traffic', gb: pack, quota: Boolean(trafficOffer.quotas?.length) } : null;
  const choiceKey = choice ? JSON.stringify(choice) : '';

  useEffect(() => {
    if (subscriptionId === null || !choice) {
      setQuote(null);
      return;
    }
    const mine = ++seq.current;
    const timer = window.setTimeout(async () => {
      try {
        const next = await api<ItemQuote>('/api/client/items/quote', { method: 'POST', body: addonItem(subscriptionId, choice) });
        if (mine === seq.current) {
          setQuote(next);
          setError(null);
        }
      } catch (err) {
        if (mine === seq.current) {
          setQuote(null);
          setError(failText(err, t('Сумма не посчиталась')));
        }
      }
    }, 150);
    return () => window.clearTimeout(timer);
  }, [subscriptionId, choiceKey]);

  const methods = quote?.methods ?? [];
  const chosen = methods.find((m) => methodKey(m) === method && !m.unavailable) ?? methods.find((m) => !m.unavailable) ?? null;
  const starsMode = chosen?.kind === 'stars';
  const q = quote?.quote ?? null;
  const addonCut = q ? (linesOf(q.lines, 'device_discount')[0] ?? null) : null;
  const totalText = starsMode && q?.stars ? stars(q.stars.total) : q ? money(q.total) : '';

  const pay = async () => {
    if (subscriptionId === null || !choice || !chosen) {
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
    setDone(null);
    try {
      const res = await api<PayResult>('/api/client/items/checkout', {
        method: 'POST',
        body: { email: email ?? undefined, phone: phone ?? undefined, payment_consents: consents, no_receipt: receipt.declined(chosen) || undefined, item: addonItem(subscriptionId, choice), provider: chosen.provider, method: chosen.method ?? undefined, return_url: `${window.location.origin}/cabinet/addons` },
      });
      consent.reset();
      if (res.type === 'redirect') {
        wait.leave(res.payment_id);
        window.location.href = res.pay_url;
        return;
      }
      setDone(doneText(choice));
      wait.paid(res.payment_id);
    } catch (err) {
      if (!receipt.refused(err) && !payer.refused(err) && !consent.refused(err)) {
        setError(failText(err, t('Оплата не началась')));
      }
    } finally {
      setBusy(false);
    }
  };

  if (wait.bill && wait.state) {
    const { bill, state } = wait;
    return (
      <div className="cb-stack cb-narrow">
        <Card className="cb-wait" label={t('Докупка')}>
          <h1 className="cb-h1">{waitTitle(state)}</h1>
          <p className="cb-ink2" role="status">
            {waitText(state, done)}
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
              {state === 'ready' || state === 'review' || state === 'failed' ? (
                <button
                  type="button"
                  className="cb-second"
                  onClick={() => {
                    setDone(null);
                    wait.drop();
                  }}
                >
                  {state === 'failed' ? t('Выбрать заново') : t('Докупить ещё')}
                </button>
              ) : null}
            </div>
          )}
          <CancelPaymentError state={wait.cancel} />
        </Card>
      </div>
    );
  }

  if (live === undefined) {
    return <p className="cb-muted cb-pad">{t('Загружаем…')}</p>;
  }

  const list = subs.list ?? [];
  const switcher = <SubSwitch subs={subs} />;
  const afterRemoval = async () => {
    const was = offer?.removal?.extra_now ?? 0;
    await issued();
    setRemoved(was);
  };
  const remover =
    subscriptionId !== null && offer?.removal ? (
      <RemoveDevice key={`${subscriptionId}:${offer.removal.extra_now}`} subscriptionId={subscriptionId} removal={offer.removal} onRemoved={afterRemoval} phone={phone} />
    ) : null;
  const removedLine =
    removed > (offer?.removal?.extra_now ?? 0) ? (
      <p className="cb-result cb-remove" role="status">
        {t('Устройство убрано. Следующее продление посчитаем без него.')}
      </p>
    ) : null;

  if (subscriptionId !== null && !offer && !loadError) {
    return (
      <div className="cb-stack cb-narrow">
        {switcher}
        <p className="cb-muted cb-pad">{t('Загружаем…')}</p>
      </div>
    );
  }

  if (live === null || subscriptionId === null) {
    return (
      <div className="cb-stack cb-narrow">
        {switcher}
        <Card label={t('Докупка')}>
          <h1 className="cb-h1">{t('Нужна действующая подписка')}</h1>
          <p className="cb-ink2">{t('Устройства и трафик докупаются к подписке, пока она действует.')}</p>
          <div className="cb-btns">
            <Link to={subs.link('/cabinet/pay')} className="cb-main">
              {t('К тарифам')}
            </Link>
          </div>
        </Card>
      </div>
    );
  }

  if (loadError || !offer) {
    return (
      <div className="cb-stack cb-narrow">
        {switcher}
        <p className="cb-error cb-pad" role="alert">
          {loadError ?? t('Не удалось загрузить предложения')}
        </p>
      </div>
    );
  }

  if (!devices && !trafficOffer) {
    return (
      <div className="cb-stack cb-narrow">
        {switcher}
        <Card label={t('Докупка')}>
          <h1 className="cb-h1">{t('Докупить нечего')}</h1>
          <p className="cb-ink2">{offer.devices.unavailable?.message ?? offer.traffic.unavailable?.message ?? t('Для этой подписки докупить нечего.')}</p>
          {removedLine}
          {remover}
          <div className="cb-btns">
            <Link to="/cabinet" className="cb-main">
              {t('В кабинет')}
            </Link>
          </div>
        </Card>
      </div>
    );
  }

  const soldOut = kind === 'devices' && devices?.can_add === 0;
  const expire = devices?.expire_at ?? trafficOffer?.expire_at ?? null;
  const subTitle = list.length > 1 || ownName(live) ? subName(live, list, site) : (live.tariff?.name ?? t('Подписка'));

  return (
    <div className="cb-pay">
      <header className="cb-pay-head">
        <h1 className="cb-title">{t('Докупить к подписке')}</h1>
        <p className="cb-lead muted">
          {expire
            ? t('{name} до {date}. Докупка действует сразу и не меняет дату окончания.', { name: subTitle, date: dateLong(expire, true) })
            : t('{name}. Докупка действует сразу и не меняет дату окончания.', { name: subTitle })}
        </p>
      </header>
      {switcher}
      <div className="cb-cols">
        <div className="cb-col left">
          {devices && trafficOffer ? (
            <div role="group" aria-label={t('Что докупить')} className="cb-seg">
              <button type="button" aria-pressed={kind === 'devices'} onClick={() => setKind('devices')}>
                {t('Устройства')}
              </button>
              <button type="button" aria-pressed={kind === 'traffic'} onClick={() => setKind('traffic')}>
                {t('Трафик')}
              </button>
            </div>
          ) : null}

          {kind === 'devices' && devices ? (
            <Card className="cb-devs" label={t('Устройства')}>
              <span className="cb-devs-text">
                <h2 className="cb-h2">{t('Устройства')}</h2>
                <span className="cb-muted">
                  {devices.can_add > 0
                    ? devices.extra_now > 0
                      ? t('Сейчас {included} в тарифе и {extra} докуплено. До конца подписки {days}: одно устройство на этот срок стоит {price}, при продлении — {monthly} в месяц.', {
                          included: devices.included,
                          extra: devices.extra_now,
                          days: daysText(devices.days),
                          price: starsMode && devices.per_device_stars ? stars(devices.per_device_stars) : money(devices.per_device),
                          monthly: starsMode && devices.monthly_stars ? stars(devices.monthly_stars) : money(devices.monthly),
                        })
                      : t('Сейчас {included} в тарифе. До конца подписки {days}: одно устройство на этот срок стоит {price}, при продлении — {monthly} в месяц.', {
                          included: devices.included,
                          days: daysText(devices.days),
                          price: starsMode && devices.per_device_stars ? stars(devices.per_device_stars) : money(devices.per_device),
                          monthly: starsMode && devices.monthly_stars ? stars(devices.monthly_stars) : money(devices.monthly),
                        })
                    : t('К этой подписке больше устройств не докупить.')}
                </span>
                {devices.can_add > 0 && devices.discounts?.length ? <span className="cb-muted">{addonLadder(devices.discounts)}</span> : null}
                {addonCut ? (
                  <span className="cb-devs-cut" aria-live="polite">
                    {addonCut.label}
                  </span>
                ) : null}
              </span>
              {devices.can_add > 0 ? (
                <span className="cb-stepper">
                  <button type="button" aria-label={t('Меньше устройств')} aria-disabled={count <= 1} onClick={() => count > 1 && setCount(count - 1)}>
                    {MINUS}
                  </button>
                  <span aria-live="polite">+{Math.min(count, devices.can_add)}</span>
                  <button type="button" aria-label={t('Больше устройств')} aria-disabled={count >= devices.can_add} onClick={() => count < devices.can_add && setCount(count + 1)}>
                    +
                  </button>
                </span>
              ) : null}
              {removedLine}
              {remover}
            </Card>
          ) : null}

          {kind === 'traffic' && trafficOffer ? (
            <Card className="cb-pick" label={t('Трафик')}>
              <h2 className="cb-h2">{t('Трафик')}</h2>
              <p className="cb-muted">
                {spentText(trafficOffer)} {leftoverText(trafficOffer)}
              </p>
              <div role="radiogroup" aria-label={t('Пакет трафика')} className="cb-terms">
                {trafficOffer.packs.map((p) => (
                  <button key={p.gb} type="button" role="radio" aria-checked={pack === p.gb} className="cb-term-card" onClick={() => setPack(p.gb)}>
                    <span className="cb-term-name">{t('+{n} ГБ', { n: p.gb })}</span>
                    <span className="cb-term-price">{starsMode && p.stars ? stars(p.stars) : money(p.price)}</span>
                  </button>
                ))}
              </div>
            </Card>
          ) : null}

          {soldOut ? null : (
            <Card className="cb-methods" label={t('Способ оплаты')}>
              <h2 className="cb-h2">{t('Способ оплаты')}</h2>
              {methods.length === 0 && quote ? <p className="cb-muted">{t('Здесь пока нет способов оплаты. Докупить можно в боте.')}</p> : null}
              <div role="radiogroup" aria-label={t('Способ оплаты')} className="cb-method-grid">
                {methods.map((m) => {
                  const off = !!m.unavailable;
                  const hint =
                    m.unavailable?.type === 'insufficient_balance'
                      ? balanceShortfall(site, m.unavailable)
                      : m.unavailable?.type === 'no_stars_price'
                        ? t('Нет цены в звёздах')
                        : m.kind === 'balance'
                          ? t('На балансе {amount}', { amount: money(me.balance) })
                          : m.hint;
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
                        {hint ? <span>{hint}</span> : null}
                      </span>
                    </button>
                  );
                })}
              </div>
            </Card>
          )}
        </div>

        {soldOut ? null : (
          <div className="cb-col right">
            <Card className="cb-total" label={t('Итого')}>
              <h2 className="cb-h2">{t('Итого')}</h2>
              {q?.lines.map((line) => (
                <div key={line.label} className="cb-line">
                  <span>{line.label}</span>
                  <span className="num">{starsMode && line.stars !== null ? stars(line.stars) : money(line.amount)}</span>
                </div>
              ))}
              <div className="cb-due">
                <strong>{t('К оплате')}</strong>
                <span className="cb-due-sum">{totalText}</span>
              </div>
              {error ? (
                <p className="cb-error" role="alert">
                  {error}
                </p>
              ) : null}
              {receipt.asks(chosen) ? <ReceiptEmail value={receipt.email} onChange={receipt.change} error={receipt.error} disabled={busy} ask={receipt.question(chosen)} /> : null}
              {payer.asks(chosen) ? <PayerPhone value={payer.phone} onChange={payer.change} error={payer.error} disabled={busy} /> : null}
              {consent.tick(busy)}
              <button type="button" className="cb-main big" onClick={() => void pay()} disabled={busy || !chosen || !q || !choice}>
                {busy ? t('Открываем оплату…') : t('Оплатить {amount}', { amount: totalText })}
              </button>
            </Card>
          </div>
        )}
      </div>
    </div>
  );
}
