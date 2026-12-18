import { lazy } from 'react';
import { useParams } from 'react-router';
import { Pending } from '../pages/Pending';

const Analytics = lazy(() => import('../analytics/Analytics').then((m) => ({ default: m.Analytics })));
const Broadcasts = lazy(() => import('../broadcast/Broadcasts').then((m) => ({ default: m.Broadcasts })));
const Gifts = lazy(() => import('../gifts/Gifts').then((m) => ({ default: m.Gifts })));
const Contests = lazy(() => import('../contests/Contests').then((m) => ({ default: m.Contests })));
const Promo = lazy(() => import('../promo/Promo').then((m) => ({ default: m.Promo })));
const PromoLinks = lazy(() => import('../promolinks/PromoLinks').then((m) => ({ default: m.PromoLinks })));
const Referral = lazy(() => import('../referral/Referral').then((m) => ({ default: m.Referral })));
const Roulette = lazy(() => import('../roulette/Roulette').then((m) => ({ default: m.Roulette })));
const StatsBot = lazy(() => import('../statsbot/StatsBot').then((m) => ({ default: m.StatsBot })));
const Utm = lazy(() => import('../utm/Utm').then((m) => ({ default: m.Utm })));
const Leaving = lazy(() => import('../leaving/Leaving').then((m) => ({ default: m.Leaving })));
const Carryover = lazy(() => import('../carryover/Carryover').then((m) => ({ default: m.Carryover })));
const Automations = lazy(() => import('../automations/Automations').then((m) => ({ default: m.Automations })));

export function ModuleScreen() {
  const { module = '' } = useParams();
  switch (module) {
    case 'analytics':
      return <Analytics />;
    case 'broadcast':
      return <Broadcasts />;
    case 'promo':
      return <Promo />;
    case 'gifts':
      return <Gifts />;
    case 'promolinks':
      return <PromoLinks />;
    case 'referral':
      return <Referral />;
    case 'contests':
      return <Contests />;
    case 'roulette':
      return <Roulette />;
    case 'stats_bot':
      return <StatsBot />;
    case 'utm':
      return <Utm />;
    case 'automations':
      return <Automations />;
    case 'leaving':
      return <Leaving />;
    case 'carryover':
      return <Carryover />;
    default:
      return <Pending title="Модуль" />;
  }
}
