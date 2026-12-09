import { useEffect, useState } from 'react';
import { api } from '../../lib/api';
import type { Terms } from './giftModel';

export function GiftModeNote() {
  const [on, setOn] = useState(false);

  useEffect(() => {
    let alive = true;
    api<Terms>('/api/admin/m/referral/model')
      .then((terms) => {
        if (alive) {
          setOn(terms.model === 'gift');
        }
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);

  return on ? <span className="md-warn">Включён «Подарок за друга»: проценты с оплат не начисляются.</span> : null;
}
