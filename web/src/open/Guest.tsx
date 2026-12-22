import { useEffect, useState } from 'react';
import '../cabinet/cabinet.css';
import { ConnectSteps } from '../cabinet/ConnectSteps';
import { api } from '../lib/api';
import { BrandMark } from '../lib/brand';
import { dateLong, dateTime } from '../lib/format';
import { t, type Lang } from '../lib/i18n';
import { Icon } from '../lib/icons';
import type { useSite } from '../lib/site';
import './guest.css';

export type DevicePage = {
  state: 'ready' | 'preparing' | 'ended';
  locale: Lang;
  tariff: string | null;
  expires_at: string | null;
  subscription_url: string | null;
  happ_link: string | null;
  link_expires_at: string;
};

export const WAIT_MS = 5000;

export function askDevice(token: string): Promise<DevicePage> {
  return api<DevicePage>('/api/public/device-link', { method: 'POST', body: { token } });
}

export function termLine(page: Pick<DevicePage, 'tariff' | 'expires_at'>): string {
  const date = page.expires_at ? dateLong(page.expires_at, true) : null;
  if (page.tariff) {
    return date ? t('Тариф «{name}», подписка действует до {date}.', { name: page.tariff, date }) : t('Тариф «{name}».', { name: page.tariff });
  }
  return date ? t('Подписка действует до {date}.', { date }) : '';
}

export default function Guest({ page, site, phone, onAgain }: { page: DevicePage; site: NonNullable<ReturnType<typeof useSite>>; phone: boolean; onAgain: () => void }) {
  const [copied, setCopied] = useState(false);
  const [failed, setFailed] = useState(false);
  const [qr, setQr] = useState(false);
  const url = page.subscription_url;
  const remnawave = site.connect?.mode === 'remnawave';

  useEffect(() => {
    if (page.state !== 'preparing') {
      return;
    }
    const timer = window.setTimeout(onAgain, WAIT_MS);
    return () => window.clearTimeout(timer);
  }, [page, onAgain]);

  const copy = async () => {
    if (!url) {
      return;
    }
    try {
      await navigator.clipboard.writeText(url);
      setFailed(false);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch {
      setFailed(true);
    }
  };

  const title = page.state === 'ended' ? t('Подписка закончилась') : page.state === 'preparing' ? t('Подписка готовится') : t('Подключите это устройство');
  const lead =
    page.state === 'ended'
      ? t('Подключить устройство можно после продления. Продлить подписку может тот, кто прислал ссылку.')
      : page.state === 'preparing'
        ? t('Обычно это занимает меньше минуты. Страница обновится сама.')
        : `${termLine(page)} ${t('Входить в кабинет не нужно.')}`.trim();

  return (
    <main className={phone ? 'cb cb-phone og' : 'cb og'}>
      <div className="og-box">
        <div className="oa-brand">
          <BrandMark name={site.brand_name} logo={site.logo_url} className="oa-mark" />
          <span>{site.brand_name.toUpperCase()}</span>
        </div>
        <header className="og-head">
          <h1>{title}</h1>
          <p className="cb-ink2" role={page.state === 'preparing' ? 'status' : undefined}>
            {lead}
          </p>
        </header>
        {page.state === 'ready' && url ? (
          <>
            <section className={remnawave ? 'cb-card' : 'cb-card cb-connect'} aria-label={t('Подключение')}>
              {remnawave ? (
                <>
                  <p className="cb-ink2">{t('На странице подключения есть приложения для вашего устройства и кнопки, которые сами добавят подписку.')}</p>
                  <a className="cb-main" href={url} target="_blank" rel="noreferrer">
                    {t('Открыть страницу подключения')}
                    <Icon name="external" size={18} />
                  </a>
                </>
              ) : (
                <ConnectSteps
                  url={url}
                  happ={page.happ_link}
                  phone={phone}
                  brand={site.brand_name}
                  copied={copied}
                  onCopy={() => void copy()}
                  qr={qr}
                  onQr={() => setQr(!qr)}
                  reissue={null}
                  waiting=""
                />
              )}
              {failed ? (
                <p className="cb-error" role="alert">
                  {t('Браузер не дал скопировать: выделите ссылку вручную')}
                  <span className="oa-url mono">{url}</span>
                </p>
              ) : null}
            </section>
            <p className="oa-note">{t('Ссылка работает до {time}. Не пересылайте её: по ней можно подключиться к этой подписке.', { time: dateTime(page.link_expires_at) })}</p>
          </>
        ) : null}
      </div>
    </main>
  );
}
