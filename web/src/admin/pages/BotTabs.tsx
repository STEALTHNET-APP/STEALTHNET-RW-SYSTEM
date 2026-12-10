import { Link, useLocation } from 'react-router';
import { usePhoneTabs } from '../phoneTabs';
import { useSession } from '../session';
import './bot.css';

const TABS = [
  { to: '/admin/settings/bot', label: 'Подключение' },
  { to: '/admin/settings/bot/extra', label: 'Дополнительные боты', need: 'bot_management' as const },
  { to: '/admin/settings/bot/texts', label: 'Тексты и кнопки' },
  { to: '/admin/settings/bot/layout', label: 'Порядок кнопок' },
  { to: '/admin/settings/bot/images', label: 'Картинки' },
];

export function BotTabs() {
  const { pathname } = useLocation();
  const { can } = useSession();
  const { phone, row } = usePhoneTabs(pathname);
  return (
    <nav ref={row} aria-label="Настройки бота" className={phone ? 'chips flt-scroll ph-tabs' : 'bt-tabs'}>
      {TABS.filter((tab) => !tab.need || can(tab.need)).map((tab) => (
        <Link key={tab.to} to={tab.to} className={phone ? 'chip' : 'hov'} aria-current={pathname === tab.to ? 'page' : undefined}>
          {tab.label}
        </Link>
      ))}
    </nav>
  );
}
