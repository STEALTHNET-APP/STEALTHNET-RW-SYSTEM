import { useParams } from 'react-router';
import { useExtOpen } from '../lib/extModules';
import { t } from '../lib/i18n';

const go = (url: string) => window.location.replace(url);

export function ExtModulePage() {
  const { module = '' } = useParams();
  const { error, retry } = useExtOpen(module, go);
  if (!error) {
    return (
      <p className="cb-muted cb-pad" aria-busy="true">
        {t('Открываем раздел…')}
      </p>
    );
  }
  return (
    <div className="cb-solo-box" role="alert">
      <h1>{t('Раздел не открылся')}</h1>
      <p>{error}</p>
      <button type="button" className="cb-main" onClick={retry}>
        {t('Повторить')}
      </button>
    </div>
  );
}
