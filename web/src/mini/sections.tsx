import { useCallback, useEffect, useState } from 'react';
import { Link, useLocation } from 'react-router';
import { api } from '../lib/api';
import { openEntry, useCarryover } from '../lib/carryover';
import { extIcon, extPath, PROFILE_FROM, type ExtButton } from '../lib/extModules';
import { count, plural } from '../lib/format';
import { t } from '../lib/i18n';
import { Icon, type IconName } from '../lib/icons';
import { supportScreen, supportWay } from '../lib/support';
import type { Site } from '../lib/types';
import { renewPath } from '../cabinet/buyAsk';
import type { Referral } from '../cabinet/model';
import { listStamp } from '../cabinet/subs';
import { lastTrialName, loadTrial, NO_TRIAL, type TrialOffer } from '../cabinet/trial';
import { leadsTo as highlightsLeadTo } from '../highlights/model';
import { friendsPath, isSection, leadsTo, linkIcon, linkUrl, moduleOf, pick, say, SECTION_ICONS, sectionPath, shownTo, type Audience, type Item, type SectionKey } from './config';
import { actionText, rowText, tabText } from './labels';
import { useMini } from './MiniApp';
import { openExternal } from './telegram';

export type Extras = { referral: Referral | null; gifts: boolean; spins: number | null; trial: boolean; trialName?: string | null; preparing: boolean; carryover: boolean; refreshTrial: () => Promise<void> };

export type Target = { to?: string; url?: string };

export function tabLabel(key: SectionKey): string {
  return t(tabText(key));
}

export function rowLabel(key: SectionKey): string {
  return t(rowText(key));
}

export function actionLabel(key: SectionKey): string {
  return t(actionText(key));
}

export function trialText(extras: Extras): string | null {
  return extras.trialName ? t('Попробовать «{name}»', { name: extras.trialName }) : null;
}

export function supportTarget(site: Site): Target | null {
  return supportWay(site, sectionPath('support'));
}

export function supportEntry(site: Site): Target | null {
  return supportScreen(site) ? { to: sectionPath('support') } : supportTarget(site);
}

export function unreadText(unread: number): string {
  return count(unread, 'новый ответ', 'новых ответа', 'новых ответов');
}

export function useGifts(wanted: boolean): boolean {
  const { demo } = useMini();
  const [open, setOpen] = useState(false);
  const load = wanted && !demo;

  useEffect(() => {
    if (!load) {
      return;
    }
    let live = true;
    api('/api/client/m/gifts/offers')
      .then(() => live && setOpen(true))
      .catch(() => live && setOpen(false));
    return () => {
      live = false;
    };
  }, [load]);

  return wanted && (demo ? demo.gifts : open);
}

export function useExtras(wanted = true): Extras {
  const { demo, site, subs, view, config, reload } = useMini();
  const [referral, setReferral] = useState<Referral | null>(null);
  const gifts = useGifts(wanted);
  const [spins, setSpins] = useState<number | null>(null);
  const [offer, setOffer] = useState<TrialOffer>(NO_TRIAL);
  const load = wanted && !demo;
  const carryover = useCarryover(load && (leadsTo(config, 'carryover') || highlightsLeadTo(site.highlights, 'miniapp', 'carryover')));
  const noSub = !view;
  const trialOn = !!site.trial?.enabled;
  const each = trialOn && site.trial?.each === true;
  const stamp = each ? listStamp(subs) : '';

  useEffect(() => {
    if (!load) {
      return;
    }
    api<Referral>('/api/client/m/referral/me')
      .then(setReferral)
      .catch(() => setReferral(null));
    api<{ ready: boolean; spins: { total: number } }>('/api/client/m/roulette/state')
      .then((s) => setSpins(s.ready ? s.spins.total : null))
      .catch(() => setSpins(null));
  }, [load]);

  useEffect(() => {
    if (!load || !(noSub || stamp) || !trialOn) {
      setOffer(NO_TRIAL);
      return;
    }
    let live = true;
    loadTrial()
      .then((loaded) => live && setOffer(loaded))
      .catch(() => live && setOffer(NO_TRIAL));
    return () => {
      live = false;
    };
  }, [load, noSub, trialOn, stamp]);

  const refreshTrial = useCallback(async () => {
    await reload();
    await loadTrial()
      .then(setOffer)
      .catch(() => undefined);
  }, [reload]);

  return demo ?? { referral, gifts, spins, trial: offer.available, trialName: lastTrialName(offer, each), preparing: offer.preparing === true, carryover: openEntry(carryover.state), refreshTrial };
}

export function useTargets(extras: Extras): (key: SectionKey) => Target | null {
  const { me, site, view, config } = useMini();
  const blocked = me.client.status === 'blocked' || view?.status === 'blocked';
  return (key) => {
    switch (key) {
      case 'friends':
        return extras.referral ? { to: friendsPath(config) } : null;
      case 'roulette':
        return extras.spins !== null ? { to: sectionPath(key) } : null;
      case 'addons':
        return me.options !== false && view && view.status !== 'expired' && !blocked && !view.subscription.ended_at ? { to: sectionPath(key) } : null;
      case 'gifts':
        return extras.gifts ? { to: sectionPath(key) } : null;
      case 'promo':
        return me.promo_codes === true ? { to: sectionPath(key) } : null;
      case 'topup':
        return me.balance_enabled !== false ? { to: sectionPath(key) } : null;
      case 'trial':
        return extras.trial ? { to: sectionPath(key) } : null;
      case 'support':
        return supportEntry(site);
      case 'faq':
        return site.faq ? { to: sectionPath(key) } : null;
      case 'carryover':
        return extras.carryover ? { to: sectionPath(key) } : null;
      case 'renew':
        return view ? { to: renewPath(sectionPath(key), me, view) } : null;
      case 'devices':
        return view ? { to: sectionPath(key) } : null;
      default:
        return { to: sectionPath(key) };
    }
  };
}

export function useModules(): { find: (to: string | null | undefined) => ExtButton | null; open: (button: ExtButton) => Target } {
  const { modules } = useMini();
  const { pathname } = useLocation();
  const from = pathname.startsWith(sectionPath('profile')) ? PROFILE_FROM : '';
  return {
    find: (to) => {
      const module = moduleOf(to);
      return module ? (modules.find((button) => button.module === module) ?? null) : null;
    },
    open: (button) => ({ to: `${extPath('/app', button.module)}${from}` }),
  };
}

export type Own = { label: string; icon: IconName; target: Target; value?: string; pending?: boolean };

export function useOwn(extras: Extras): (item: Item, state: Audience) => Own | null {
  const { lang } = useMini();
  const { find } = useModules();
  const link = useLinkTarget(extras);
  return (item, state) => {
    const target = item.on !== false && shownTo(item.for, state) ? link(item.to) : null;
    const button = find(item.to);
    const label = say(item.label, lang) || button?.button;
    return target && label ? { label, icon: button && !item.icon ? extIcon(button.icon) : linkIcon(item), target, value: button?.value, pending: button?.pending } : null;
  };
}

export function useLinkTarget(extras: Extras): (to: string | null | undefined) => Target | null {
  const target = useTargets(extras);
  const { find, open } = useModules();
  return (to) => {
    if (isSection(to)) {
      return target(to);
    }
    const button = find(to);
    if (button) {
      return open(button);
    }
    const url = linkUrl(to);
    return url ? { url } : null;
  };
}

export function needsExtras(items: Array<{ to?: string | null }>): boolean {
  return items.some((item) => isSection(item.to));
}

export type RowView = { key: string; label: string; icon: IconName; value?: string; fresh?: boolean; cut?: boolean; pending?: boolean; target: Target; away: boolean };

export function useRows(extras: Extras, state: Audience): (items: Item[]) => RowView[] {
  const { me, lang, unread } = useMini();
  const target = useTargets(extras);
  const ownItem = useOwn(extras);
  return (items) =>
    items.flatMap((item, index): RowView[] => {
      if (item.on === false) {
        return [];
      }
      if (item.std) {
        const at = target(item.std);
        if (!at) {
          return [];
        }
        const fresh = item.std === 'support' && !!at.to && unread > 0;
        const value = fresh ? unreadText(unread) : rowValue(item.std, extras, me.payments_count ?? 0);
        return [{ key: item.std, label: pick(item.label, lang, (item.std === 'trial' && trialText(extras)) || rowLabel(item.std)), icon: SECTION_ICONS[item.std], value, fresh, target: at, away: false }];
      }
      const own = ownItem(item, state);
      return own ? [{ key: `own-${index}`, ...own, cut: true, away: !!own.target.url && !isSection(item.to) }] : [];
    });
}

function rowValue(key: SectionKey, extras: Extras, payments: number): string | undefined {
  if (key === 'friends' && extras.referral?.invited) {
    const n = extras.referral.invited;
    return `${n} ${plural(n, 'пришёл', 'пришли', 'пришли')}`;
  }
  if (key === 'roulette' && extras.spins) {
    return count(extras.spins, 'вращение', 'вращения', 'вращений');
  }
  return key === 'payments' && payments ? String(payments) : undefined;
}

export function Row({ row }: { row: RowView }) {
  const cls = row.pending ? 'mn-row press mn-wait' : row.cut && row.value ? 'mn-row press told' : 'mn-row press';
  const inner = (
    <>
      <Icon name={row.icon} size={21} />
      <span className="mn-row-name">{row.label}</span>
      {row.value ? <span className={row.fresh ? 'mn-row-val num fresh' : row.cut ? 'mn-row-val num cut' : 'mn-row-val num'}>{row.value}</span> : null}
      <Icon name={row.away ? 'external' : 'chevron-right'} size={16} />
    </>
  );
  return row.target.to ? (
    <Link to={row.target.to} className={cls}>
      {inner}
    </Link>
  ) : (
    <button type="button" className={cls} onClick={() => row.target.url && openExternal(row.target.url)}>
      {inner}
    </button>
  );
}
