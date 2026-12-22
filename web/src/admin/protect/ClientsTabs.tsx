import { Link, useLocation } from 'react-router';
import { usePhoneTabs } from '../phoneTabs';
import { useSession } from '../session';
import { protectSections, seesProtect, type Sections } from './sections';
import { ANTISHARE_PAGE, GEOGRAPHY_PAGE } from './shareModel';
import '../pages/bot.css';
import './protect.css';

export function useProtectSections(): Sections {
  const { me, can } = useSession();
  return protectSections(me.modules, seesProtect(can));
}

export function ClientsTabs() {
  const available = useProtectSections();
  const { pathname } = useLocation();
  const extra = Object.values(available).filter(Boolean).length + (available.antishare ? 1 : 0);
  const { phone, row } = usePhoneTabs(`${pathname} ${extra}`);
  const tabs: Array<[boolean, string, string]> = [
    [true, '/admin/clients', 'Все клиенты'],
    [true, '/admin/clients/traffic', 'Трафик'],
    [available.antibot, '/admin/clients/antibot', 'Антибот'],
    [available.limits, '/admin/clients/limits', 'Лимиты трафика'],
    [available.torrents, '/admin/clients/torrents', 'Торренты'],
    [available.antishare, ANTISHARE_PAGE, 'Анти-шаринг'],
    [available.antishare, GEOGRAPHY_PAGE, 'География'],
    [available.blocks, '/admin/clients/blocks', 'Блокировки'],
  ];
  const rows = extra === 2 ? ' pt-tabs-two' : extra > 2 ? ' pt-tabs-wrap' : '';
  return (
    <nav ref={row} aria-label="Разделы клиентов" className={phone ? 'chips flt-scroll ph-tabs' : `bt-tabs pt-tabs${rows}`}>
      {tabs
        .filter(([shown]) => shown)
        .map(([, to, label]) => (
          <Link key={to} to={to} className={phone ? 'chip' : 'hov'} aria-current={pathname === to ? 'page' : undefined}>
            {label}
          </Link>
        ))}
    </nav>
  );
}
