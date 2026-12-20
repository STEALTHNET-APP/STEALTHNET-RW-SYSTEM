import { useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { dateLong, days, timeHM } from '../../lib/format';
import { amountText } from './history';
import type { Amount } from './types';

type Gift = {
  id: number;
  tariff_name: string;
  days: number;
  status: 'active' | 'redeemed' | 'expired' | 'canceled';
  created_at: string;
  expires_at: string | null;
  redeemed_at: string | null;
  giver_id: number;
  redeemed_by: number | null;
  other_name: string | null;
  paid: Amount | null;
  refunded: boolean;
};

type Gifts = { items: Gift[]; next: number | null };

function when(iso: string) {
  return `${dateLong(iso)}, ${timeHM(iso)}`;
}

function stateText(gift: Gift) {
  switch (gift.status) {
    case 'active':
      return gift.expires_at ? `Ждёт активации до ${when(gift.expires_at)}` : 'Ждёт активации';
    case 'expired':
      return 'Срок активации истёк';
    case 'canceled':
      return 'Отменён';
    case 'redeemed':
      return gift.redeemed_at ? `Активация · ${when(gift.redeemed_at)}` : 'Активирован';
  }
}

export function ClientGifts({ clientId, phone = false }: { clientId: number; phone?: boolean }) {
  const [page, setPage] = useState<Gifts | null>(null);
  const [after, setAfter] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    if (failed) {
      return;
    }
    const controller = new AbortController();
    const signal = controller.signal;
    setBusy(true);
    api<Gifts>(`/api/admin/clients/${clientId}/gifts?limit=5${after ? `&after=${after}` : ''}`, { signal })
      .then((data) => {
        if (!signal.aborted) {
          setPage((prev) => ({ items: [...(prev?.items ?? []), ...data.items], next: data.next }));
        }
      })
      .catch(() => {
        if (!signal.aborted) {
          setFailed(true);
        }
      })
      .finally(() => {
        if (!signal.aborted) {
          setBusy(false);
        }
      });
    return () => controller.abort();
  }, [clientId, after, failed]);

  if (!page?.items.length && !failed) {
    return null;
  }
  const small = phone ? 'pc-small pc-muted' : 'cc-small muted';
  return (
    <section className={phone ? 'pc-group' : 'cc-sec cc-list'} aria-labelledby="client-gifts">
      <h2 id="client-gifts" className={phone ? 'hp-h2' : 'cc-h2'} style={phone ? undefined : { marginBottom: 8 }}>
        Подарочные подписки
      </h2>
      <div className={phone ? 'pc-card pc-list' : undefined}>
        {page?.items.map((gift) => {
          const sent = gift.giver_id === clientId;
          const peer = sent ? gift.redeemed_by : gift.giver_id;
          const created = when(gift.created_at);
          return (
            <div key={gift.id} className={phone ? 'pc-hist' : 'cc-his'}>
              {!phone ? <span className={small}>{created}</span> : null}
              <span className={phone ? 'pc-hist-text' : 'cc-col'} style={{ minWidth: 0, overflowWrap: 'anywhere' }}>
                <b>{gift.tariff_name} · {days(gift.days)}</b>
                <span className={small}>{sent ? 'Куплен клиентом' : 'Подарок от другого клиента'}{phone ? ` · ${created}` : ''}</span>
                {peer === clientId ? (
                  <span>Активирован самим клиентом</span>
                ) : peer ? (
                  <span>
                    {sent ? 'Получатель' : 'Отправитель'}{' '}
                    <Link to={`/admin/clients/${peer}`}>{gift.other_name || `Клиент №${peer}`}</Link>
                  </span>
                ) : null}
                <span className={small}>{stateText(gift)}{gift.refunded ? ' · Возврат' : ''}</span>
              </span>
              {gift.paid ? <b className="num">{amountText(gift.paid)}</b> : null}
            </div>
          );
        })}
        {failed ? (
          <button type="button" className={phone ? 'pc-morehist press' : 'cc-more'} onClick={() => setFailed(false)}>
            Не удалось загрузить подарки. Повторить
          </button>
        ) : null}
        {page?.next && !failed ? (
          <button type="button" className={phone ? 'pc-morehist press' : 'cc-more'} disabled={busy} onClick={() => setAfter(page.next)}>
            {busy ? 'Загружаем…' : 'Показать ещё подарки'}
          </button>
        ) : null}
      </div>
    </section>
  );
}
