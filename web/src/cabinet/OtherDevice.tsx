import { useState } from 'react';
import { Link } from 'react-router';
import { dateTime } from '../lib/format';
import { t } from '../lib/i18n';
import { QrCode } from '../lib/qr';
import { Card, useCabinet } from './CabinetApp';
import { placesLeft, shareText, telegramShare, useDeviceLink } from './deviceLink';
import { deviceLimit } from './DevicesCard';
import type { Device, SubscriptionView } from './model';
import { placesLine } from './places';
import './otherDevice.css';

const same = (path: string) => path;

export function OtherDeviceCard({ view, devices, link = same }: { view: SubscriptionView; devices: Device[] | null; link?: (path: string) => string }) {
  const { me, site, phone } = useCabinet();
  const [qr, setQr] = useState(false);
  const ready = !!view.subscription_url;
  const device = useDeviceLink(view.subscription.id, view.subscription_url ?? null);
  const limit = deviceLimit(view);
  const left = placesLeft(devices?.length ?? view.subscription.mirror.devices_count ?? 0, limit);
  const full = left === 0;
  const expired = view.status === 'expired';
  const mayBuy = me.options !== false && (view.tariff?.devices.extra?.max ?? 0) > 0;
  const mayDrop = site.client_access?.devices !== false;
  const { url } = device;

  const share = () => {
    if (!url) {
      return;
    }
    if (typeof navigator.share === 'function') {
      navigator.share({ text: shareText(site.brand_name), url }).catch(() => undefined);
      return;
    }
    window.location.href = telegramShare(url, shareText(site.brand_name));
  };

  const title = <h2 className="cb-h2">{t('Подключить другое устройство')}</h2>;
  const lead = <p className="cb-ink2">{t('На нём откроется страница с приложением и инструкцией. Входить в кабинет не нужно.')}</p>;
  const places = left !== null && limit !== null ? <p className="cb-small cb-muted">{placesLine(left, limit)}</p> : null;
  const error = device.error ? (
    <p className="cb-error" role="alert">
      {device.error}
    </p>
  ) : null;
  const foot = device.until ? (
    <div className="cb-other-foot">
      <span className="cb-small cb-muted">
        {url ? t('Ссылка работает до {time}. Отправляйте её только своим.', { time: dateTime(device.until) }) : t('Созданная раньше ссылка работает до {time}.', { time: dateTime(device.until) })}
      </span>
      <button type="button" className="cb-text" onClick={() => void device.drop()} disabled={device.busy}>
        {t('Отключить ссылку')}
      </button>
    </div>
  ) : null;

  const stop = expired ? (
    <>
      <p className="cb-ink2">{t('Подписка закончилась. Продлите её, чтобы подключить другое устройство.')}</p>
      <div className={phone ? 'cb-btns col' : 'cb-btns'}>
        <Link to={link('/cabinet/pay')} className="cb-main">
          {t('Продлить')}
        </Link>
      </div>
    </>
  ) : full && !url ? (
    <>
      <p className="cb-ink2">{mayBuy ? t('Все места заняты. Отключите одно из устройств или докупите место.') : t('Все места заняты. Чтобы подключить новое устройство, отключите одно из старых.')}</p>
      <div className={phone ? 'cb-btns col' : 'cb-btns'}>
        {mayDrop ? (
          <button type="button" className="cb-main" onClick={() => document.getElementById('devices')?.scrollIntoView({ behavior: 'smooth' })}>
            {t('Отключить устройство')}
          </button>
        ) : null}
        {mayBuy ? (
          <Link to={link('/cabinet/addons?kind=devices')} className="cb-second">
            {t('Докупить место')}
          </Link>
        ) : null}
      </div>
    </>
  ) : null;

  if (stop || !url) {
    return (
      <Card id="other" className="cb-other" label={t('Подключить другое устройство')}>
        {title}
        {stop ?? (
          <>
            {lead}
            {places}
            <div className={phone ? 'cb-btns col' : 'cb-btns'}>
              <button type="button" className="cb-main" onClick={() => void device.create()} disabled={!ready || device.busy}>
                {device.busy ? t('Подождите…') : t('Получить ссылку')}
              </button>
            </div>
          </>
        )}
        {error}
        {foot}
      </Card>
    );
  }

  const code = (size: number) => (
    <span className="cb-other-qr">
      <QrCode text={url} size={size} label={t('QR-код для другого устройства')} />
      <span className="cb-small cb-muted">{phone ? t('Наведите камеру другого устройства') : t('Наведите камеру телефона')}</span>
    </span>
  );
  const copyText = device.copied ? t('Скопировано') : phone ? t('Скопировать') : t('Скопировать ссылку');

  return (
    <Card id="other" className="cb-other" label={t('Подключить другое устройство')}>
      {phone ? (
        <>
          {title}
          {lead}
          <button type="button" className="cb-main" onClick={share}>
            {t('Отправить ссылку')}
          </button>
          <span className="cb-pair">
            <button type="button" className="cb-second" onClick={() => void device.copy()}>
              {copyText}
            </button>
            <button type="button" className="cb-second" aria-expanded={qr} onClick={() => setQr(!qr)}>
              {qr ? t('Скрыть QR-код') : t('QR-код')}
            </button>
          </span>
          {qr ? code(200) : null}
          {device.error ? <span className="cb-other-url mono">{url}</span> : null}
          {places}
        </>
      ) : (
        <div className="cb-other-row">
          <div className="cb-other-main">
            {title}
            {lead}
            <span className="cb-link cb-other-link mono">{url.replace(/^https?:\/\//, '')}</span>
            <div className="cb-btns">
              <button type="button" className="cb-main" onClick={() => void device.copy()}>
                {copyText}
              </button>
              <a className="cb-second" href={telegramShare(url, shareText(site.brand_name))}>
                {t('Отправить в Telegram')}
              </a>
            </div>
            {places}
          </div>
          {code(176)}
        </div>
      )}
      {error}
      {foot}
    </Card>
  );
}
