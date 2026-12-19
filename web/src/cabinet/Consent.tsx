import { Fragment, useState } from 'react';
import { BrandMark } from '../lib/brand';
import { useAccept, type ConsentAsk } from '../lib/consent';
import { documentTitle, documentUrl } from '../lib/documents';
import { lang, t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import type { Site, SiteDocument } from '../lib/types';

export function ConsentGate({ site, ask, reload, onLogout }: { site: Site; ask: ConsentAsk; reload: () => Promise<void>; onLogout: () => void }) {
  const { busy, error, accept } = useAccept(ask, reload);
  return (
    <div className="cb-solo" data-part="login">
      <div className="cb-solo-box cb-login">
        <div className="cb-brand" aria-hidden="true">
          <BrandMark name={site.brand_name} logo={site.logo_url} className="cb-mark" />
          <span className="cb-brand-name">{site.brand_name.toUpperCase()}</span>
        </div>
        <h1>{t('Примите документы')}</h1>
        <p>{t('Чтобы открыть кабинет, прочитайте документы и примите их.')}</p>
        <ul className="cb-consent-list">
          {ask.documents.map((doc) => (
            <li key={doc.url}>
              <a href={documentUrl(doc)} target="_blank" rel="noreferrer">
                <span>{documentTitle(doc)}</span>
                <Icon name="external" size={18} />
              </a>
            </li>
          ))}
        </ul>
        {error ? (
          <p className="cb-error" role="alert">
            {error}
          </p>
        ) : null}
        <button type="button" className="cb-main" onClick={accept} disabled={busy}>
          {busy ? t('Сохраняем…') : t('Принимаю')}
        </button>
        <button type="button" className="cb-text" onClick={onLogout} disabled={busy}>
          {t('Выйти')}
        </button>
      </div>
    </div>
  );
}

type TickProps = {
  documents: SiteDocument[];
  on: boolean;
  onChange: (on: boolean) => void;
  text?: string;
  required?: boolean;
  disabled?: boolean;
};

export function ConsentTick({ documents, on, onChange, text, required, disabled }: TickProps) {
  return (
    <label className="cb-consent-tick">
      <input type="checkbox" checked={on} required={required} disabled={disabled} onChange={(event) => onChange(event.target.checked)} />
      <span>
        {required === false ? <span className="cb-small cb-muted">{t('Необязательно')}. </span> : null}
        {text || t('Принимаю документы:')}{' '}
        {documents.map((doc, index) => (
          <Fragment key={doc.url}>
            {index ? ', ' : ''}
            <a href={documentUrl(doc)} target="_blank" rel="noreferrer">
              {documentTitle(doc)}
            </a>
          </Fragment>
        ))}
      </span>
    </label>
  );
}

export function usePaymentConsent(site: Site) {
  const prompts = site.payment_consents ?? [];
  const [accepted, setAccepted] = useState<string[]>([]);
  const checked = prompts.filter((prompt) => accepted.includes(prompt.version));
  return {
    blocked: prompts.some((prompt) => prompt.required && !accepted.includes(prompt.version)),
    versions: checked.length ? checked.map((prompt) => prompt.version) : undefined,
    reset: () => setAccepted([]),
    tick: (busy: boolean) => prompts.map((prompt) => (
      <ConsentTick
        key={prompt.version}
        documents={prompt.documents}
        text={lang() === 'en' ? prompt.text_en : prompt.text}
        required={prompt.required}
        disabled={busy}
        on={accepted.includes(prompt.version)}
        onChange={(on) => setAccepted((current) => on ? [...current, prompt.version] : current.filter((v) => v !== prompt.version))}
      />
    )),
  };
}
