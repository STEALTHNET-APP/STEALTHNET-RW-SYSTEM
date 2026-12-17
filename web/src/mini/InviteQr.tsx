import { useEffect, useState } from 'react';
import { t } from '../lib/i18n';
import { QrCode } from '../lib/qr';
import { qrPng, refFileName, saveBlob } from '../lib/qrFiles';
import { initData } from './telegram';

type Kind = 'site' | 'bot';
type Props = { siteLink: string; botLink: string | null; code: string };

function shareable(file: File): boolean {
  return typeof navigator.canShare === 'function' && navigator.canShare({ files: [file] });
}

export function InviteQr({ siteLink, botLink, code }: Props) {
  const [kind, setKind] = useState<Kind>('site');
  const [file, setFile] = useState<File | null>(null);
  const [failed, setFailed] = useState(false);
  const shown: Kind = botLink ? kind : 'site';
  const link = shown === 'bot' && botLink ? botLink : siteLink;
  const inside = initData() !== '';

  useEffect(() => {
    let alive = true;
    setFile(null);
    setFailed(false);
    qrPng(link)
      .then((blob) => {
        if (alive) {
          setFile(new File([blob], refFileName(code, shown, 'png'), { type: 'image/png' }));
        }
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [code, link, shown]);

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
      {share || !inside ? (
        <button type="button" className="mn-btn2 press" onClick={() => void save()} disabled={!file}>
          {share ? t('Сохранить или отправить картинку') : t('Скачать PNG')}
        </button>
      ) : null}
      {(inside && file && !share) || failed ? <span className="mn-muted small mn-qr-note">{t('Чтобы сохранить код, сделайте снимок экрана.')}</span> : null}
    </>
  );
}
