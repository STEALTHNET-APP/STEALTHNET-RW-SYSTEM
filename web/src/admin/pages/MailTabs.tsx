import { Link, useLocation } from 'react-router';
import { usePhoneTabs } from '../phoneTabs';
import './bot.css';

const TABS = [
  { to: '/admin/settings/mail', label: 'Отправка' },
  { to: '/admin/settings/mail/letters', label: 'Шаблоны писем' },
  { to: '/admin/settings/mail/layout', label: 'Оформление' },
];

export function MailTabs() {
  const { pathname } = useLocation();
  const { phone, row } = usePhoneTabs(pathname);
  return (
    <nav ref={row} aria-label="Почта" className={phone ? 'chips flt-scroll ph-tabs' : 'bt-tabs'}>
      {TABS.map((tab) => (
        <Link key={tab.to} to={tab.to} className={phone ? 'chip' : 'hov'} aria-current={pathname === tab.to ? 'page' : undefined}>
          {tab.label}
        </Link>
      ))}
    </nav>
  );
}
