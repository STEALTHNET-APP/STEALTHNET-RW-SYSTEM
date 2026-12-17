import { useEffect, useState } from 'react';
import { api } from '../../lib/api';
import { QUOTAS, quotaLine, type ClientQuota } from '../protect/quotaModel';

export function QuotaFacts({ clientId, subscriptionId, phone }: { clientId: number; subscriptionId: number; phone?: boolean }) {
  const [quotas, setQuotas] = useState<ClientQuota[]>([]);

  useEffect(() => {
    let live = true;
    setQuotas([]);
    api<{ quotas: ClientQuota[] }>(`${QUOTAS}/clients/${clientId}`)
      .then((found) => {
        if (live) {
          setQuotas(found.quotas.filter((q) => q.subscription_id === subscriptionId));
        }
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [clientId, subscriptionId]);

  return quotas.map((q) => {
    const line = quotaLine(q);
    if (phone) {
      return (
        <div key={q.rule_id} className="pc-fact">
          <dt>{q.title}</dt>
          <dd>
            <span className={q.event_id === null ? undefined : 'pc-warn'}>{line.text}</span>, {line.note}
          </dd>
        </div>
      );
    }
    return (
      <div key={q.rule_id} className="cc-fact">
        <span className="muted">{q.title}</span>
        <span className="cc-fact-v cc-renewal">
          <span style={{ color: q.event_id === null ? 'inherit' : 'var(--warn)' }}>{line.text}</span>
          <span className="muted cc-renewal-note">{line.note}</span>
        </span>
      </div>
    );
  });
}
