import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { Card, useCabinet } from './CabinetApp';
import { bonusText, bonusTitle, claimLabel, useChannelBonus } from './channelOffer';

export function ChannelBonusBlock() {
  const { me, reload } = useCabinet();
  const card = useChannelBonus(me.channel_bonus, reload);
  if (!card) {
    return null;
  }
  const { offer } = card;
  return (
    <Card className="cb-remind" label={t('Канал')}>
      <div className="cb-row">
        <h2 className="cb-h2">{bonusTitle(offer)}</h2>
        <button type="button" className="cb-x hov" aria-label={t('Скрыть')} title={t('Скрыть')} onClick={card.hide}>
          <Icon name="close" size={18} />
        </button>
      </div>
      {card.done ? (
        <p className="cb-remind-bonus" role="status">
          {card.done}
        </p>
      ) : (
        <>
          <p className="cb-ink2">{bonusText(offer, card.subscribe)}</p>
          <div className="cb-chb-btns">
            {card.subscribe ? (
              <a className="cb-main" href={offer.url} target="_blank" rel="noreferrer" onClick={card.follow}>
                {t('Подписаться')}
              </a>
            ) : null}
            <button type="button" className={card.subscribe ? 'cb-second' : 'cb-main'} disabled={card.busy} onClick={card.claim}>
              {claimLabel(offer)}
            </button>
          </div>
          {card.problem ? (
            <p className="cb-error" role="alert">
              {card.problem}
            </p>
          ) : null}
        </>
      )}
    </Card>
  );
}
