import { useEffect, useRef, useState } from 'react';
import { api, ApiError } from '../lib/api';
import { t } from '../lib/i18n';
import { Card, useCabinet } from './CabinetApp';

type SavedMethod = { id: number; provider: 'yookassa' };

export function SavedPaymentMethods() {
  const { reload: reloadCabinet } = useCabinet();
  const [items, setItems] = useState<SavedMethod[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);
  const inFlight = useRef(false);
  async function unlink(method: SavedMethod) {
    if (inFlight.current || !window.confirm(t('Отвязать сохранённый способ оплаты YooKassa? Новые списания с него станут недоступны. Уже начатые платежи это не отменяет.'))) return;
    inFlight.current = true;
    setBusy(true);
    setError(null);
    try {
      await api(`/api/client/payment-methods/${method.id}`, { method: 'DELETE' });
      setItems((current) => current?.filter((item) => item.id !== method.id) ?? null);
      // Keep the cabinet's cached autorenew_card capability in sync; revocation
      // itself succeeded even if this independent account refresh fails.
      void reloadCabinet().catch(() => undefined);
    } catch (err) {
      if (err instanceof ApiError && err.status === 404) {
        // Another tab may have revoked/replaced it. Reload; never target a replacement.
        setReload((value) => value + 1);
      } else {
        setError(t('Не удалось отвязать способ оплаты. Попробуйте ещё раз.'));
      }
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  }
  useEffect(() => {
    let mounted = true;
    setError(null);
    setItems(null);
    void api<{ items: SavedMethod[] }>('/api/client/payment-methods').then((page) => {
      if (mounted) setItems(page.items);
    }).catch(() => {
      if (mounted) setError(t('Не удалось загрузить способы оплаты.'));
    });
    return () => { mounted = false; };
  }, [reload]);
  return (
    <Card label={t('Сохранённый способ оплаты')}>
      <h2 className="cb-h2">{t('Сохранённый способ оплаты')}</h2>
      {error ? <p role="alert" className="cb-error">{error}</p> : null}
      {error && items === null ? <button type="button" className="cb-second" onClick={() => setReload((value) => value + 1)}>{t('Повторить')}</button> : null}
      {items === null && !error ? <p role="status" className="cb-muted">{t('Загружаем способы оплаты…')}</p> : null}
      {items?.length === 0 ? <p role="status" className="cb-muted">{t('Сохранённых способов оплаты нет.')}</p> : null}
      {items?.map((method) => (
        <div key={method.id} className="cb-btns">
          <span>YooKassa</span>
          <button type="button" className="cb-second" disabled={busy} onClick={() => void unlink(method)}>{busy ? t('Отвязываем…') : t('Отвязать')}</button>
        </div>
      ))}
    </Card>
  );
}
