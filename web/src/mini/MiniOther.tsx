import { useState } from 'react';
import { Link } from 'react-router';
import { placesLeft, shareText, telegramShare, useDeviceLink } from '../cabinet/deviceLink';
import type { Device, SubscriptionView } from '../cabinet/model';
import { placesLine } from '../cabinet/places';
import { dateTime } from '../lib/format';
import { t } from '../lib/i18n';
import { QrCode } from '../lib/qr';
import { openExternal, webApp } from './telegram';

type Props = { view: SubscriptionView; devices: Device[] | null; limit: number | null; brand: string; renew: string; mayBuy: boolean; mayDrop: boolean };

export function MiniOther({ view, devices, limit, brand, renew, mayBuy, mayDrop }: Props) {
  const [qr, setQr] = useState(false);
  const device = useDeviceLink(view.subscription.id, view.subscription_url ?? null);
  const left = placesLeft(devices?.length ?? view.subscription.mirror.devices_count ?? 0, limit);
  const { url } = device;
  const lead = <span className="mn-ink2">{t('На нём откроется страница с приложением и инструкцией. Входить в кабинет не нужно.')}</span>;
  const places = left !== null && limit !== null ? placesLine(left, limit) : '';

  let body;
  if (view.status === 'expired') {
    body = (
      <>
        <span className="mn-ink2">{t('Подписка закончилась. Продлите её, чтобы подключить другое устройство.')}</span>
        <Link to={renew} className="mn-main sm press">
          {t('Продлить')}
        </Link>
      </>
    );
  } else if (url) {
    body = (
      <>
        {lead}
        <button type="button" className="mn-main sm press" onClick={() => openExternal(telegramShare(url, shareText(brand), !!webApp()?.openTelegramLink))}>
          {t('Отправить в Telegram')}
        </button>
        <span className="mn-two">
          <button type="button" className="mn-btn2 press" onClick={() => void device.copy()}>
            {device.copied ? t('Скопировано') : t('Скопировать')}
          </button>
          <button type="button" className="mn-btn2 press" aria-expanded={qr} onClick={() => setQr(!qr)}>
            {qr ? t('Скрыть QR-код') : t('QR-код')}
          </button>
        </span>
        {qr ? (
          <span className="mn-other-qr">
            <QrCode text={url} size={200} label={t('QR-код для другого устройства')} />
            <span className="mn-hint">{t('Наведите камеру другого устройства')}</span>
          </span>
        ) : null}
        {device.error ? <span className="mn-other-url mono">{url}</span> : null}
      </>
    );
  } else if (left === 0) {
    body = (
      <>
        <span className="mn-ink2">{mayBuy ? t('Все места заняты. Отключите одно из устройств или докупите место.') : t('Все места заняты. Чтобы подключить новое устройство, отключите одно из старых.')}</span>
        {mayDrop ? (
          <button type="button" className="mn-main sm press" onClick={() => document.getElementById('devices')?.scrollIntoView({ behavior: 'smooth' })}>
            {t('Отключить устройство')}
          </button>
        ) : null}
        {mayBuy ? (
          <Link to="/app/addons?kind=devices" className="mn-btn2 press mn-btn-link">
            {t('Докупить место')}
          </Link>
        ) : null}
      </>
    );
  } else {
    body = (
      <>
        {lead}
        <button type="button" className="mn-main sm press" onClick={() => void device.create()} disabled={!view.subscription_url || device.busy}>
          {device.busy ? t('Подождите…') : t('Получить ссылку')}
        </button>
      </>
    );
  }

  const until = device.until
    ? url
      ? t('Ссылка работает до {time}. Отправляйте её только своим.', { time: dateTime(device.until) })
      : t('Созданная раньше ссылка работает до {time}.', { time: dateTime(device.until) })
    : '';
  const hint = [view.status !== 'expired' && left !== 0 ? places : '', until].filter(Boolean).join(' ');

  return (
    <section id="other" aria-label={t('Подключить другое устройство')} className="mn-card mn-pad mn-other">
      <strong className="mn-big">{t('Подключить другое устройство')}</strong>
      {body}
      {device.error ? (
        <span className="mn-error" role="alert">
          {device.error}
        </span>
      ) : null}
      {hint ? <span className="mn-hint">{hint}</span> : null}
      {device.until ? (
        <button type="button" className="mn-text press" onClick={() => void device.drop()} disabled={device.busy}>
          {t('Отключить ссылку')}
        </button>
      ) : null}
    </section>
  );
}
