import { useLocation, useParams } from 'react-router';
import { useExtOpen, withTelegram } from '../lib/extModules';
import { t } from '../lib/i18n';
import { backTarget } from './back';
import { BackHead } from './MiniApp';
import { launchParams, webApp } from './telegram';

const go = (url: string) => window.location.replace(withTelegram(url, launchParams(), webApp()?.isFullscreen === true));

export function MiniExtModule() {
  const { module = '' } = useParams();
  const { pathname, search } = useLocation();
  const back = backTarget(pathname, search) ?? '/app';
  const { error, retry } = useExtOpen(module, go, back === '/app/profile' ? 'profile' : undefined);
  return (
    <main className="mn-page" aria-busy={!error}>
      <BackHead title={error ? t('Раздел не открылся') : t('Открываем раздел…')} to={back} />
      {error ? (
        <>
          <p className="mn-note" role="alert">
            {error}
          </p>
          <button type="button" className="mn-main press" onClick={retry}>
            {t('Повторить')}
          </button>
        </>
      ) : null}
    </main>
  );
}
