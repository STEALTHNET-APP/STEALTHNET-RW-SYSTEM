import { useCallback, useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../lib/api';
import { t } from '../lib/i18n';
import { clientMoney } from '../cabinet/clientMoney';
import { absoluteUrl, amountText, bonusAmount, bonusKey, bonusPlace, bonusState, bonusTitle, bonusWhen, expired, PAGE, paymentNote, paymentState, paymentWhen, payUntil, purchaseText, type ClientBonus, type ClientPayment, type PaymentsPage } from '../cabinet/payments';
import { historyRows } from '../cabinet/paymentRows';
import { BackHead, useMini } from './MiniApp';
import { openExternal } from './telegram';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function MiniPayments() {
  const money = clientMoney(useMini().site);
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

  const rows = items ? historyRows(items, bonuses, next !== null) : null;

  return (
    <main className="mn-page">
      <BackHead title={t('История оплат')} />
      {rows === null && !error ? <p className="mn-muted">{t('Загружаем…')}</p> : null}
      {rows && rows.length === 0 ? (
        <div className="mn-card mn-pad">
          <span className="mn-ink2">{t('Оплат пока нет.')}</span>
          <Link to="/app/plans" className="mn-main sm press">
            {t('Выбрать тариф')}
          </Link>
        </div>
      ) : null}
      {rows && rows.length > 0 ? (
        <ul className="mn-list mn-payrows" aria-label={t('Оплаты')}>
          {rows.map((row) => {
            if (row.kind === 'bonus') {
              const bonus = row.bonus;
              return (
                <li key={bonusKey(bonus)} className="mn-payrow">
                  <span className="mn-payrow-main">
                    <strong>{bonusTitle(bonus.kind)}</strong>
                    <span>
                      {bonusWhen(bonus)} · {bonusPlace(bonus)}
                    </span>
                  </span>
                  <span className="mn-payrow-side">
                    <strong className="num">{bonusAmount(bonus, money)}</strong>
                    <span className="mn-tone ink2">{bonusState(bonus)}</span>
                  </span>
                </li>
              );
            }
            const p = row.payment;
            const state = paymentState(p);
            const dim = p.status === 'canceled' || p.status === 'failed' || expired(p);
            return (
              <li key={p.id} className="mn-payrow">
                <span className="mn-payrow-main">
                  <strong>{purchaseText(p)}</strong>
                  <span>
                    {paymentWhen(p)} · {paymentNote(p, money)}
                  </span>
                </span>
                <span className="mn-payrow-side">
                  <strong className={dim ? 'num mn-muted' : 'num'}>{amountText(p.amount, money)}</strong>
                  <span className={`mn-tone ${state.tone}`}>{state.text}</span>
                </span>
                {p.pay_url ? (
                  <button type="button" className="mn-link press mn-payrow-pay" onClick={() => openExternal(absoluteUrl(p.pay_url ?? ''))}>
                    {payUntil(p)}
                  </button>
                ) : null}
              </li>
            );
          })}
        </ul>
      ) : null}
      {error ? (
        <div className="mn-card mn-pad">
          <span className="mn-error">{error}</span>
          <button type="button" className="mn-btn2 press" onClick={() => void load(items && items.length > 0 ? next : null)} disabled={busy}>
            {t('Повторить')}
          </button>
        </div>
      ) : null}
      {next && !error ? (
        <button type="button" className="mn-btn2 press" onClick={() => void load(next)} disabled={busy}>
          {busy ? t('Загружаем…') : t('Показать ещё')}
        </button>
      ) : null}
    </main>
  );
}
