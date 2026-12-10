import { useEffect, useState } from 'react';
import { api } from '../../lib/api';
import type { Currency } from '../../lib/types';
import { ListDrawer } from '../analytics/ListDrawer';
import type { ListPage } from '../analytics/model';
import { usePhone } from '../../lib/media';
import { useSession } from '../session';
import { BASE, count } from './model';
import { missing, revenueText, shareText, type OnceSales, type RuleSales, type Sales, type SalesList } from './sales';
import '../analytics/analytics.css';

export type SalesMap<T> = { currency: Currency; items: Map<number, T> };

export function useOnceSales(ids: number[]): SalesMap<OnceSales> {
  const [map, setMap] = useState<SalesMap<OnceSales>>({ currency: 'RUB', items: new Map() });
  const [asked, setAsked] = useState<Set<number>>(new Set());
  const need = missing(ids, asked).join(',');
  useEffect(() => {
    if (!need) {
      return;
    }
    const wanted = need.split(',').map(Number);
    setAsked((cur) => new Set([...cur, ...wanted]));
    api<SalesList<OnceSales>>(`${BASE}/sales?ids=${need}`)
      .then((page) => setMap((cur) => ({ currency: page.currency, items: new Map([...cur.items, ...page.items.map((item) => [item.id, item] as const)]) })))
      .catch(() => undefined);
  }, [need]);
  return map;
}

export function useRuleSales(): SalesMap<RuleSales> {
  const [map, setMap] = useState<SalesMap<RuleSales>>({ currency: 'RUB', items: new Map() });
  useEffect(() => {
    let alive = true;
    api<SalesList<RuleSales>>(`${BASE}/sales/auto`)
      .then((page) => {
        if (alive) {
          setMap({ currency: page.currency, items: new Map(page.items.map((item) => [item.id, item])) });
        }
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);
  return map;
}

export type BuyersOf = { key: string; title: string; query: string } | null;

type BuyersPage = {
  currency: Currency;
  total: number;
  page: number;
  more: boolean;
  items: Array<{ client_id: number; name: string; amount?: number; stars?: number; at: string }>;
};

async function loadBuyers(query: string, page: number): Promise<ListPage> {
  const found = await api<BuyersPage>(`${BASE}/sales/buyers?${query}&page=${page}`);
  return {
    kind: 'clients',
    total: found.total,
    page: found.page,
    more: found.more,
    items: found.items.map((i) => {
      const onlyStars = !i.amount && (i.stars ?? 0) > 0;
      return {
        client_id: i.client_id,
        name: i.name,
        what: i.amount && i.stars ? `и ещё ${count(i.stars)} звёзд` : '',
        amount: onlyStars ? i.stars : i.amount,
        stars: onlyStars,
        at: i.at,
      };
    }),
  };
}

export function Buyers({ of, currency, onClose }: { of: BuyersOf; currency: Currency; onClose: () => void }) {
  const phone = usePhone();
  if (!of) {
    return null;
  }
  return (
    <ListDrawer
      opened={{ ref: { kind: 'clients', set: of.key }, title: of.title }}
      load={(page) => loadBuyers(of.query, page)}
      currency={currency}
      onClose={onClose}
      phone={phone}
    />
  );
}

function BuyersCount({ sales, onOpen }: { sales: Sales; onOpen: () => void }) {
  const { can } = useSession();
  if (sales.buyers === 0 || !can('clients_read')) {
    return <>{count(sales.buyers)}</>;
  }
  return (
    <button type="button" className="bc-buyers num" onClick={onOpen} aria-label={`Купили ${count(sales.buyers)}, показать клиентов`}>
      {count(sales.buyers)}
    </button>
  );
}

export function OnceSalesSection({ id, refreshKey }: { id: number; refreshKey: string }) {
  const [sales, setSales] = useState<OnceSales | null>(null);
  const [currency, setCurrency] = useState<Currency>('RUB');
  const [opened, setOpened] = useState<BuyersOf>(null);
  useEffect(() => {
    let alive = true;
    api<SalesList<OnceSales>>(`${BASE}/sales?ids=${id}`)
      .then((page) => {
        if (alive) {
          setCurrency(page.currency);
          setSales(page.items[0] ?? null);
        }
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [id, refreshKey]);

  if (!sales || sales.reached === 0) {
    return null;
  }
  const revenue = revenueText(sales, currency);
  return (
    <section className="sec" aria-labelledby="bc-sales-h">
      <div className="sec-head bc-head">
        <h2 id="bc-sales-h" className="section-title">
          Покупки после сообщения
        </h2>
        {sales.counting ? <span className="bc-status muted">Ещё считаем</span> : null}
      </div>
      <div className="bc-progress">
        <dl className="bc-dl">
          <div>
            <dt>Купили</dt>
            <dd className="num">
              <BuyersCount
                sales={sales}
                onOpen={() => setOpened({ key: `broadcast_${id}`, title: 'Купили после рассылки', query: `broadcast=${id}` })}
              />{' '}
              <span className="bc-of">
                из {count(sales.reached)}, {shareText(sales.buyers, sales.reached)}
              </span>
            </dd>
          </div>
          {revenue !== null ? (
            <div>
              <dt>Выручка</dt>
              <dd className="num">{revenue}</dd>
            </div>
          ) : null}
          <div>
            <dt>Купили за 7 дней до сообщения</dt>
            <dd className="num">{count(sales.before)}</dd>
          </div>
        </dl>
      </div>
      <p className="cap bc-note">
        Считаем оплаты за 7 дней после сообщения. Если за это время клиент получил несколько рассылок, покупка засчитывается последней.
      </p>
      <Buyers of={opened} currency={currency} onClose={() => setOpened(null)} />
    </section>
  );
}

export function RuleSalesSection({ id }: { id: number }) {
  const { currency, items } = useRuleSales();
  const [opened, setOpened] = useState<BuyersOf>(null);
  const sales = items.get(id);
  if (!sales || sales.total.reached === 0) {
    return null;
  }
  const rows: Array<{ key: string; title: string; sales: Sales; query: string }> = [
    { key: 'all', title: 'За всё время', sales: sales.total, query: `rule=${id}` },
    { key: 'recent', title: 'За 30 дней', sales: sales.recent, query: `rule=${id}&days=30` },
  ];
  const withMoney = sales.total.revenue !== undefined;
  return (
    <section className="sec" aria-labelledby="ar-sales-h">
      <div className="sec-head">
        <h2 id="ar-sales-h" className="section-title">
          Покупки после сообщений
        </h2>
      </div>
      <div className="bc-sales">
        <table>
          <thead>
            <tr>
              <td />
              <th scope="col">Отправлено</th>
              <th scope="col">Купили</th>
              {withMoney ? <th scope="col">Выручка</th> : null}
              <th scope="col">Купили до сообщения</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => (
              <tr key={row.key}>
                <th scope="row">{row.title}</th>
                <td className="num" data-label="Отправлено">
                  {count(row.sales.reached)}
                </td>
                <td className="num" data-label="Купили">
                  <BuyersCount
                    sales={row.sales}
                    onOpen={() => setOpened({ key: `rule_${id}_${row.key}`, title: `Купили ${row.key === 'all' ? 'за всё время' : 'за 30 дней'}`, query: row.query })}
                  />
                </td>
                {withMoney ? (
                  <td className="num" data-label="Выручка">
                    {revenueText(row.sales, currency)}
                  </td>
                ) : null}
                <td className="num" data-label="Купили до сообщения">
                  {count(row.sales.before)}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <p className="cap bc-note">
        Считаем оплаты за 7 дней после сообщения и для сравнения — за 7 дней до него. Если клиент получил несколько сообщений, покупка засчитывается последнему.
        Сообщения последних 7 дней ещё считаем.
      </p>
      <Buyers of={opened} currency={currency} onClose={() => setOpened(null)} />
    </section>
  );
}

export function RowSales({ sales, currency, title, onOpen }: { sales: OnceSales | undefined; currency: Currency; title: string; onOpen: (of: BuyersOf) => void }) {
  const { can } = useSession();
  if (!sales || sales.reached === 0) {
    return <span className="bc-sold" />;
  }
  const revenue = sales.buyers > 0 ? revenueText(sales, currency) : null;
  const body = (
    <>
      <span className="bc-sold-n">
        Купили <span className="num">{count(sales.buyers)}</span>
      </span>
      {revenue !== null ? <span className="bc-meta num">{revenue}</span> : null}
      {sales.counting ? <span className="bc-meta">ещё считаем</span> : null}
    </>
  );
  if (sales.buyers === 0 || !can('clients_read')) {
    return <span className="bc-sold">{body}</span>;
  }
  return (
    <button
      type="button"
      className="bc-sold hov"
      aria-label={`Купили ${count(sales.buyers)} после рассылки «${title}», показать клиентов`}
      onClick={() => onOpen({ key: `broadcast_${sales.id}`, title: 'Купили после рассылки', query: `broadcast=${sales.id}` })}
    >
      {body}
    </button>
  );
}
