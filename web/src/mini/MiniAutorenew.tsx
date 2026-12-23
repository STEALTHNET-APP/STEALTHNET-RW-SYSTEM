import { useEffect, useState } from 'react';
import { api, ApiError } from '../lib/api';
import { dateLong } from '../lib/format';
import { t } from '../lib/i18n';
import { askSurvey } from '../lib/survey/model';
import { clientMoney } from '../cabinet/clientMoney';
import { autoRenewOf, renewalOf, renewalText } from '../cabinet/autorenew';
import type { Catalog, SubscriptionView } from '../cabinet/model';
import { useMini } from './MiniApp';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function MiniAutorenew({ view, full }: { view: SubscriptionView; full: boolean }) {
  const { me, site, setView, demo } = useMini();
  const money = clientMoney(site);
  const [catalog, setCatalog] = useState<Catalog | null>(null);
  const [ask, setAsk] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const load = full && !demo;

  useEffect(() => {
    if (!load) {
      return;
    }
    let live = true;
    api<Catalog>('/api/client/catalog')
      .then((loaded) => live && setCatalog(loaded))
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [load]);

  const renewal = renewalOf(view);
  if (!full && !renewal) {
    return null;
  }
  const auto = autoRenewOf({ format: money, view, me, catalog, daysBefore: site.autorenew_days_before, short: true });
  const expire = view.subscription.mirror.expire_at;
  const path = `/api/client/subscriptions/${view.subscription.id}`;
  const period_id = view.subscription.autorenew.period_id;

  const turnOff = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(`${path}/autorenew`, { method: 'PUT', body: { enabled: false, period_id } });
      askSurvey();
      const fresh = await api<SubscriptionView>(path).catch(() => null);
      if (fresh) {
        setView(fresh);
      }
      setAsk(false);
    } catch (err) {
      setError(failText(err, t('Автопродление не отключилось')));
    } finally {
      setBusy(false);
    }
  };

  const toggle = async () => {
    if (renewal) {
      setAsk(!ask);
      return;
    }
    const enabled = !view.subscription.autorenew.enabled;
    setBusy(true);
    setError(null);
    setView({ ...view, subscription: { ...view.subscription, autorenew: { ...view.subscription.autorenew, enabled } } });
    try {
      await api(`${path}/autorenew`, { method: 'PUT', body: { enabled, period_id } });
      if (!enabled) {
        askSurvey();
      }
    } catch (err) {
      setView(view);
      setError(failText(err, t('Автопродление не переключилось')));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section aria-label={t('Автопродление')} className="mn-traffic" data-part="subscription">
      {full ? (
        <div className="mn-auto">
          <span className="mn-auto-text">
            <span className="mn-traffic-name">{t('Автопродление')}</span>
            <span className="mn-traffic-sub" aria-live="polite">
              {auto.text}
            </span>
          </span>
          <button type="button" role="switch" className="mn-switch" aria-checked={auto.on} aria-label={t('Автопродление')} onClick={() => void toggle()} disabled={auto.locked || busy}>
            <span />
          </button>
        </div>
      ) : (
        <>
          <span className="mn-traffic-top">
            <span className="mn-traffic-name">{t('Автопродление')}</span>
          </span>
          {renewal ? <span className="mn-traffic-sub">{renewalText(renewal, money)}</span> : null}
        </>
      )}
      {renewal && ask ? (
        <>
          <span className="mn-traffic-sub">
            {expire
              ? t('{provider} больше не будет списывать деньги. Подписка доработает до {date}, продлить её можно будет вручную.', {
                  provider: renewal.title,
                  date: dateLong(expire, false),
                })
              : t('{provider} больше не будет списывать деньги. Продлить подписку можно будет вручную.', { provider: renewal.title })}
          </span>
          <div className="mn-pair">
            <button type="button" className="mn-pairbtn press" onClick={() => void turnOff()} disabled={busy}>
              {busy ? t('Отключаем…') : t('Отключить автопродление')}
            </button>
            <button type="button" className="mn-pairbtn press" onClick={() => setAsk(false)} disabled={busy}>
              {t('Оставить')}
            </button>
          </div>
        </>
      ) : renewal?.status === 'active' && !full ? (
        <button type="button" className="mn-link press" onClick={() => setAsk(true)}>
          {t('Отключить автопродление')}
        </button>
      ) : null}
      {error ? (
        <span className="mn-tone bad" role="alert">
          {error}
        </span>
      ) : null}
    </section>
  );
}
