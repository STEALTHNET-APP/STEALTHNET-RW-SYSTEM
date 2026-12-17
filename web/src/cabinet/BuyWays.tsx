import { Link, useLocation } from 'react-router';
import { t } from '../lib/i18n';
import { Icon, type IconName } from '../lib/icons';
import { askedState, renewable, waySearch, type BuyWay } from './buyAsk';
import { useCabinet } from './CabinetApp';
import type { SubscriptionView, Tone } from './model';
import { remember, subLabel, subState } from './subs';
import { CABINET_SUB_KEY } from './SubSwitch';
import { useWayBack } from './useWayBack';

type WayProps = { to: BuyWay; title: string; icon?: IconName; note?: { text: string; tone: Tone }; onTake?: () => void };

function Way({ to, title, icon, note, onTake }: WayProps) {
  const { pathname, search, state } = useLocation();
  return (
    <Link to={{ pathname, search: waySearch(search, to) }} state={askedState(state)} className="cb-way" onClick={onTake}>
      {icon ? <Icon name={icon} size={24} className="cb-way-icon" /> : null}
      <span className="cb-way-text">
        <strong>{title}</strong>
        {note ? <span className={`cb-target-note ${note.tone}`}>{note.text}</span> : null}
      </span>
      <Icon name="chevron-right" size={20} className="cb-way-go" />
    </Link>
  );
}

export function WayBack({ several }: { several: boolean }) {
  const back = useWayBack(several);
  return (
    <button type="button" className="cb-way-back" onClick={back}>
      <Icon name="chevron-left" size={18} />
      {t('Назад')}
    </button>
  );
}

export function BuyAsk({ list }: { list: SubscriptionView[] }) {
  const own = renewable(list);
  const only = own.length === 1 ? own[0] : undefined;
  return (
    <div className="cb-pay">
      <header className="cb-pay-head">
        <h1 className="cb-title">{t('Оплата подписки')}</h1>
      </header>
      <div className="cb-ways">
        <Way to="renew" icon="refresh" title={t('Продлить подписку')} onTake={() => only && remember(CABINET_SUB_KEY, only.subscription.id)} />
        <Way to="new" icon="plus" title={t('Оформить новую подписку')} />
      </div>
    </div>
  );
}

export function BuyWhich({ list }: { list: SubscriptionView[] }) {
  const { me, site } = useCabinet();
  const blocked = me.client.status === 'blocked';
  return (
    <div className="cb-pay">
      <header className="cb-pay-head">
        <WayBack several={false} />
        <h1 className="cb-title">{t('Какую подписку продлить?')}</h1>
      </header>
      <div className="cb-ways">
        {renewable(list).map((v) => (
          <Way key={v.subscription.id} to={v.subscription.id} title={subLabel(v, list, site)} note={subState(v, blocked, site)} />
        ))}
      </div>
    </div>
  );
}
