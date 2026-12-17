import { BrandMark } from '../lib/brand';
import { useAccept, type ConsentAsk } from '../lib/consent';
import { documentTitle, documentUrl } from '../lib/documents';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import type { Site } from '../lib/types';
import { openExternal } from './telegram';

export function MiniConsent({ site, ask, reload }: { site: Site; ask: ConsentAsk; reload: () => Promise<void> }) {
  const { busy, error, accept } = useAccept(ask, reload);
  return (
    <div className="mn mn-solo mn-maint">
      <BrandMark name={site.brand_name} logo={site.logo_url} className="mn-logo" />
      <h1>{t('Примите документы')}</h1>
      <p className="mn-maint-text">{t('Чтобы открыть приложение, прочитайте документы и примите их.')}</p>
      <ul className="mn-consent-list">
        {ask.documents.map((doc) => (
          <li key={doc.url}>
            <button type="button" onClick={() => openExternal(documentUrl(doc))}>
              <span>{documentTitle(doc)}</span>
              <Icon name="external" size={18} />
            </button>
          </li>
        ))}
      </ul>
      {error ? (
        <p className="mn-error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="mn-gate-btns">
        <button type="button" className="mn-main" onClick={accept} disabled={busy}>
          {busy ? t('Сохраняем…') : t('Принимаю')}
        </button>
      </div>
    </div>
  );
}
