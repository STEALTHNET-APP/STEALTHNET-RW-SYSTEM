import { Fragment, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { documentTitle, documentUrl } from '../lib/documents';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { giftLabel } from '../lib/referral';
import { supportLink, supportScreen, supportTickets } from '../lib/support';
import { clientMoney } from '../cabinet/clientMoney';
import { heldBalance, photoUrl } from '../cabinet/model';
import { subState } from '../cabinet/subs';
import { audienceOf, friendsName, profileBlock, profileButtons, profileOn, SECTION_ICONS, sectionPath, type FriendsBlock, type HelpBlock, type LinksBlock, type ProfileBlock } from './config';
import { AccountCard } from './MiniAccount';
import { CARRY_PATH } from './MiniCarryover';
import { showEntry, STATUS_TEXT, useCarryover } from '../lib/carryover';
import './carryover.css';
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

function useMoney(shown: boolean) {
  const { me } = useMini();
  const held = heldBalance(me);
  const kept = me.balance.minor > 0 || !!held;
  const open = me.balance_enabled !== false;
  return { held, open, visible: open ? shown || kept : kept };
}

function FriendsButton() {
  const { config, lang } = useMini();
  const referral = useReferral();
  if (referral === null) {
    return null;
  }
  return (
    <Link to={sectionPath('friends')} className="mn-quick-btn press">
      <Icon name={SECTION_ICONS.friends} size={22} />
      <span className="mn-quick-name">{friendsName(config, lang, t('Друзья'))}</span>
    </Link>
  );
}

function Buttons() {
  const { config, site, unread } = useMini();
  const cash = useMoney(profileOn(profileBlock(config, 'balance')));
  const friends = profileBlock(config, 'friends');
  const link = supportLink(site);
  const screen = supportScreen(site);
  return (
    <nav className="mn-quick" aria-label={t('Быстрые действия')} data-part="person">
      {cash.open && cash.visible ? (
        <Link to="/app/topup" className="mn-quick-btn press">
          <Icon name={SECTION_ICONS.topup} size={22} />
          <span className="mn-quick-name">{t('Пополнить')}</span>
        </Link>
      ) : null}
      {profileOn(friends) && friends.place !== 'card' ? <FriendsButton /> : null}
      {screen ? (
        <Link to={sectionPath('support')} className="mn-quick-btn press">
          <Icon name={SECTION_ICONS.support} size={22} />
          <span className="mn-quick-name">{t('Поддержка')}</span>
          {unread > 0 ? (
            <span className="mn-quick-dot">
              <span className="sr-only">{unreadText(unread)}</span>
            </span>
          ) : null}
        </Link>
      ) : link ? (
        <button type="button" className="mn-quick-btn press" onClick={() => openExternal(link)}>
          <Icon name={SECTION_ICONS.support} size={22} />
          <span className="mn-quick-name">{t('Поддержка')}</span>
        </button>
      ) : null}
      <Link to="/app/payments" className="mn-quick-btn press">
        <Icon name={SECTION_ICONS.payments} size={22} />
        <span className="mn-quick-name">{t('Оплаты')}</span>
      </Link>
    </nav>
  );
}

function Money({ shown }: { shown: boolean }) {
  const { me, site, view } = useMini();
  const money = clientMoney(site);
  const { held, open, visible } = useMoney(shown);
  if (!shown && !visible) {
    return null;
  }
  const blocked = me.client.status === 'blocked' || view?.status === 'blocked';
  const state = view ? subState(view, me.client.status === 'blocked', site) : null;
  const tone = state && (state.tone === 'warn' || state.tone === 'bad') ? ` mn-tone ${state.tone}` : '';
  const notes = [
    held ? t('Удержано до ответа платёжной системы: {amount}', { amount: money(held) }) : '',
    open ? '' : t('Пополнить баланс нельзя. Остатком можно оплатить подписку, если его хватает на всю сумму'),
  ].filter(Boolean);
  const label = open ? t('Баланс') : t('Остаток на балансе');
  const sub = (
    <>
      <Icon name="zap" size={21} />
      <span className="mn-row-name">{view?.subscription.kind === 'trial' ? t('Пробный период') : t('Подписка')}</span>
      <span className={`mn-row-val${tone}`}>{state ? state.text.replace(/(\d) /g, '$1\u00a0') : t('Нет подписки')}</span>
    </>
  );
  const cash = (
    <>
      <Icon name="wallet" size={21} />
      {notes.length > 0 ? (
        <span className="mn-ticket-text">
          <span className="mn-row-name">{label}</span>
          {notes.map((note) => (
            <span key={note} className="mn-tone muted">
              {note}
            </span>
          ))}
        </span>
      ) : (
        <span className="mn-row-name">{label}</span>
      )}
      <span className="mn-row-val num">{money(me.balance)}</span>
    </>
  );
  const tall = notes.length > 0 ? ' mn-ticket' : '';
  return (
    <div className="mn-list" aria-label={shown ? t('Подписка и баланс') : t('Баланс')} data-part="balance">
      {shown ? (
        blocked ? (
          <div className="mn-row still term">{sub}</div>
        ) : (
          <Link to="/app/plans" className="mn-row press term">
            {sub}
            <Icon name="chevron-right" size={16} />
          </Link>
        )
      ) : null}
      {visible ? (
        open ? (
          <Link to="/app/topup" className={`mn-row press${tall}`}>
            {cash}
            <Icon name="chevron-right" size={16} />
          </Link>
        ) : (
          <div className={`mn-row still${tall}`}>{cash}</div>
        )
      ) : null}
    </div>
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
  const percents = referral.first ? t('Ссылка для друзей и {percent}% с их первых оплат', { percent: referral.first.percent }) : first > 0 ? t('Ссылка для друзей и {percent}% с их оплат', { percent: first }) : t('Ссылка для друзей');
  return (
    <Link to={sectionPath('friends')} className="mn-card mn-invite press" data-part="friends">
      <span className="mn-invite-icon">
        <Icon name="share" size={22} />
      </span>
      <span className="mn-invite-text">
        <strong>{title}</strong>
        <span className="mn-muted small">{referral.gift ? t('Подарок за друга: {gift}', { gift: giftLabel(referral.gift) }) : percents}</span>
      </span>
      <Icon name="chevron-right" size={18} />
    </Link>
  );
}

function Help({ block, buttons }: { block: HelpBlock; buttons: boolean }) {
  const { me, site, unread } = useMini();
  const gifts = useGifts(block.gifts === true);
  const link = supportLink(site);
  const tickets = supportTickets(site);
  const screen = supportScreen(site);
  const chat = !!link && (!buttons || screen);
  if (buttons && !chat && !gifts) {
    return null;
  }
  return (
    <div className="mn-list" data-part="help">
      {screen && !buttons ? (
        <Link to={sectionPath('support')} className="mn-row press">
          <Icon name="chat" size={21} />
          <span className="mn-row-name">{tickets && link ? t('Написать в поддержку') : t('Поддержка')}</span>
          {unread > 0 ? <span className="mn-row-val num fresh">{unreadText(unread)}</span> : null}
          <Icon name="chevron-right" size={16} />
        </Link>
      ) : null}
      {link && chat ? (
        <button type="button" className="mn-row press" onClick={() => openExternal(link)}>
          <Icon name="chat" size={21} />
          <span className="mn-row-name">{screen ? t('Чат поддержки') : t('Поддержка')}</span>
          <Icon name="chevron-right" size={16} />
        </button>
      ) : null}
      {buttons ? null : (
        <Link to="/app/payments" className="mn-row press">
          <Icon name="receipt" size={21} />
          <span className="mn-row-name">{t('История оплат')}</span>
          {me.payments_count ? <span className="mn-row-val num">{me.payments_count}</span> : null}
          <Icon name="chevron-right" size={16} />
        </Link>
      )}
      {gifts ? <Row row={{ key: 'gifts', label: rowLabel('gifts'), icon: SECTION_ICONS.gifts, target: { to: sectionPath('gifts') }, away: false }} /> : null}
    </div>
  );
}

function CarryCard() {
  const { state } = useCarryover();
  if (!showEntry(state)) {
    return null;
  }
  const request = state?.request ?? null;
  const status = request ? STATUS_TEXT[request.status] : null;
  return (
    <Link to={CARRY_PATH} className="mn-card mn-invite press" data-part="help">
      <span className="mn-invite-icon">
        <Icon name="refresh" size={22} />
      </span>
      <span className="mn-invite-text">
        <strong>{t('Перенести подписку из другого сервиса')}</strong>
        {request && status ? (
          <span className={`mn-tone ${status.tone} small`}>{t('Заявка: {status}', { status: t(status.text).toLowerCase() })}</span>
        ) : (
          <span className="mn-muted small">{t('Оставшиеся оплаченные дни — у нас')}</span>
        )}
      </span>
      <Icon name="chevron-right" size={18} />
    </Link>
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
    <section className="mn-devsec" aria-label={t('Документы')} data-part="documents">
      <div className="mn-devsec-head">
        <h2>{t('Документы')}</h2>
      </div>
      <div className="mn-list">
        {documents.map((doc) => (
          <button key={doc.url} type="button" className="mn-row press" onClick={() => openExternal(documentUrl(doc))}>
            <Icon name="file" size={21} />
            <span className="mn-row-name">{documentTitle(doc)}</span>
            <Icon name="external" size={16} />
          </button>
        ))}
      </div>
    </section>
  );
}

export function MiniProfile() {
  const { config } = useMini();
  const cover = profileOn(profileBlock(config, 'person'));
  const buttons = profileButtons(config);
  const blocks = (block: ProfileBlock): ReactNode => {
    switch (block.kind) {
      case 'person':
        return profileOn(block) ? (
          <>
            <Person />
            {buttons ? <Buttons /> : null}
          </>
        ) : null;
      case 'balance':
        return <Money shown={profileOn(block)} />;
      case 'friends':
        return profileOn(block) && (block.place === 'card' || !buttons) ? <Friends block={block} /> : null;
      case 'help':
        return (
          <>
            <CarryCard />
            <Help block={block} buttons={buttons} />
          </>
        );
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
