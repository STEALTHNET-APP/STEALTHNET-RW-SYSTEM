import { Link, useLocation } from 'react-router';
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
  if (extra === 0) {
    return null;
  }
  const here = (path: string) => (pathname === path ? 'page' : undefined);
  const rows = extra === 3 ? ' pt-tabs-two' : extra > 3 ? ' pt-tabs-wrap' : '';
  return (
    <nav aria-label="Разделы клиентов" className={`bt-tabs pt-tabs${rows}`}>
      <Link to="/admin/clients" className="hov" aria-current={here('/admin/clients')}>
        Все клиенты
      </Link>
      {available.antibot ? (
        <Link to="/admin/clients/antibot" className="hov" aria-current={here('/admin/clients/antibot')}>
          Антибот
        </Link>
      ) : null}
      {available.limits ? (
        <Link to="/admin/clients/limits" className="hov" aria-current={here('/admin/clients/limits')}>
          Лимиты трафика
        </Link>
      ) : null}
      {available.torrents ? (
        <Link to="/admin/clients/torrents" className="hov" aria-current={here('/admin/clients/torrents')}>
          Торренты
        </Link>
      ) : null}
      {available.antishare ? (
        <Link to={ANTISHARE_PAGE} className="hov" aria-current={here(ANTISHARE_PAGE)}>
          Анти-шаринг
        </Link>
      ) : null}
      {available.antishare ? (
        <Link to={GEOGRAPHY_PAGE} className="hov" aria-current={here(GEOGRAPHY_PAGE)}>
          География
        </Link>
      ) : null}
      {available.blocks ? (
        <Link to="/admin/clients/blocks" className="hov" aria-current={here('/admin/clients/blocks')}>
          Блокировки
        </Link>
      ) : null}
    </nav>
  );
}
