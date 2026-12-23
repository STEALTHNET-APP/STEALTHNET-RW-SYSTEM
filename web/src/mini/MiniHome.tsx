import { Fragment, useEffect, useState, type ReactNode } from 'react';
import { Link, useLocation, useNavigate } from 'react-router';
import { BrandMark } from '../lib/brand';
import { dateLong, plural } from '../lib/format';
import { t } from '../lib/i18n';
import { Icon, type IconName } from '../lib/icons';
import { MiniHighlights } from '../highlights/MiniHighlights';
import { payAccepted } from '../lib/payWatch';
import { clientMoney } from '../cabinet/clientMoney';
import { renewPath } from '../cabinet/buyAsk';
import { ownName, pendingTrial, remember, subName, subUntil } from '../cabinet/subs';
import { ArchiveLine } from '../ownsub/ArchiveLine';
import { managed, nextAfter, type Changed } from '../ownsub/ownSub';
import { OwnSubMenu } from '../ownsub/OwnSubMenu';
import { graceOf } from '../cabinet/grace';
import { photoUrl, planName, quotaMeter, resetWhen, trafficMeter } from '../cabinet/model';
import {
  audienceOf,
  homeOn,
  imageOf,
  imageUrl,
  isSection,
  linkIcon,
  pick,
  say,
  SECTION_ICONS,
  shownTo,
  withName,
  type ActionsBlock,
  type Banner,
  type BannersBlock,
  type GreetingBlock,
  type HomeBlock,
  type SectionsBlock,
  type SubscriptionBlock,
} from './config';
import { homeNoteOf } from './homeNote';
import { EMPTY_TEXTS } from './labels';
import { MINI_SUB_KEY, MiniSubSwitch, ThemeCirc, useMini } from './MiniApp';
import { useExtRows } from './MiniExtModule';
import { actionLabel, Row, rowLabel, supportTarget, trialText, useExtras, useLinkTarget, useRows, useTargets, type Extras, type Target } from './sections';
import { openExternal } from './telegram';
import { MiniAutorenew } from './MiniAutorenew';
import { MiniChannelBonus } from './MiniChannelBonus';
import { MiniEmailReminder } from './MiniEmailReminder';
import { MiniInvitation, MiniWelcomeBonus } from './MiniWelcomeBonus';
import { useClientPhoto } from './useClientPhoto';

const R = 90;
const LEN = 2 * Math.PI * R;

type Btn = { label: string; icon: IconName; target: Target | null };

function Act({ button, className, size, part }: { button: Btn; className: string; size: number; part?: string }) {
  const { target } = button;
  const inner = (
    <>
      <Icon name={button.icon} size={size} />
      {button.label}
    </>
  );
  return target?.to ? (
    <Link to={target.to} className={className} data-part={part}>
      {inner}
    </Link>
  ) : (
    <button type="button" className={className} data-part={part} onClick={target?.url ? () => openExternal(target.url ?? '') : undefined}>
      {inner}
    </button>
  );
}

function useStatus() {
  const { me, view } = useMini();
  return {
    blocked: me.client.status === 'blocked' || view?.status === 'blocked',
    expired: view?.status === 'expired',
  };
}

function useConnect(): Btn {
  const { site, view } = useMini();
  const mode = site.connect?.mode ?? 'ours';
  const url = view?.subscription_url ?? null;
  return mode === 'remnawave' && url ? { label: t('Открыть страницу подключения'), icon: 'external', target: { url } } : { label: t('Подключить'), icon: 'zap', target: { to: '/app/connect' } };
}

function ProfileAvatar() {
  const { me } = useMini();
  const photo = useClientPhoto(photoUrl(me));
  const [broken, setBroken] = useState<string | null>(null);
  return (
    <Link to="/app/profile" className="mn-profile-avatar press" aria-label={t('Профиль')}>
      <Icon name="user" size={20} />
      {photo && photo !== broken ? <img src={photo} alt="" decoding="async" draggable={false} onError={() => setBroken(photo)} /> : null}
    </Link>
  );
}

function Header() {
  const { me, site, config } = useMini();
  const money = clientMoney(site);
  return (
    <header className={config.header.avatar ? 'mn-head with-avatar' : 'mn-head'} data-part="header">
      <BrandMark name={site.brand_name} logo={site.logo_url} className="mn-logo" />
      <h1 className="mn-brand">{site.brand_name.toUpperCase()}</h1>
      {config.header.balance && (me.balance_enabled !== false || me.balance.minor > 0) ? (
        <Link
          to={me.balance_enabled !== false ? '/app/topup' : '/app/plans'}
          className="mn-balance press"
          aria-label={me.balance_enabled !== false ? t('Баланс {amount}, пополнить', { amount: money(me.balance) }) : t('Остаток на балансе {amount}', { amount: money(me.balance) })}
        >
          <span>{money(me.balance)}</span>
        </Link>
      ) : null}
      <ThemeCirc />
      {config.header.avatar ? <ProfileAvatar /> : null}
    </header>
  );
}

function BannerCard({ banner, target }: { banner: Banner; target: Target | null }) {
  const { lang } = useMini();
  const image = imageOf(banner, lang);
  const src = imageUrl(image);
  const title = say(banner.title, lang);
  const text = say(banner.text, lang);
  const inner = (
    <>
      {src ? <img className="mn-banner-img" src={src} width={image?.width} height={image?.height} alt={title || text ? '' : isSection(banner.to) ? rowLabel(banner.to) : t('Баннер')} draggable={false} /> : null}
      {title || text ? (
        <span className="mn-banner-row">
          <span className="mn-banner-text">
            {title ? <strong>{title}</strong> : null}
            {text ? <span>{text}</span> : null}
          </span>
          {target ? <Icon name={target.url ? 'external' : 'chevron-right'} size={16} /> : null}
        </span>
      ) : null}
    </>
  );
  const cls = src ? 'mn-banner' : 'mn-banner plain';
  if (target?.to) {
    return (
      <Link to={target.to} className={`${cls} press`}>
        {inner}
      </Link>
    );
  }
  if (target?.url) {
    return (
      <button type="button" className={`${cls} press`} onClick={() => openExternal(target.url ?? '')}>
        {inner}
      </button>
    );
  }
  return <div className={cls}>{inner}</div>;
}

function Banners({ block, extras }: { block: BannersBlock; extras: Extras }) {
  const { subs, lang } = useMini();
  const link = useLinkTarget(extras);
  const state = audienceOf(subs);
  const shown = (block.items ?? []).flatMap((banner, index) => {
    if (banner.on === false || !shownTo(banner.for, state) || (!imageOf(banner, lang) && !say(banner.title, lang))) {
      return [];
    }
    const target = banner.to ? link(banner.to) : null;
    return banner.to && !target ? [] : [{ banner, target, index }];
  });
  if (shown.length === 0) {
    return null;
  }
  const [only] = shown;
  if (shown.length === 1 && only) {
    return (
      <div className="mn-banner-one" data-part="banners">
        <BannerCard banner={only.banner} target={only.target} />
      </div>
    );
  }
  return (
    <div role="group" aria-label={t('Новости')} className="mn-banners" data-part="banners">
      {shown.map(({ banner, target, index }) => (
        <BannerCard key={index} banner={banner} target={target} />
      ))}
    </div>
  );
}

function Greeting({ block }: { block: GreetingBlock }) {
  const { subs, lang, name } = useMini();
  if (!shownTo(block.for, audienceOf(subs))) {
    return null;
  }
  const title = withName(say(block.title, lang), name);
  const text = withName(say(block.text, lang), name);
  if (!title && !text) {
    return null;
  }
  return (
    <section className="mn-greet" data-part="greeting">
      {title ? <h2>{title}</h2> : null}
      {text ? <p>{text}</p> : null}
    </section>
  );
}

function Ring({ left, share, size }: { left: number; share: number; size: 'big' | 'small' }) {
  return (
    <>
      <svg viewBox="0 0 208 208" width={size === 'big' ? 208 : 76} height={size === 'big' ? 208 : 76} aria-hidden="true">
        <circle cx="104" cy="104" r={R} fill="none" stroke="var(--track)" strokeWidth={size === 'big' ? 12 : 18} />
        {share > 0 ? (
          <circle
            cx="104"
            cy="104"
            r={R}
            fill="none"
            stroke="var(--accent)"
            strokeWidth={size === 'big' ? 12 : 18}
            strokeLinecap="round"
            strokeDasharray={LEN}
            strokeDashoffset={LEN * (1 - share)}
            transform="rotate(-90 104 104)"
          />
        ) : null}
      </svg>
      <span className="mn-ring-in">
        <strong>{left}</strong>
        <span>{size === 'big' ? plural(left, 'день остался', 'дня осталось', 'дней осталось') : plural(left, 'день', 'дня', 'дней')}</span>
      </span>
    </>
  );
}

function Subscription({ block, extras, note }: { block: SubscriptionBlock; extras: Extras; note: string | null }) {
  const { me, site, subs, view, devices, lang, payments, choose, reload } = useMini();
  const navigate = useNavigate();
  const { blocked, expired } = useStatus();
  const connect = useConnect();
  const limited = view?.status === 'limited';
  const paid = !blocked && payments.some(payAccepted);
  const left = view?.progress?.days_left ?? 0;
  const total = view?.progress?.days_total ?? 0;
  const share = !view || expired || !total ? 0 : Math.min(1, left / total);
  const expire = view?.subscription.mirror.expire_at ?? null;
  const name = view ? planName(view) : t('Подписка');
  const unissued = !view || view.status === 'no_subscription';
  const preparing = !blocked && (pendingTrial(view) || (unissued && paid) || ((!view || expired) && extras.preparing));
  const meter = view && !expired && !blocked && !preparing ? trafficMeter(view) : null;
  const quotas = view && !expired && !blocked && !preparing ? (view.quotas ?? []).map(quotaMeter) : [];
  const tight = !!meter && (meter.exhausted || meter.share >= 0.9);
  const reset = view?.tariff?.traffic.reset ?? 'no_reset';
  const compact = block.look === 'compact';
  const shownLeft = view && !expired ? left : 0;
  const grace = graceOf(view);

  const [refreshing, setRefreshing] = useState(false);
  const refresh = async () => {
    setRefreshing(true);
    try {
      await extras.refreshTrial();
    } finally {
      setRefreshing(false);
    }
  };

  const line2 = paid
    ? { text: t('Оплата принята. Подписка обновится в ближайшее время, второй раз платить не нужно.'), tone: 'ink2' }
    : note
    ? { text: note, tone: 'ink2' }
    : preparing
    ? { text: t('Пробный период оформляется, обычно это занимает меньше минуты.'), tone: 'muted' }
    : !view
      ? { text: pick(block.empty?.line, lang, t(EMPTY_TEXTS.line)), tone: 'muted' }
    : blocked
      ? { text: t('Подписка заблокирована'), tone: 'bad' }
      : limited
        ? { text: reset !== 'no_reset' ? t('Трафик закончился, {when}', { when: resetWhen(reset, view.subscription).tail }) : t('Трафик закончился'), tone: 'warn' }
        : expired
          ? { text: t('Истекла'), tone: 'muted' }
          : grace
            ? { text: grace.limited ? t('Отсрочка: работают только Telegram и оплата') : t('Отсрочка: продлите, чтобы VPN не отключился'), tone: 'warn' }
            : {
                text: (view.subscription.autorenew.enabled && !view.tariff_blocked) || view.renewal?.status === 'active' ? t('Активна, автопродление включено') : t('Активна'),
                tone: 'ink2',
              };

  const main: Btn = !view
    ? { label: pick(block.empty?.button, lang, t(EMPTY_TEXTS.button)), icon: 'tag', target: { to: '/app/plans' } }
    : blocked
      ? { label: t('Написать в поддержку'), icon: 'chat', target: supportTarget(site) }
      : expired
        ? { label: t('Продлить'), icon: 'refresh', target: { to: renewPath('/app/plans', me, view) } }
        : connect;

  const title = preparing
    ? t('Подписка готовится')
    : view
    ? expire
      ? expired
        ? t('{name} · закончилась {date}', { name, date: subUntil(expire, site) })
        : t('{name} · до {date}', { name, date: subUntil(expire, site) })
      : `${name} · `
    : pick(block.empty?.title, lang, t(EMPTY_TEXTS.title));
  const ringLabel = expired && expire ? t('Подписка закончилась {date}', { date: dateLong(expire, false) }) : t('Осталось {left} из {total}', { left, total });
  const own = view && !preparing && ownName(view) ? subName(view, subs, site) : null;
  const ownChanged = async (kind: Changed, id: number) => {
    const next = nextAfter(kind, subs, id, view?.subscription.id ?? null);
    if (next !== null) {
      remember(MINI_SUB_KEY, next);
    }
    await reload();
  };
  const menu =
    view && !preparing && managed(view, me.client.status === 'blocked') ? (
      <OwnSubMenu key={view.subscription.id} view={view} list={subs} site={site} devices={devices?.length ?? view.subscription.mirror.devices_count ?? 0} sheet onChanged={ownChanged} />
    ) : null;
  const lines = (
    <span className="mn-lines">
      <strong>{own ?? title}</strong>
      {own ? <span className="mn-tone os-tone">{title}</span> : null}
      {line2.text ? <span className={`mn-tone ${line2.tone}`}>{line2.text}</span> : null}
    </span>
  );

  return (
    <>
      <MiniSubSwitch part="subscription" />
      <ArchiveLine
        list={subs}
        site={site}
        sheet
        blocked={me.client.status === 'blocked'}
        onRenew={(id) => {
          choose(id);
          navigate(renewPath('/app/plans', me, subs.find((v) => v.subscription.id === id)));
        }}
        onChanged={ownChanged}
      />
      {compact ? (
        <section aria-label={t('Подписка')} className="mn-sub compact" data-part="subscription">
          {view ? (
            <div className="mn-ring small" role="img" aria-label={ringLabel}>
              <Ring left={shownLeft} share={share} size="small" />
            </div>
          ) : null}
          {lines}
          {menu}
        </section>
      ) : (
        <section aria-label={t('Подписка')} className="mn-sub" data-part="subscription">
          <div className="mn-ring" role="img" aria-label={ringLabel}>
            <Ring left={shownLeft} share={share} size="big" />
          </div>
          {lines}
          {menu}
        </section>
      )}

      {meter ? (
        <section aria-label={t('Трафик')} className="mn-traffic" data-part="subscription">
          <span className="mn-traffic-top">
            <span className="mn-traffic-name">{t('Трафик')}</span>
            <strong className={tight ? 'warn' : undefined}>{meter.exhausted ? t('закончился') : t('осталось {amount}', { amount: meter.left })}</strong>
          </span>
          <span
            className={tight ? 'mn-traffic-bar warn' : 'mn-traffic-bar'}
            role="progressbar"
            aria-label={t('Израсходовано трафика')}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.round(meter.share * 100)}
            aria-valuetext={t('{n} из {limit}', { n: meter.used, limit: meter.limit })}
          >
            <span style={{ width: `${meter.share > 0 ? Math.max(meter.share * 100, 2) : 0}%` }} />
          </span>
          <span className="mn-traffic-sub">
            {t('{n} из {limit}', { n: meter.used, limit: meter.limit })} · {meter.tail}
          </span>
          {tight && me.options !== false && view?.tariff?.sells_traffic ? (
            <Link to="/app/addons?kind=traffic" className="mn-link press">
              {t('Докупить трафик')}
            </Link>
          ) : null}
        </section>
      ) : null}

      {quotas.map((quota) => (
        <section key={quota.id} aria-label={quota.title} className="mn-traffic" data-part="subscription">
          <span className="mn-traffic-top">
            <span className="mn-traffic-name">{quota.title}</span>
            <strong className={quota.out || quota.share >= 0.9 ? 'warn' : undefined}>{quota.out ? t('израсходовано') : t('осталось {amount}', { amount: quota.left })}</strong>
          </span>
          <span
            className={quota.out || quota.share >= 0.9 ? 'mn-traffic-bar warn' : 'mn-traffic-bar'}
            role="progressbar"
            aria-label={t('Израсходовано трафика')}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.round(quota.share * 100)}
            aria-valuetext={t('{n} из {limit}', { n: quota.used, limit: quota.limit })}
          >
            <span style={{ width: `${quota.share > 0 ? Math.max(quota.share * 100, 2) : 0}%` }} />
          </span>
          <span className="mn-traffic-sub">
            {t('{n} из {limit}', { n: quota.used, limit: quota.limit })} · {quota.tail}
          </span>
          {quota.checked ? <span className="mn-traffic-sub">{quota.checked}</span> : null}
          {(quota.out || quota.share >= 0.9) && me.options !== false && quota.sell && view?.tariff?.sells_traffic ? (
            <Link to="/app/addons?kind=traffic" className="mn-link press">
              {t('Докупить трафик')}
            </Link>
          ) : null}
        </section>
      ))}

      {view && (!blocked || block.autorenew) ? <MiniAutorenew key={view.subscription.id} view={view} full={block.autorenew === true} /> : null}

      {preparing || (paid && expired) ? (
        <button type="button" className="mn-main press" data-part="subscription" onClick={() => void refresh()} disabled={refreshing}>
          <Icon name="refresh" size={20} />
          {refreshing ? t('Обновляем…') : t('Обновить')}
        </button>
      ) : (
        <Act button={main} className="mn-main press" size={20} part="subscription" />
      )}
      {!preparing && !blocked && extras.trial && (!view || site.trial?.each) ? (
        <Link to="/app/trial" className="mn-pairbtn mn-trialbtn press" data-part="subscription">
          <Icon name="gift" size={18} />
          {trialText(extras) ?? t('Попробовать бесплатно')}
        </Link>
      ) : null}
    </>
  );
}

function Actions({ block, extras }: { block: ActionsBlock; extras: Extras }) {
  const { view, devices, subs, lang } = useMini();
  const { expired } = useStatus();
  const connect = useConnect();
  const target = useTargets(extras);
  const link = useLinkTarget(extras);
  const state = audienceOf(subs);
  const limit = view?.subscription.mirror.hwid_limit ?? view?.tariff?.devices.included ?? null;
  const devCount = devices?.length ?? view?.subscription.mirror.devices_count ?? 0;
  const count = limit ? `${devCount}/${limit}` : String(devCount);

  const shown = (block.items ?? []).flatMap((item, index): Array<Btn & { key: string }> => {
    if (!item.std) {
      const at = shownTo(item.for, state) ? link(item.to) : null;
      const label = say(item.label, lang);
      return at && label ? [{ key: `own-${index}`, label, icon: linkIcon(item), target: at }] : [];
    }
    const at = target(item.std);
    if (!at) {
      return [];
    }
    if (item.std === 'renew' && expired) {
      return [{ key: item.std, ...connect, label: t('Подключить') }];
    }
    if (item.std === 'devices') {
      const own = pick(item.label, lang, '');
      return [{ key: item.std, label: own ? `${own} ${count}` : t('Устройства {count}', { count }), icon: 'phone', target: at }];
    }
    return [{ key: item.std, label: pick(item.label, lang, (item.std === 'trial' && trialText(extras)) || actionLabel(item.std)), icon: SECTION_ICONS[item.std], target: at }];
  });
  if (shown.length === 0) {
    return null;
  }
  return (
    <div className={shown.length % 2 ? 'mn-pair odd' : 'mn-pair'} data-part="actions">
      {shown.map(({ key, ...button }) => (
        <Act key={key} button={button} className="mn-pairbtn press" size={18} />
      ))}
    </div>
  );
}

function Sections({ block, extras }: { block: SectionsBlock; extras: Extras }) {
  const { subs } = useMini();
  const own = useRows(extras, audienceOf(subs))(block.items ?? []);
  const rows = [...own, ...useExtRows()];
  if (rows.length === 0) {
    return null;
  }
  return (
    <nav aria-label={t('Ещё')} className="mn-list" data-part="sections">
      {rows.map((row) => (
        <Row key={row.key} row={row} />
      ))}
    </nav>
  );
}

function useNoteOnce(): string | null {
  const { view } = useMini();
  const { pathname, search, state } = useLocation();
  const navigate = useNavigate();
  const shown = view?.subscription.id ?? null;
  const [note] = useState(() => homeNoteOf(state));
  const [about] = useState(shown);
  useEffect(() => {
    if (note) {
      navigate({ pathname, search }, { replace: true, state: null });
    }
  }, []);
  return shown === about ? note : null;
}

export function MiniHome() {
  const { config } = useMini();
  const extras = useExtras();
  const note = useNoteOnce();
  const blocks = (block: HomeBlock): ReactNode => {
    switch (block.kind) {
      case 'banners':
        return <Banners block={block} extras={extras} />;
      case 'greeting':
        return <Greeting block={block} />;
      case 'subscription':
        return (
          <>
            <Subscription block={block} extras={extras} note={note} />
            <MiniInvitation offer={extras.referral?.invitation} />
            <MiniWelcomeBonus bonus={extras.referral?.welcome} />
            <MiniEmailReminder />
            <MiniChannelBonus />
          </>
        );
      case 'actions':
        return <Actions block={block} extras={extras} />;
      case 'sections':
        return <Sections block={block} extras={extras} />;
    }
  };
  return (
    <main className="mn-page home">
      <Header />
      <MiniHighlights extras={extras} />
      {config.home.filter(homeOn).map((block) => (
        <Fragment key={block.kind}>{blocks(block)}</Fragment>
      ))}
    </main>
  );
}
