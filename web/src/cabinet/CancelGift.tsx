import { useState } from 'react';
import { api, ApiError } from '../lib/api';
import { moneyExact, type Money } from '../lib/format';
import { t } from '../lib/i18n';
import { failText, GIFTS, type GiftCanceled, type MyGift } from './gifting';

type Props = {
  gift: MyGift;
  refund: Money;
  onCanceled: (gift: MyGift, text: string) => void;
  onRefused: (text: string) => void;
  mini?: boolean;
};

export function CancelGift({ gift, refund, onCanceled, onRefused, mini = false }: Props) {
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const cancel = async () => {
    setBusy(true);
    setError(null);
    try {
      const done = await api<GiftCanceled>(`${GIFTS}/cancel`, { method: 'POST', body: { code: gift.code, amount: refund } });
      onCanceled(gift, t('Подарок отменён. На баланс вернулось {amount}.', { amount: moneyExact(done.amount ?? refund) }));
    } catch (err) {
      const text = failText(err, t('Подарок не отменился. Попробуйте ещё раз'));
      if (err instanceof ApiError && err.code.startsWith('gifts.')) {
        setAsking(false);
        onRefused(text);
      } else {
        setError(text);
      }
    } finally {
      setBusy(false);
    }
  };

  if (!asking) {
    return (
      <button type="button" className={mini ? 'mn-text press' : 'cb-text'} onClick={() => setAsking(true)} aria-label={t('Отменить подарок {code}', { code: gift.code })}>
        {t('Отменить подарок')}
      </button>
    );
  }

  return (
    <div className={mini ? 'mn-ask' : 'cb-ask'}>
      <p>
        <strong>{t('Отменить этот подарок?')}</strong> {t('Код перестанет работать, на ваш баланс вернётся {amount}.', { amount: moneyExact(refund) })}
      </p>
      {error ? (
        <p className={mini ? 'mn-error' : 'cb-error'} role="alert">
          {error}
        </p>
      ) : null}
      <span className={mini ? 'mn-ask-col' : 'cb-ask-btns'}>
        <button type="button" className={mini ? 'mn-ask-ok press' : 'cb-main sm'} onClick={() => void cancel()} disabled={busy}>
          {busy ? t('Отменяем…') : t('Отменить и вернуть {amount}', { amount: moneyExact(refund) })}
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
          {t('Оставить подарок')}
        </button>
      </span>
    </div>
  );
}
