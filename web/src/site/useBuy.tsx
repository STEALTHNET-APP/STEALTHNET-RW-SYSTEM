import { lazy, Suspense, useState, type MouseEvent, type ReactNode } from 'react';
import { useNavigate } from 'react-router';
import { buyPath, type BuyPick } from '../buy/model';
import { api } from '../lib/api';
import type { Site } from '../lib/types';

const BuyWindow = lazy(() => import('../buy/BuyWindow').then((m) => ({ default: m.BuyWindow })));

export type BuyLink = (tariff: number, period: number) => { to: string; onClick?: (event: MouseEvent) => void };

export function useBuy(site: Site | null): { link: BuyLink; window: ReactNode } {
  const [pick, setPick] = useState<BuyPick | null>(null);
  const navigate = useNavigate();
  const guest = site?.client_access?.guest_buy === true;
  const open = async (next: BuyPick) => {
    try {
      await api('/api/client/me');
      navigate(buyPath(next, false));
    } catch {
      setPick(next);
    }
  };
  const link: BuyLink = (tariff, period) => {
    const next = { tariff, period };
    if (!guest) {
      return { to: buyPath(next, false) };
    }
    return {
      to: buyPath(next, true),
      onClick: (event) => {
        if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) {
          return;
        }
        event.preventDefault();
        void open(next);
      },
    };
  };
  return {
    link,
    window:
      site && pick ? (
        <Suspense fallback={null}>
          <BuyWindow site={site} pick={pick} onClose={() => setPick(null)} />
        </Suspense>
      ) : null,
  };
}
