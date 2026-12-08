import { bonusText, bonusTitle, claimLabel, pageReturn, useChannelBonus } from '../cabinet/channelOffer';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { useMini } from './MiniApp';
import { openExternal, webApp } from './telegram';

function miniReturn(leave: () => void, back: () => void): () => void {
  const app = webApp();
  const stop = pageReturn(leave, back);
  app?.onEvent?.('deactivated', leave);
  app?.onEvent?.('activated', back);
  return () => {
    stop();
    app?.offEvent?.('deactivated', leave);
    app?.offEvent?.('activated', back);
  };
}

export function MiniChannelBonus() {
  const { me, reload } = useMini();
  const card = useChannelBonus(me.channel_bonus, reload, miniReturn);
  if (!card) {
    return null;
  }
  const { offer } = card;
  const subscribe = () => {
    card.follow();
    openExternal(offer.url);
  };
  return (
    <section className="mn-card mn-pad mn-remind" aria-label={t('Канал')}>
      <div className="mn-remind-head">
        <strong className="mn-remind-title">{bonusTitle(offer)}</strong>
        <button type="button" className="mn-x press" aria-label={t('Скрыть')} onClick={card.hide}>
          <Icon name="close" size={18} />
        </button>
      </div>
      {card.done ? (
        <p className="mn-remind-bonus" role="status">
          {card.done}
        </p>
      ) : (
        <>
          <p className="mn-ink2">{bonusText(offer, card.subscribe)}</p>
          {card.subscribe ? (
            <div className="mn-chb-btns">
              <button type="button" className="mn-main sm press" onClick={subscribe}>
                <Icon name="send" size={18} />
                {t('Подписаться')}
              </button>
              <button type="button" className="mn-chb-claim press" disabled={card.busy} onClick={card.claim}>
                {claimLabel(offer)}
              </button>
            </div>
          ) : (
            <div className="mn-chb-btns one">
              <button type="button" className="mn-main sm press" disabled={card.busy} onClick={card.claim}>
                {claimLabel(offer)}
              </button>
            </div>
          )}
          {card.problem ? (
            <p className="mn-error" role="alert">
              {card.problem}
            </p>
          ) : null}
        </>
      )}
    </section>
  );
}
