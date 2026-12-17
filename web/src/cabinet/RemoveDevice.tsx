import { useState } from 'react';
import { ApiError } from '../lib/api';
import { t } from '../lib/i18n';
import { devicesText, removeDevice, type DevicesRemoval } from './extras';

type Props = {
  subscriptionId: number;
  removal: DevicesRemoval;
  onRemoved: () => Promise<void>;
  mini?: boolean;
  phone?: boolean;
};

export function RemoveDevice({ subscriptionId, removal, onRemoved, mini = false, phone = false }: Props) {
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const remove = async () => {
    setBusy(true);
    setError(null);
    try {
      await removeDevice(subscriptionId, removal.extra_now);
      await onRemoved();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : t('Устройство не убралось. Попробуйте ещё раз'));
      if (err instanceof ApiError && err.code === 'options.devices_changed') {
        await onRemoved();
      }
    } finally {
      setBusy(false);
    }
  };

  if (!asking) {
    const open = (
      <button type="button" className={mini ? 'mn-text press' : 'cb-text'} onClick={() => setAsking(true)}>
        {t('Убрать докупленное устройство')}
      </button>
    );
    return mini ? open : <div className="cb-remove">{open}</div>;
  }

  const ok = busy ? t('Убираем…') : t('Убрать без возврата денег');
  return (
    <div className={mini ? 'mn-ask' : 'cb-ask cb-remove'}>
      <p>
        <strong>{t('Убрать одно докупленное устройство?')}</strong>{' '}
        {t('Лимит сразу станет {count}. Деньги за оставшиеся дни не возвращаются. Следующее продление посчитаем без этого устройства, а чтобы вернуть его, понадобится новая оплата.', { count: devicesText(removal.limit_after) })}
      </p>
      {error ? (
        <p className={mini ? 'mn-error' : 'cb-error'} role="alert">
          {error}
        </p>
      ) : null}
      <span className={mini ? 'mn-ask-col' : phone ? 'cb-ask-btns col' : 'cb-ask-btns'}>
        <button type="button" className={mini ? 'mn-ask-ok press' : 'cb-main sm'} onClick={() => void remove()} disabled={busy}>
          {ok}
        </button>
        <button
          type="button"
          className={mini ? 'mn-ask-cancel press' : 'cb-cancel'}
          onClick={() => {
            setAsking(false);
            setError(null);
          }}
          disabled={busy}
        >
          {t('Оставить')}
        </button>
      </span>
    </div>
  );
}
