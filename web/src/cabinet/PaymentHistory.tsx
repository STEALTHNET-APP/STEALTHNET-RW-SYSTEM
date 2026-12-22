import { useCallback, useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../lib/api';
import { t } from '../lib/i18n';
import { clientMoney } from './clientMoney';
import { Card, useCabinet } from './CabinetApp';
import { absoluteUrl, amountText, bonusAmount, bonusKey, bonusPlace, bonusState, bonusTitle, bonusWhen, expired, PAGE, paymentNote, paymentState, paymentWhen, payUntil, purchaseText, type ClientBonus, type ClientPayment, type PaymentsPage } from './payments';
import { historyRows } from './paymentRows';
import { SavedPaymentMethods } from './SavedPaymentMethods';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function PaymentRow({ payment }: { payment: ClientPayment }) {
  const money = clientMoney(useCabinet().site);
  const state = paymentState(payment);
  const dim = payment.status === 'canceled' || payment.status === 'failed' || expired(payment);
  return (
    <li className="cb-payrow">
      <span className="cb-payrow-main">
        <strong>{purchaseText(payment)}</strong>
        <span className="cb-small cb-muted">
          {paymentWhen(payment)} · {paymentNote(payment, money)}
        </span>
      </span>
      <span className="cb-payrow-side">
        <strong className={dim ? 'num cb-muted' : 'num'}>{amountText(payment.amount, money)}</strong>
        <span className={`cb-small cb-status ${state.tone}`}>{state.text}</span>
      </span>
      {payment.pay_url ? (
        <a className="cb-second sm cb-payrow-pay" href={absoluteUrl(payment.pay_url)}>
          {payUntil(payment)}
        </a>
      ) : null}
    </li>
  );
}

function BonusRow({ bonus }: { bonus: ClientBonus }) {
  const money = clientMoney(useCabinet().site);
  return (
    <li className="cb-payrow">
      <span className="cb-payrow-main">
        <strong>{bonusTitle(bonus.kind)}</strong>
        <span className="cb-small cb-muted">
          {bonusWhen(bonus)} · {bonusPlace(bonus)}
        </span>
      </span>
      <span className="cb-payrow-side">
        <strong className="num">{bonusAmount(bonus, money)}</strong>
        <span className="cb-small cb-status ink2">{bonusState(bonus)}</span>
      </span>
    </li>
  );
}

export function PaymentsHistory() {
  const { me, site } = useCabinet();
  const money = clientMoney(site);
  const [items, setItems] = useState<ClientPayment[] | null>(null);
  const [bonuses, setBonuses] = useState<ClientBonus[]>([]);
  const [next, setNext] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async (before: string | null) => {
    setBusy(true);
    setError(null);
    try {
      const query = before ? `?limit=${PAGE}&before=${encodeURIComponent(before)}` : `?limit=${PAGE}`;
      const page = await api<PaymentsPage>(`/api/client/payments${query}`);
      setItems((prev) => (before && prev ? [...prev, ...page.items] : page.items));
      if (!before) {
        setBonuses(page.bonuses ?? []);
      }
      setNext(page.next);
    } catch (err) {
      setError(failText(err, t('История не загрузилась')));
    } finally {
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    void load(null);
  }, [load]);

  const canTopUp = me.balance_enabled !== false;
  const rows = items ? historyRows(items, bonuses, next !== null) : null;

  return (
    <div className="cb-history">
      <header className="cb-pay-head">
        <h1 className="cb-title">{t('История оплат')}</h1>
        {canTopUp ? (
          <p className="cb-lead muted">
            {t('На балансе {amount}', { amount: money(me.balance) })} ·{' '}
            <Link to="/cabinet/topup" className="cb-accent-link">
              {t('Пополнить')}
            </Link>
          </p>
        ) : null}
      </header>
      <SavedPaymentMethods />
      {rows === null && !error ? <p className="cb-muted">{t('Загружаем историю…')}</p> : null}
      {rows && rows.length === 0 ? (
        <Card label={t('Оплаты')}>
          <p className="cb-ink2">{t('Оплат пока нет.')}</p>
          <div className="cb-btns">
            <Link to="/cabinet/pay" className="cb-main">
              {t('Выбрать тариф')}
            </Link>
            {canTopUp ? (
              <Link to="/cabinet/topup" className="cb-second">
                {t('Пополнить баланс')}
              </Link>
            ) : null}
          </div>
        </Card>
      ) : null}
      {rows && rows.length > 0 ? (
        <Card className="cb-paylist" label={t('Оплаты')}>
          <ul className="cb-payrows">
            {rows.map((row) => (row.kind === 'payment' ? <PaymentRow key={row.payment.id} payment={row.payment} /> : <BonusRow key={bonusKey(row.bonus)} bonus={row.bonus} />))}
          </ul>
        </Card>
      ) : null}
      {error ? (
        <div className="cb-btns">
          <p className="cb-error" role="alert">
            {error}
          </p>
          <button type="button" className="cb-second sm" onClick={() => void load(items && items.length > 0 ? next : null)} disabled={busy}>
            {t('Повторить')}
          </button>
        </div>
      ) : null}
      {next && !error ? (
        <button type="button" className="cb-second cb-more" onClick={() => void load(next)} disabled={busy}>
          {busy ? t('Загружаем…') : t('Показать ещё')}
        </button>
      ) : null}
    </div>
  );
}
