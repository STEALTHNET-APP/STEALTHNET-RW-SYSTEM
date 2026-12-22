import { useEffect, useMemo, useState } from 'react';
import { t } from '../lib/i18n';
import { QrCode } from '../lib/qr';
import { qrPng, refFileName, saveBlob, sheetPng } from '../lib/qrFiles';
import { inviteSheet } from '../lib/referral';
import { initData, openExternal } from './telegram';

type Kind = 'site' | 'bot';
type Props = { siteLink: string; botLink: string | null; code: string; brand: string; cabinet: boolean };

function shareable(file: File): boolean {
  return typeof navigator.canShare === 'function' && navigator.canShare({ files: [file] });
}

function usePng(make: () => Promise<Blob>, name: string) {
  const [file, setFile] = useState<File | null>(null);
  const [failed, setFailed] = useState(false);
  const inside = initData() !== '';

  useEffect(() => {
    let alive = true;
    setFile(null);
    setFailed(false);
    make()
      .then((blob) => {
        if (alive) {
          setFile(new File([blob], name, { type: 'image/png' }));
        }
      })
      .catch(() => {
        if (alive) {
          setFailed(true);
        }
      });
    return () => {
      alive = false;
    };
  }, [make, name]);

  const share = inside && file !== null && shareable(file);

  const save = async () => {
    if (!file) {
      return;
    }
    setFailed(false);
    if (!share) {
      saveBlob(file, file.name);
      return;
    }
    try {
      await navigator.share({ files: [file] });
    } catch (err) {
      setFailed(!(err instanceof DOMException && err.name === 'AbortError'));
    }
  };

  return { ready: file !== null, share, offered: share || !inside, stuck: (inside && file !== null && !share) || failed, save };
}

export function InviteQr({ siteLink, botLink, code, brand, cabinet }: Props) {
  const [kind, setKind] = useState<Kind>('site');
  const shown: Kind = botLink ? kind : 'site';
  const link = shown === 'bot' && botLink ? botLink : siteLink;
  const makeCode = useMemo(() => () => qrPng(link), [link]);
  const makeSheet = useMemo(() => () => sheetPng(inviteSheet(brand, code, siteLink, botLink)), [brand, code, siteLink, botLink]);
  const picture = usePng(makeCode, refFileName(code, shown, 'png'));
  const sheet = usePng(makeSheet, refFileName(code, 'print', 'png'));

  return (
    <>
      {botLink ? (
        <div className="mn-seg small" role="group" aria-label={t('Куда ведёт код')}>
          <button type="button" aria-pressed={shown === 'site'} onClick={() => setKind('site')}>
            {t('Сайт')}
          </button>
          <button type="button" aria-pressed={shown === 'bot'} onClick={() => setKind('bot')}>
            {t('Telegram-бот')}
          </button>
        </div>
      ) : null}
      <QrCode text={link} size={200} ecc="M" label={shown === 'site' ? t('QR-код ссылки на сайт') : t('QR-код ссылки на бота')} />
      {picture.offered ? (
        <button type="button" className="mn-btn2 press" onClick={() => void picture.save()} disabled={!picture.ready}>
          {picture.share ? t('Сохранить или отправить картинку') : t('Скачать PNG')}
        </button>
      ) : null}
      {picture.stuck ? <span className="mn-muted small mn-qr-note">{t('Чтобы сохранить код, сделайте снимок экрана.')}</span> : null}
      {sheet.offered ? (
        <>
          <button type="button" className="mn-btn2 press mn-print" onClick={() => void sheet.save()} disabled={!sheet.ready}>
            {t('Скачать для печати')}
          </button>
          <span className="mn-muted small mn-qr-note">
            {botLink ? t('Для печати: лист A5 с обоими кодами, подписями и кодом приглашения.') : t('Для печати: лист A5 с кодом, подписью и кодом приглашения.')}
          </span>
        </>
      ) : null}
      {sheet.stuck && cabinet ? (
        <>
          <span className="mn-muted small mn-qr-note">{t('Здесь файл сохранить нельзя. Лист для печати можно скачать в кабинете на сайте.')}</span>
          <button type="button" className="mn-btn2 press mn-print" onClick={() => openExternal(`${window.location.origin}/cabinet/friends`)}>
            {t('Открыть кабинет на сайте')}
          </button>
        </>
      ) : null}
    </>
  );
}
