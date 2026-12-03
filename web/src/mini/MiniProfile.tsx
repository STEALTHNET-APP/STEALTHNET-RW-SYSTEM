import { Fragment, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { documentTitle, documentUrl } from '../lib/documents';
import { money } from '../lib/format';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { supportLink, supportTickets } from '../lib/support';
import { heldBalance, photoUrl } from '../cabinet/model';
import { subState } from '../cabinet/subs';
import { audienceOf, homeBlock, pick, profileBlock, profileOn, SECTION_ICONS, sectionPath, type FriendsBlock, type HelpBlock, type LinksBlock, type ProfileBlock } from './config';
import { EMPTY_TEXTS } from './labels';
import { AccountCard } from './MiniAccount';
import { BackHead, ThemeCirc, useMini } from './MiniApp';
import { FriendsCard, useFriendsText, useReferral } from './MiniFriends';
import { needsExtras, Row, rowLabel, unreadText, useExtras, useGifts, useRows } from './sections';
import { openExternal } from './telegram';
import { useClientPhoto } from './useClientPhoto';

function firstLetter(name: string | null): string {
  const first = Array.from((name ?? '').trim())[0] ?? '';
  return /[\p{L}\p{N}]/u.test(first) ? first.toUpperCase() : '';
}

function Person() {
  const { me, name, username } = useMini();
  const photo = useClientPhoto(photoUrl(me));
  const [broken, setBroken] = useState<string | null>(null);
  const shown = photo && photo !== broken ? photo : null;
  const letter = firstLetter(name);
  return (
    <header className="mn-hero" data-part="person">
      <div className="mn-hero-art" aria-hidden="true">
        <div className="mn-hero-photo">{shown ? <img src={shown} alt="" decoding="async" draggable={false} onError={() => setBroken(shown)} /> : null}</div>
        {shown ? null : <span className="mn-hero-mark">{letter || <Icon name="user" size={96} stroke={1.3} />}</span>}
      </div>
      <div className="mn-hero-top">
        <Link to="/app" className="mn-circ press back" aria-label={t('Назад')}>
          <Icon name="chevron-left" size={20} />
        </Link>
        <ThemeCirc />
      </div>
      <div className="mn-hero-name">
        <h1>{name ?? t('Профиль')}</h1>
        {username ? <span>@{username}</span> : null}
      </div>
    </header>
  );
}

function Money({ shown }: { shown: boolean }) {
  const { me, view, config, lang } = useMini();
  const held = heldBalance(me);
  const kept = me.balance.minor > 0 || !!held;
  const open = me.balance_enabled !== false;
  const balance = open ? shown || kept : kept;
  if (!shown && !balance) {
    return null;
  }
  const blocked = me.client.status === 'blocked' || view?.status === 'blocked';
  const state = view ? subState(view, me.client.status === 'blocked') : null;
  const empty = homeBlock(config, 'subscription').empty;
  return (
    <section className="mn-card mn-money" aria-label={shown ? t('Подписка и баланс') : t('Баланс')} data-part="balance">
      {shown ? (
        <div className="mn-money-row">
          <span className="mn-money-text">
            <span className="mn-muted small">{view?.subscription.kind === 'trial' ? t('Пробный период') : t('Подписка')}</span>
            <strong>{state ? state.text : t('Нет подписки')}</strong>
          </span>
          {blocked ? null : (
            <Link to="/app/plans" className="mn-btn2 press mn-btn-link">
              {view ? t('Продлить') : pick(empty?.button, lang, t(EMPTY_TEXTS.button))}
            </Link>
          )}
        </div>
      ) : null}
      {balance ? (
        <div className="mn-money-row">
          <span className="mn-money-text">
            <span className="mn-muted small">{open ? t('Баланс') : t('Остаток на балансе')}</span>
            <strong className="mn-big num">{money(me.balance)}</strong>
            {held ? <span className="mn-muted small">{t('Удержано до ответа платёжной системы: {amount}', { amount: money(held) })}</span> : null}
            {open ? null : <span className="mn-muted small">{t('Пополнить баланс нельзя. Остатком можно оплатить подписку, если его хватает на всю сумму')}</span>}
          </span>
          {open ? (
            <Link to="/app/topup" className="mn-btn2 press mn-btn-link">
              {t('Пополнить')}
            </Link>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}

function Friends({ block }: { block: FriendsBlock }) {
  const referral = useReferral();
  const { title } = useFriendsText();
  if (!referral) {
    return null;
  }
  if (block.place === 'card') {
    return <FriendsCard referral={referral} part="friends" />;
  }
  const first = referral.levels[0] ?? 0;
  return (
    <Link to={sectionPath('friends')} className="mn-card mn-invite press" data-part="friends">
      <span className="mn-invite-icon">
        <Icon name="share" size={22} />
      </span>
      <span className="mn-invite-text">
        <strong>{title}</strong>
        <span className="mn-muted small">{first > 0 ? t('Ссылка для друзей и {percent}% с их оплат', { percent: first }) : t('Ссылка для друзей')}</span>
      </span>
      <Icon name="chevron-right" size={18} />
    </Link>
  );
}

function Help({ block }: { block: HelpBlock }) {
  const { me, site, unread } = useMini();
  const gifts = useGifts(block.gifts === true);
  const link = supportLink(site);
  const tickets = supportTickets(site);
  return (
    <div className="mn-list" data-part="help">
      {tickets ? (
        <Link to={sectionPath('support')} className="mn-row press">
          <Icon name="chat" size={21} />
          <span className="mn-row-name">{link ? t('Написать в поддержку') : t('Поддержка')}</span>
          {unread > 0 ? <span className="mn-row-val num fresh">{unreadText(unread)}</span> : null}
          <Icon name="chevron-right" size={16} />
        </Link>
      ) : null}
      {link ? (
        <button type="button" className="mn-row press" onClick={() => openExternal(link)}>
          <Icon name="chat" size={21} />
          <span className="mn-row-name">{tickets ? t('Чат поддержки') : t('Поддержка')}</span>
          <Icon name="chevron-right" size={16} />
        </button>
      ) : null}
      <Link to="/app/payments" className="mn-row press">
        <Icon name="receipt" size={21} />
        <span className="mn-row-name">{t('История оплат')}</span>
        {me.payments_count ? <span className="mn-row-val num">{me.payments_count}</span> : null}
        <Icon name="chevron-right" size={16} />
      </Link>
      {gifts ? <Row row={{ key: 'gifts', label: rowLabel('gifts'), icon: SECTION_ICONS.gifts, target: { to: sectionPath('gifts') }, away: false }} /> : null}
    </div>
  );
}

function Links({ block }: { block: LinksBlock }) {
  const { subs } = useMini();
  const items = block.items ?? [];
  const extras = useExtras(needsExtras(items));
  const rows = useRows(extras, audienceOf(subs))(items);
  if (rows.length === 0) {
    return null;
  }
  return (
    <nav aria-label={t('Ссылки')} className="mn-list" data-part="links">
      {rows.map((row) => (
        <Row key={row.key} row={row} />
      ))}
    </nav>
  );
}

function Documents() {
  const { site } = useMini();
  const documents = site.documents ?? [];
  if (documents.length === 0) {
    return null;
  }
  return (
    <nav className="mn-docs" aria-label={t('Документы')} data-part="documents">
      {documents.map((doc) => (
        <button key={doc.url} type="button" onClick={() => openExternal(documentUrl(doc))}>
          {documentTitle(doc)}
        </button>
      ))}
    </nav>
  );
}

export function MiniProfile() {
  const { config } = useMini();
  const cover = profileOn(profileBlock(config, 'person'));
  const blocks = (block: ProfileBlock): ReactNode => {
    switch (block.kind) {
      case 'person':
        return profileOn(block) ? <Person /> : null;
      case 'balance':
        return <Money shown={profileOn(block)} />;
      case 'friends':
        return profileOn(block) ? <Friends block={block} /> : null;
      case 'help':
        return <Help block={block} />;
      case 'links':
        return profileOn(block) ? <Links block={block} /> : null;
      case 'documents':
        return <Documents />;
      case 'account':
        return <AccountCard part="account" />;
    }
  };
  return (
    <main className={cover ? 'mn-page profile cover' : 'mn-page profile'} data-part="profile">
      {cover ? null : <BackHead title={t('Профиль')} />}
      {config.profile.map((block) => (
        <Fragment key={block.kind}>{blocks(block)}</Fragment>
      ))}
    </main>
  );
}
