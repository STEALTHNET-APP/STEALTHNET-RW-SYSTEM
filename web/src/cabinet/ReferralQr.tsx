import { useState } from 'react';
import { t } from '../lib/i18n';
import { QrCode } from '../lib/qr';
import { refFileName, saveQrPng, saveQrSvg, saveSheet, type Sheet } from '../lib/qrFiles';

type Props = { link: string; kind: 'site' | 'bot'; code: string; sheet: Sheet };

export function ReferralQr({ link, kind, code, sheet }: Props) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  const run = async (work: () => void | Promise<void>) => {
    setBusy(true);
    setFailed(false);
    try {
      await work();
    } catch {
      setFailed(true);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="cb-refqr">
      <QrCode text={link} size={200} ecc="M" label={kind === 'site' ? t('QR-код ссылки на сайт') : t('QR-код ссылки на бота')} />
      <div className="cb-refqr-side">
        <div className="cb-btns">
          <button type="button" className="cb-second" disabled={busy} onClick={() => void run(() => saveQrPng(link, refFileName(code, kind, 'png')))}>
            {t('Скачать PNG')}
          </button>
          <button type="button" className="cb-second" disabled={busy} onClick={() => void run(() => saveQrSvg(link, refFileName(code, kind, 'svg')))}>
            {t('Скачать SVG')}
          </button>
        </div>
        <button type="button" className="cb-second" disabled={busy} onClick={() => void run(() => saveSheet(sheet, refFileName(code, 'print', 'png')))}>
          {t('Скачать для печати')}
        </button>
        <p className="cb-small cb-muted">
          {sheet.items.length > 1 ? t('Для печати: лист A5 с обоими кодами, подписями и кодом приглашения.') : t('Для печати: лист A5 с кодом, подписью и кодом приглашения.')}
        </p>
        {failed ? (
          <p className="cb-error" role="alert">
            {t('Браузер не дал сохранить файл')}
          </p>
        ) : null}
      </div>
    </div>
  );
}
