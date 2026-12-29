import { useCallback, useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { money } from '../../lib/format';
import { useSession } from '../session';
import { bonusLine, BONUS_PAGE, type BonusPage } from './bonusModel';

type Props = { clientId: number; invitee: number; phone: boolean; id: string };

export function InvitedBonuses({ clientId, invitee, phone, id }: Props) {
  const { can } = useSession();
  const [page, setPage] = useState<BonusPage | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const base = `/api/admin/clients/${clientId}/referrals/invited/${invitee}/bonuses?limit=${BONUS_PAGE}`;

  const load = useCallback(
    async (after: number | null) => {
      setBusy(true);
      setError(null);
      try {
        const next = await api<BonusPage>(after ? `${base}&after=${after}` : base);
        setPage((prev) => (after && prev ? { items: [...prev.items, ...next.items], next: next.next } : next));
      } catch (err) {
        setError(err instanceof ApiError ? err.message : 'Начисления не загрузились, попробуйте ещё раз');
      } finally {
        setBusy(false);
      }
    },
    [base],
  );

  useEffect(() => {
    void load(null);
  }, [load]);

  const small = phone ? 'pc-small pc-muted' : 'cc-small muted';
  const button = phone ? 'pc-text press' : 'b34 hov';

  return (
    <div id={id} className={phone ? 'pc-rfb' : 'cc-rfb'}>
      {page?.items.length ? (
        <ul>
          {page.items.map((item, index) => {
            const line = bonusLine(item);
            const payment = item.source ? `платёж\u00a0№${item.source.payment.number}` : '';
            return (
              <li key={index}>
                <span className={phone ? 'pc-rf-who' : 'cc-rf-who'}>
                  <span>{line.when}</span>
                  <span className={small}>
                    {line.what}
                    {item.source ? (
                      <>
                        {' · '}
                        {can('money') ? <Link to={`/admin/money?payment=${item.source.payment.number}`}>{payment}</Link> : payment}
                      </>
                    ) : null}
                  </span>
                  {line.back ? <span className={small}>{line.back}</span> : null}
                </span>
                <span className="cc-rf-sum num">{money(item.amount)}</span>
              </li>
            );
          })}
        </ul>
      ) : null}
      {page && !page.items.length ? <p className={small}>Начислений нет</p> : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {error && !page ? (
        <button type="button" className={button} disabled={busy} onClick={() => void load(null)}>
          Повторить
        </button>
      ) : null}
      {!page && busy ? (
        <p role="status" className={small}>
          Загружаем…
        </p>
      ) : null}
      {page?.next ? (
        <button type="button" className={button} disabled={busy} onClick={() => void load(page.next)}>
          {busy ? 'Загружаем…' : 'Показать ещё'}
        </button>
      ) : null}
    </div>
  );
}
