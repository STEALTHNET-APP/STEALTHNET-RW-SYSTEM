import { useEffect, useRef, useState } from 'react';
import { api, ApiError } from '../lib/api';
import { t } from '../lib/i18n';

export type DeviceLink = { path: string; expires_at: string };

export type DeviceLinkState = {
  url: string | null;
  until: string | null;
  busy: boolean;
  error: string | null;
  copied: boolean;
  create: () => Promise<void>;
  drop: () => Promise<void>;
  copy: () => Promise<void>;
};

export function placesLeft(used: number, limit: number | null): number | null {
  return limit === null || limit <= 0 ? null : Math.max(0, limit - used);
}

export function telegramShare(url: string, text: string, inside = false): string {
  return `${inside ? 'https://t.me/share/url' : 'tg://msg_url'}?url=${encodeURIComponent(url)}&text=${encodeURIComponent(text)}`;
}

export function shareText(brand: string): string {
  return t('Подключение к {brand}. Откройте ссылку на устройстве, которое нужно подключить.', { brand });
}

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function useDeviceLink(subscription: number, key: string | null): DeviceLinkState {
  const [url, setUrl] = useState<string | null>(null);
  const [until, setUntil] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const round = useRef(0);
  const path = `/api/client/subscriptions/${subscription}/device-link`;

  useEffect(() => {
    round.current += 1;
    const mine = round.current;
    setUrl(null);
    setUntil(null);
    setBusy(false);
    setError(null);
    setCopied(false);
    if (key) {
      api<{ until: string | null }>(path)
        .then((active) => {
          if (round.current === mine) {
            setUntil((known) => known ?? active.until);
          }
        })
        .catch(() => undefined);
    }
    return () => {
      round.current += 1;
    };
  }, [path, key]);

  const run = async (work: () => Promise<() => void>, fallback: string) => {
    const mine = round.current;
    setBusy(true);
    setError(null);
    try {
      const done = await work();
      if (round.current === mine) {
        done();
      }
    } catch (err) {
      if (round.current === mine) {
        setError(failText(err, fallback));
      }
    } finally {
      if (round.current === mine) {
        setBusy(false);
      }
    }
  };

  const create = () =>
    run(async () => {
      const link = await api<DeviceLink>(path, { method: 'POST', body: {} });
      return () => {
        setUrl(`${window.location.origin}${link.path}`);
        setUntil(link.expires_at);
      };
    }, t('Ссылка не создалась. Попробуйте ещё раз'));

  const drop = () =>
    run(async () => {
      await api(path, { method: 'DELETE' });
      return () => {
        setUrl(null);
        setUntil(null);
      };
    }, t('Ссылка не отключилась. Попробуйте ещё раз'));

  const copy = async () => {
    if (!url) {
      return;
    }
    try {
      await navigator.clipboard.writeText(url);
      setError(null);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch {
      setError(t('Браузер не дал скопировать: выделите ссылку вручную'));
    }
  };

  return { url, until, busy, error, copied, create, drop, copy };
}
