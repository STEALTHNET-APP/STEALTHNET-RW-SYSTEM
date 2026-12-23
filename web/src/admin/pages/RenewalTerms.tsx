import { useEffect, useState } from 'react';
import { api } from '../../lib/api';
import { dateLong, money, plural } from '../../lib/format';
import type { Currency } from '../../lib/types';

export type Term = {
  tariff_id: number;
  tariff: string;
  period_id: number;
  days: number;
  amount: { minor: number; currency: Currency } | null;
  every: string | null;
};

type Stats = { active: number; cancelling: number; next_charge_at: string | null; old_price: number };

type Props = {
  provider: string;
  title: string;
  hint: string;
  warning: string | null;
  whyNot?: (term: Term) => string | null;
};

function capital(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

function termName(term: Term): string {
  return `${term.tariff} · ${term.days} ${plural(term.days, 'день', 'дня', 'дней')}`;
}

function reason(term: Term, whyNot?: (term: Term) => string | null): string {
  return term.amount ? (whyNot?.(term) ?? 'Только разовая оплата') : 'Нет цены в валюте сервиса';
}

function otherText(count: number): string {
  return `Ещё ${count} ${plural(count, 'срок', 'срока', 'сроков')} без автопродления`;
}

export function RenewalTerms({ provider, title, hint, warning, whyNot }: Props) {
  const [terms, setTerms] = useState<Term[] | null>(null);
  const [stats, setStats] = useState<Stats | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let alive = true;
    api<Term[]>(`/api/admin/payments/providers/${provider}/renewal-terms`)
      .then((found) => alive && setTerms(found))
      .catch(() => alive && setFailed(true));
    api<Stats>(`/api/admin/payments/providers/${provider}/renewals`)
      .then((found) => alive && setStats(found))
      .catch(() => alive && setStats(null));
    return () => {
      alive = false;
    };
  }, [provider]);

  const fit = (terms ?? []).filter((t) => t.every !== null);
  const rest = (terms ?? []).filter((t) => t.every === null);
  const live = stats ? stats.active + stats.cancelling : 0;

  return (
    <div className="sf-field" style={{ maxWidth: 'none' }} role="group" aria-labelledby={`${provider}-terms`}>
      <span className="sf-label" id={`${provider}-terms`}>
        Сроки с автопродлением
      </span>
      <span className="cap">{hint}</span>
      {warning ? <span className="cap warn-line">{warning}</span> : null}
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
      {terms !== null && fit.length === 0 ? <span className="cap">Ни один срок тарифов на продаже {title} так не списывает.</span> : null}
      {rest.length > 0 ? (
        <details className="pay-more">
          <summary>
            {otherText(rest.length)}
            <span className="muted"> · {title} так не списывает</span>
          </summary>
          {rest.map((term) => (
            <div key={`${term.tariff_id}:${term.period_id}`} className="pay-mrow">
              <span className="pay-mname">{termName(term)}</span>
              <span className="pay-mhint muted">{reason(term, whyNot)}</span>
            </div>
          ))}
        </details>
      ) : null}
      {stats && live > 0 ? (
        <span className="cap">
          Сейчас автопродление {title} у {live} {plural(live, 'подписки', 'подписок', 'подписок')}
          {stats.next_charge_at ? `, ближайшее списание около ${dateLong(stats.next_charge_at)}` : ''}.
          {stats.old_price > 0 ? ` По прежней цене списываются ${stats.old_price}.` : ''}
        </span>
      ) : null}
    </div>
  );
}
