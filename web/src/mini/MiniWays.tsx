import { Link, useLocation } from 'react-router';
import { askedState, renewable, waySearch, type BuyWay } from '../cabinet/buyAsk';
import type { Tone } from '../cabinet/model';
import { subLabel, subState } from '../cabinet/subs';
import { useWayBack } from '../cabinet/useWayBack';
import { t } from '../lib/i18n';
import { Icon, type IconName } from '../lib/icons';
import { BackHead, useMini } from './MiniApp';

type WayProps = { to: BuyWay; title: string; icon?: IconName; note?: { text: string; tone: Tone }; onTake?: () => void };

function Way({ to, title, icon, note, onTake }: WayProps) {
  const { pathname, search, state } = useLocation();
  return (
    <Link to={{ pathname, search: waySearch(search, to) }} state={askedState(state)} className="mn-way press" onClick={onTake}>
      {icon ? <Icon name={icon} size={24} className="mn-way-icon" /> : null}
      <span className="mn-way-text">
        <strong>{title}</strong>
        {note ? <span className={`mn-term-sub ${note.tone}`}>{note.text}</span> : null}
      </span>
      <Icon name="chevron-right" size={20} className="mn-way-go" />
    </Link>
  );
}

export function MiniAsk() {
  const { subs, choose } = useMini();
  const own = renewable(subs);
  const only = own.length === 1 ? own[0] : undefined;
  return (
    <main className="mn-page plans">
      <BackHead title={t('Тарифы')} />
      <div className="mn-ways">
        <Way to="renew" icon="refresh" title={t('Продлить подписку')} onTake={() => only && choose(only.subscription.id)} />
        <Way to="new" icon="plus" title={t('Оформить новую подписку')} />
      </div>
    </main>
  );
}

export function MiniWhich() {
  const { me, site, subs, choose } = useMini();
  const back = useWayBack(false);
  const blocked = me.client.status === 'blocked';
  return (
    <main className="mn-page plans">
      <BackHead title={t('Тарифы')} onBack={back} />
      <h2 className="mn-ways-title">{t('Какую подписку продлить?')}</h2>
      <div className="mn-ways">
        {renewable(subs).map((v) => (
          <Way key={v.subscription.id} to={v.subscription.id} title={subLabel(v, subs, site)} note={subState(v, blocked, site)} onTake={() => choose(v.subscription.id)} />
        ))}
      </div>
    </main>
  );
}
