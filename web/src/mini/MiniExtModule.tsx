import { useParams } from 'react-router';
import { extIcon, extPath, useExtButtons, useExtOpen, withTelegram, type ExtButton } from '../lib/extModules';
import { t } from '../lib/i18n';
import { BackHead, useMini } from './MiniApp';
import type { RowView } from './sections';
import { launchParams, webApp } from './telegram';

const go = (url: string) => window.location.replace(withTelegram(url, launchParams(), webApp()?.isFullscreen === true));

export function useExtRows(): RowView[] {
  const { demo } = useMini();
  return useExtButtons(!demo).map((item: ExtButton) => ({
    key: `ext-${item.module}`,
    label: item.button,
    icon: extIcon(item.icon),
    target: { to: extPath('/app', item.module) },
    away: false,
  }));
}

export function MiniExtModule() {
  const { module = '' } = useParams();
  const { error, retry } = useExtOpen(module, go);
  return (
    <main className="mn-page" aria-busy={!error}>
      <BackHead title={error ? t('Раздел не открылся') : t('Открываем раздел…')} />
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
