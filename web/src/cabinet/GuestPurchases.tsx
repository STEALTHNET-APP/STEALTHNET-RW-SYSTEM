import { useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../lib/api';
import { dateLong, days } from '../lib/format';
import { t } from '../lib/i18n';
import { ENTERED_KEY } from '../buy/model';
import { Card, useCabinet } from './CabinetApp';

type Offer = { id: string; number: number; tariff: string | null; expire_at: string | null; days: number; way: 'subscription' | 'days' | 'support' };

function entered(): boolean {
  try {
    return window.sessionStorage.getItem(ENTERED_KEY) === '1';
  } catch {
    return false;
  }
}

export function GuestPurchasesBlock() {
  const { me, site, reload } = useCabinet();
  const [offers, setOffers] = useState<Offer[]>([]);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [turn, setTurn] = useState(0);

  useEffect(() => {
    if (!me.email) {
      return;
    }
    let gone = false;
    api<Offer[]>('/api/client/guest-purchases')
      .then((next) => !gone && setOffers(Array.isArray(next) ? next : []))
      .catch(() => undefined);
    return () => {
      gone = true;
    };
  }, [me.email, turn]);

  const join = async (offer: Offer) => {
    setBusy(offer.id);
    setError(null);
    try {
      await api(`/api/client/guest-purchases/${offer.id}/join`, { method: 'POST' });
      await reload();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : t('Покупка не добавилась. Попробуйте ещё раз.'));
    } finally {
      setBusy(null);
      setTurn((n) => n + 1);
    }
  };

  const password = entered() && me.email && site.email_auth === 'password' && me.has_password !== true;
  return (
    <>
      {offers.map((offer) => (
        <Card key={offer.id} className="cb-remind" label={t('Покупка без входа')}>
          <h2 className="cb-h2">{t('Добавить покупку в кабинет?')}</h2>
          <p className="cb-ink2">
            {t('На вашу почту оплатили тариф «{plan}», заказ №{n}.', { plan: offer.tariff ?? '', n: offer.number })}{' '}
            {offer.way === 'days'
              ? t('Добавим {days} к вашей подписке, отдельный ключ перестанет работать.', { days: days(offer.days) })
              : offer.way === 'support'
                ? t('Тариф отличается от вашего, поэтому сложить дни нельзя. Подписка работает по ключу из письма, перенести её поможет поддержка.')
                : t('Подписка до {date} появится здесь, ключ останется прежним.', { date: dateLong(offer.expire_at) })}
          </p>
          {offer.way === 'support' ? null : (
            <button type="button" className="cb-main" disabled={busy !== null} onClick={() => void join(offer)}>
              {busy === offer.id ? t('Добавляем…') : t('Добавить')}
            </button>
          )}
        </Card>
      ))}
      {error ? (
        <p className="cb-error" role="alert">
          {error}
        </p>
      ) : null}
      {password ? (
        <Card className="cb-remind" label={t('Пароль')}>
          <h2 className="cb-h2">{t('Придумайте пароль')}</h2>
          <p className="cb-ink2">{t('Ссылка из письма больше не сработает. С паролем вы войдёте в кабинет в любой момент.')}</p>
          <Link to="/cabinet/security#email" className="cb-main">
            {t('Задать пароль')}
          </Link>
        </Card>
      ) : null}
    </>
  );
}
