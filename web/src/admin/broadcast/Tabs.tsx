import { Link, useLocation } from 'react-router';
import { AUTO_ROOT, ROOT, TEMPLATES_ROOT } from './model';
import '../pages/bot.css';

export function BroadcastTabs() {
  const { pathname } = useLocation();
  const tab = pathname.startsWith(AUTO_ROOT) ? 'auto' : pathname.startsWith(TEMPLATES_ROOT) ? 'templates' : 'once';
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
    </nav>
  );
}
