import { useCabinet, useTabs } from '../cabinet/CabinetApp';
import type { SubscriptionView } from '../cabinet/model';
import { openEntry, useCarryover } from '../lib/carryover';
import { supportWay } from '../lib/support';
import { Highlights } from './Highlights';
import { cabinetTarget, highlightsIn, inTheme, leadsTo, type Highlight } from './model';

type Props = { view: SubscriptionView | null | undefined; trial: boolean };

export function CabinetHighlights(props: Props) {
  const { site, theme } = useCabinet();
  const list = inTheme(highlightsIn(site.highlights, 'cabinet'), theme);
  return list.length ? <Shown list={list} {...props} /> : null;
}

function Shown({ list, view, trial }: Props & { list: Highlight[] }) {
  const { me, site } = useCabinet();
  const tabs = useTabs().map((tab) => tab.key);
  const carryover = useCarryover(leadsTo(site.highlights, 'cabinet', 'carryover'));
  const blocked = me.client.status === 'blocked' || view?.status === 'blocked';
  const open = {
    topup: me.balance_enabled !== false,
    addons: me.options !== false && !!view && view.status !== 'expired' && !blocked && !view.subscription.ended_at,
    promo: me.promo_codes === true,
    connect: !!view,
    trial,
    friends: tabs.includes('friends'),
    gifts: tabs.includes('gifts'),
    roulette: tabs.includes('roulette'),
    faq: site.faq === true,
    carryover: openEntry(carryover.state),
    support: supportWay(site, '/cabinet/help'),
  };
  return <Highlights list={list} target={(to) => cabinetTarget(to, open)} />;
}
