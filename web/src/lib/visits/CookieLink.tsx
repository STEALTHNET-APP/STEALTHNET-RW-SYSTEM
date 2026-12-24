import { t } from '../i18n';
import { VISITS, askAgain } from './consent';
import './visits.css';

export function CookieLink() {
  return VISITS?.ask ? (
    <button type="button" className="vst-link" onClick={askAgain}>
      {t('Файлы cookie')}
    </button>
  ) : null;
}
