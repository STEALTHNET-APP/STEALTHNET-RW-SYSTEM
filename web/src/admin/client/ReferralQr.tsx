import { useEffect, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { QrCode } from '../../lib/qr';
import { refFileName, saveQrPng, saveQrSvg, saveSheet, type Sheet } from '../../lib/qrFiles';
import { siteInviteLink } from '../../lib/referral';
import { Dialog } from './dialogs';

type Links = { code: string; bot_link: string | null; site_url: string | null; brand: string };
type Kind = 'site' | 'bot';

function referralSheet(links: Links, site: string): Sheet {
  return {
    brand: links.brand,
    footer: `Код приглашения: ${links.code}`,
    items: [{ label: 'Сайт', url: site }, ...(links.bot_link ? [{ label: 'Telegram-бот', url: links.bot_link }] : [])],
  };
}

export function ReferralQrDialog({ clientId, onClose }: { clientId: number; onClose: () => void }) {
  const [links, setLinks] = useState<Links | null>(null);
  const [kind, setKind] = useState<Kind>('site');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    let alive = true;
    api<Links>(`/api/admin/clients/${clientId}/referrals/links`)
      .then((data) => {
        if (alive) {
          setLinks(data);
        }
      })
      .catch((err) => {
        if (alive) {
          setError(err instanceof ApiError ? err.message : 'Ссылки не загрузились');
        }
      });
    return () => {
      alive = false;
    };
  }, [clientId]);

  const site = links ? siteInviteLink(links.code, links.site_url ?? window.location.origin) : null;
  const shownKind: Kind = kind === 'bot' && links?.bot_link ? 'bot' : 'site';
  const shown = shownKind === 'bot' ? (links?.bot_link ?? null) : site;

  const pick = (next: Kind) => {
    setKind(next);
    setCopied(false);
    setError(null);
  };

  const run = async (work: () => void | Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch {
      setError('Браузер не дал сохранить файл');
    } finally {
      setBusy(false);
    }
  };

  const copy = async (text: string) => {
    setError(null);
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
    } catch {
      setError('Браузер не дал скопировать ссылку');
    }
  };

  return (
    <Dialog title="QR-коды приглашения" busy={busy} onClose={onClose}>
      {links?.bot_link ? (
        <div className="segs" role="group" aria-label="Куда ведёт QR-код">
          <button type="button" aria-pressed={shownKind === 'site'} onClick={() => pick('site')}>
            Сайт
          </button>
          <button type="button" aria-pressed={shownKind === 'bot'} onClick={() => pick('bot')}>
            Telegram-бот
          </button>
        </div>
      ) : null}
      {links && shown && site ? (
        <>
          <QrCode text={shown} size={240} ecc="M" label={shownKind === 'bot' ? 'QR-код ссылки на бота' : 'QR-код ссылки на сайт'} />
          <p className="mono cal-url">{shown}</p>
          <div className="dialog-actions">
            <button type="button" className="b34 hov" onClick={() => void copy(shown)}>
              {copied ? 'Скопировано' : 'Скопировать'}
            </button>
            <button type="button" className="b34 hov" disabled={busy} onClick={() => void run(() => saveQrPng(shown, refFileName(links.code, shownKind, 'png')))}>
              Скачать PNG
            </button>
            <button type="button" className="b34 hov" disabled={busy} onClick={() => void run(() => saveQrSvg(shown, refFileName(links.code, shownKind, 'svg')))}>
              Скачать SVG
            </button>
          </div>
          <p className="muted">
            Код приглашения <span className="mono">{links.code}</span>. Лист для печати — A5 {links.bot_link ? 'с обоими кодами' : 'с кодом'}, подписями и кодом приглашения.
          </p>
        </>
      ) : error ? null : (
        <p className="muted">Загружаем ссылки…</p>
      )}
      {error ? (
        <p role="alert" className="err">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button
          type="button"
          className="btn-main btn"
          disabled={!links || !site || busy}
          onClick={() => links && site && void run(() => saveSheet(referralSheet(links, site), refFileName(links.code, 'print', 'png')))}
        >
          Скачать для печати
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Закрыть
        </button>
      </div>
    </Dialog>
  );
}
