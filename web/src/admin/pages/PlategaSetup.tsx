import { useEffect, useState } from 'react';
import { api } from '../../lib/api';
import { dateLong, money, plural } from '../../lib/format';
import type { Currency } from '../../lib/types';

type Term = {
  tariff_id: number;
  tariff: string;
  period_id: number;
  days: number;
  amount: { minor: number; currency: Currency } | null;
  every: string | null;
};

type Stats = { active: number; cancelling: number; next_charge_at: string | null; old_price: number };

type Props = {
  switchedOff: boolean;
  methodOn: boolean;
};

function capital(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

function termName(term: Term): string {
  return `${term.tariff} · ${term.days} ${plural(term.days, 'день', 'дня', 'дней')}`;
}

function whyNot(term: Term): string {
  if (!term.amount) {
    return 'Нет цены в валюте сервиса';
  }
  if (term.amount.minor % 100 !== 0) {
    return 'Цена с копейками: по подписке Platega списывает только целые рубли';
  }
  return 'Только разовая оплата';
}

function otherText(count: number): string {
  return `Ещё ${count} ${plural(count, 'срок', 'срока', 'сроков')} без автопродления`;
}

export function PlategaSetup({ switchedOff, methodOn }: Props) {
  const [terms, setTerms] = useState<Term[] | null>(null);
  const [stats, setStats] = useState<Stats | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let alive = true;
    api<Term[]>('/api/admin/payments/providers/platega/renewal-terms')
      .then((found) => alive && setTerms(found))
      .catch(() => alive && setFailed(true));
    api<Stats>('/api/admin/payments/providers/platega/renewals')
      .then((found) => alive && setStats(found))
      .catch(() => alive && setStats(null));
    return () => {
      alive = false;
    };
  }, []);

  const fit = (terms ?? []).filter((t) => t.every !== null);
  const rest = (terms ?? []).filter((t) => t.every === null);
  const live = stats ? stats.active + stats.cancelling : 0;

  return (
    <div className="sf-field" style={{ maxWidth: 'none' }} role="group" aria-labelledby="platega-terms">
      <span className="sf-label" id="platega-terms">
        Сроки с автопродлением
      </span>
      <span className="cap">
        Кнопка «СБП с автопродлением» есть у каждого срока, который Platega умеет списывать: 1–31 день, 60–360 дней кратно 30 и год. Списывается цена срока на день оформления:
        если её поменять, оформленные подписки продолжат платить прежнюю.
      </span>
      {switchedOff ? (
        <span className="cap warn-line">«Автопродление через Platega» выключено: кнопки «СБП с автопродлением» у клиентов не будет.</span>
      ) : !methodOn ? (
        <span className="cap warn-line">Отметьте «СБП с автопродлением» в способах оплаты ниже, иначе кнопки у клиентов не будет.</span>
      ) : null}
      {terms === null && !failed ? <span className="cap">Загружаем сроки тарифов…</span> : null}
      {failed ? <span className="cap warn-line">Сроки тарифов не загрузились. Откройте настройку ещё раз.</span> : null}
      {fit.map((term) => (
        <div key={`${term.tariff_id}:${term.period_id}`} className="pay-mrow">
          <span className="pay-mname">{termName(term)}</span>
          <span className="pay-mhint muted">
            {capital(term.every ?? '')} · {money(term.amount)}
          </span>
        </div>
      ))}
      {terms !== null && fit.length === 0 ? <span className="cap">Ни один срок тарифов на продаже Platega так не списывает.</span> : null}
      {rest.length > 0 ? (
        <details className="pay-more">
          <summary>
            {otherText(rest.length)}
            <span className="muted"> · Platega так не списывает</span>
          </summary>
          {rest.map((term) => (
            <div key={`${term.tariff_id}:${term.period_id}`} className="pay-mrow">
              <span className="pay-mname">{termName(term)}</span>
              <span className="pay-mhint muted">{whyNot(term)}</span>
            </div>
          ))}
        </details>
      ) : null}
      {stats && live > 0 ? (
        <span className="cap">
          Сейчас автопродление Platega у {live} {plural(live, 'подписки', 'подписок', 'подписок')}
          {stats.next_charge_at ? `, ближайшее списание около ${dateLong(stats.next_charge_at)}` : ''}.
          {stats.old_price > 0 ? ` По прежней цене списываются ${stats.old_price}.` : ''}
        </span>
      ) : null}
    </div>
  );
}
