import { Fragment, useState } from 'react';
import { ApiError } from '../lib/api';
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
  invalid?: boolean;
};

export function ConsentTick({ documents, on, onChange, text, required, disabled, invalid }: TickProps) {
  return (
    <label className="cb-consent-tick">
      <input
        type="checkbox"
        checked={on}
        required={required}
        disabled={disabled}
        aria-invalid={invalid || undefined}
        onChange={(event) => onChange(event.target.checked)}
      />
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

const PAYMENT_REFUSALS = ['consent.payment_required', 'consent.payment_changed'];

export function usePaymentConsent(site: Site) {
  const prompts = site.payment_consents ?? [];
  const [accepted, setAccepted] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const missing = prompts.filter((prompt) => prompt.required && !accepted.includes(prompt.version));
  const checked = prompts.filter((prompt) => accepted.includes(prompt.version));
  const toggle = (version: string, on: boolean) => {
    setAccepted((current) => (on ? [...current, version] : current.filter((v) => v !== version)));
    setError(null);
  };
  return {
    take: (): string[] | undefined | false => {
      if (missing.length) {
        setError(missing.length > 1 ? t('Чтобы оплатить, отметьте обязательные галочки') : t('Чтобы оплатить, отметьте обязательную галочку'));
        return false;
      }
      return checked.length ? checked.map((prompt) => prompt.version) : undefined;
    },
    reset: () => {
      setAccepted([]);
      setError(null);
    },
    refused: (err: unknown): boolean => {
      if (!(err instanceof ApiError) || !PAYMENT_REFUSALS.includes(err.code)) {
        return false;
      }
      setError(err.message);
      return true;
    },
    tick: (busy: boolean) =>
      prompts.length ? (
        <div className="cb-pay-consent">
          {prompts.map((prompt) => (
            <ConsentTick
              key={prompt.version}
              documents={prompt.documents}
              text={lang() === 'en' ? prompt.text_en : prompt.text}
              required={prompt.required}
              disabled={busy}
              invalid={error !== null && missing.includes(prompt)}
              on={accepted.includes(prompt.version)}
              onChange={(on) => toggle(prompt.version, on)}
            />
          ))}
          {error ? (
            <p className="cb-error" role="alert">
              {error}
            </p>
          ) : null}
        </div>
      ) : null,
  };
}
