import { Fragment, useEffect, useReducer, useState } from 'react';
import { api, ApiError } from '../lib/api';
import { t } from '../lib/i18n';
import { Card, useCabinet } from './CabinetApp';
import { failText } from './gifting';
import { cardsStep, NO_CARDS, type SavedCard } from './savedCards';

export function SavedPaymentMethods() {
  const { phone, reload } = useCabinet();
  const [state, dispatch] = useReducer(cardsStep, NO_CARDS);
  const [round, setRound] = useState(0);

  useEffect(() => {
    let alive = true;
    api<{ items: SavedCard[] }>('/api/client/payment-methods').then(
      (page) => {
        if (alive) {
          dispatch({ kind: 'loaded', items: page.items });
        }
      },
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, [round]);

  const unlink = async (card: SavedCard) => {
    dispatch({ kind: 'start' });
    try {
      await api(`/api/client/payment-methods/${card.id}`, { method: 'DELETE' });
      dispatch({ kind: 'unlinked', id: card.id });
      void reload();
    } catch (err) {
      if (err instanceof ApiError && err.status === 404) {
        dispatch({ kind: 'gone' });
        setRound((n) => n + 1);
        void reload();
      } else {
        dispatch({ kind: 'failed', error: failText(err, t('Не получилось отвязать способ оплаты')) });
      }
    }
  };

  if (state.items.length === 0 && !state.done) {
    return null;
  }

  return (
    <Card label={t('Сохранённый способ оплаты')}>
      <h2 className="cb-h2">{t('Сохранённый способ оплаты')}</h2>
      {state.items.map((card) => (
        <Fragment key={card.id}>
          <div className="cb-device">
            <span className="cb-device-text">
              <strong>{card.title}</strong>
              <span className="cb-small cb-muted">{t('Нужен для автопродления подписки')}</span>
            </span>
            <button
              type="button"
              className={phone ? 'cb-text' : 'cb-second sm'}
              aria-expanded={state.ask === card.id}
              onClick={() => dispatch({ kind: 'ask', id: state.ask === card.id ? null : card.id })}
              disabled={state.busy}
            >
              {t('Отвязать')}
            </button>
          </div>
          {state.ask === card.id ? (
            <div className="cb-ask">
              <p>
                <strong>{t('Отвязать способ оплаты?')}</strong> {t('Автопродление больше не сможет списывать с него деньги. Платёж, который уже начат, это не отменит.')}
              </p>
              <span className={phone ? 'cb-ask-btns col' : 'cb-ask-btns'}>
                <button type="button" className="cb-main sm" onClick={() => void unlink(card)} disabled={state.busy}>
                  {state.busy ? t('Отвязываем…') : t('Отвязать')}
                </button>
                <button type="button" className="cb-cancel" onClick={() => dispatch({ kind: 'ask', id: null })} disabled={state.busy}>
                  {t('Оставить')}
                </button>
              </span>
            </div>
          ) : null}
        </Fragment>
      ))}
      {state.done && state.items.length === 0 ? <p className="cb-note">{t('Способ оплаты отвязан.')}</p> : null}
      {state.error ? (
        <p className="cb-error" role="alert">
          {state.error}
        </p>
      ) : null}
    </Card>
  );
}
