import { Link, useLocation } from 'react-router';
import { AUTO_ROOT, ROOT, SITE_ROOT, TEMPLATES_ROOT } from './model';
import '../pages/bot.css';

export function BroadcastTabs() {
  const { pathname } = useLocation();
  const tab = pathname.startsWith(AUTO_ROOT)
    ? 'auto'
    : pathname.startsWith(TEMPLATES_ROOT)
      ? 'templates'
      : pathname.startsWith(SITE_ROOT)
        ? 'site'
        : 'once';
  return (
    <nav aria-label="Виды рассылок" className="bt-tabs bc-tabs">
      <Link to={ROOT} className="hov" aria-current={tab === 'once' ? 'page' : undefined}>
        Разовые
      </Link>
      <Link to={TEMPLATES_ROOT} className="hov" aria-current={tab === 'templates' ? 'page' : undefined}>
        Шаблоны
      </Link>
      <Link to={AUTO_ROOT} className="hov" aria-current={tab === 'auto' ? 'page' : undefined}>
        Автоматические
      </Link>
      <Link to={SITE_ROOT} className="hov" aria-current={tab === 'site' ? 'page' : undefined}>
        На сайте
      </Link>
    </nav>
  );
}
