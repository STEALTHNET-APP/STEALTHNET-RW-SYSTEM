import { useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api } from '../lib/api';
import { count } from '../lib/format';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { clientMoney } from '../cabinet/clientMoney';
import type { Referral } from '../cabinet/model';
import { friendBonusText, giftTerms, inviteShareUrl, levelRows, siteInviteLink } from '../lib/referral';
import { pick, profileBlock, profileOn, sectionPath, withPercent } from './config';
import { FRIENDS_TEXTS } from './labels';
import { InviteQr } from './InviteQr';
import { BackHead, useMini } from './MiniApp';
import { MiniInvitedCards } from './MiniInvited';
import { openExternal } from './telegram';

export function useReferral(): Referral | null | undefined {
  const { demo } = useMini();
  const [referral, setReferral] = useState<Referral | null | undefined>(undefined);
  useEffect(() => {
    if (demo) {
      return;
    }
    api<Referral>('/api/client/m/referral/me')
      .then(setReferral)
      .catch(() => setReferral(null));
  }, [demo]);
  return demo ? demo.referral : referral;
}

export function useFriendsText(): { title: string; text: (percent: number, first?: boolean) => string } {
  const { config, lang } = useMini();
  const block = profileBlock(config, 'friends');
  return {
    title: pick(block.title, lang, t(FRIENDS_TEXTS.title)),
    text: (percent, first = false) => withPercent(pick(block.text, lang, first ? t('Ваш процент с оплат') : t(FRIENDS_TEXTS.text)), percent),
  };
}

function useCopy() {
  const [copied, setCopied] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const copy = async (value: string, key: string) => {
    try {
      await navigator.clipboard.writeText(value);
    } catch {
      setCopied(null);
      setFailed(value);
      return;
    }
    setFailed(null);
    setCopied(key);
    window.setTimeout(() => setCopied(null), 2000);
  };
  return { copied, failed, copy };
}

function RefMoney({ referral }: { referral: Referral }) {
  const money = clientMoney(useMini().site);
  const balance = referral.balance && referral.balance.minor > 0 ? referral.balance : null;
  const history = (referral.withdrawals?.length ?? 0) + (referral.transfers?.length ?? 0);
  if (!balance && history === 0) {
    return null;
  }
  return (
    <Link to="/app/withdraw" className="mn-btn2 press mn-btn-link mn-stats-more">
      {balance ? t('Реферальный баланс {amount}', { amount: money(balance) }) : t('Реферальный баланс')}
    </Link>
  );
}

function FriendsParts({ referral, part }: { referral: Referral; part?: string }) {
  const { site, config } = useMini();
  const money = clientMoney(site);
  const [qr, setQr] = useState(false);
  const { text } = useFriendsText();
  const { copied, failed, copy } = useCopy();
  const siteLink = siteInviteLink(referral.code);
  const link = referral.bot_link ?? siteLink;
  const rows = levelRows(referral.levels, referral.first);
  const line = rows.length ? text(referral.levels[0] ?? 0, Boolean(referral.first)) : '';
  const gift = referral.gift ?? null;
  const friend = referral.friend ? friendBonusText(referral.friend) : null;
  return (
    <>
      <section className="mn-card mn-pad mn-share" aria-label={t('Ваша ссылка')} data-part={part}>
        <span className="mn-muted small">{referral.bot_link ? t('Ссылка на Telegram-бота') : t('Ссылка на сайт')}</span>
        <span className="mn-url mono">{link.replace(/^https?:\/\//, '')}</span>
        <div className="mn-two">
          <button type="button" className="mn-btn2 press" onClick={() => void copy(link, 'main')}>
            {copied === 'main' ? t('Скопировано') : t('Скопировать')}
          </button>
          <button type="button" className="mn-btn2 press mn-send" onClick={() => openExternal(inviteShareUrl(link, site.brand_name))}>
            <Icon name="send" size={17} />
            {t('Отправить')}
          </button>
        </div>
        {referral.bot_link ? (
          <button type="button" className="mn-textbtn" onClick={() => void copy(siteLink, 'site')}>
            {copied === 'site' ? t('Ссылка на сайт скопирована') : t('Скопировать ссылку на сайт')}
          </button>
        ) : null}
        {profileBlock(config, 'friends').qr === true ? (
          <>
            <button type="button" className="mn-textbtn" aria-expanded={qr} onClick={() => setQr(!qr)}>
              {qr ? t('Скрыть QR-код') : t('Показать QR-код')}
            </button>
            {qr ? <InviteQr siteLink={siteLink} botLink={referral.bot_link} code={referral.code} brand={site.brand_name} cabinet={site.client_access?.site_login !== false} /> : null}
          </>
        ) : null}
        {failed ? (
          <>
            <span className="mn-muted small" role="alert">
              {t('Не получилось скопировать: выделите ссылку вручную')}
            </span>
            <span className="mn-url mono open">{failed}</span>
          </>
        ) : null}
      </section>
      <section className="mn-card mn-stats" aria-label={t('Итоги')} data-part={part}>
        <div>
          <span className="mn-muted small">{t('Пришли по ссылке')}</span>
          <strong className="num">{count(referral.invited, 'друг', 'друга', 'друзей')}</strong>
        </div>
        {gift ? (
          <div>
            <span className="mn-muted small">{t('Получено подарков')}</span>
            <strong className="num">{gift.received}</strong>
            {gift.waiting > 0 ? <span className="mn-muted small">{t('Ждут выдачи: {count}', { count: gift.waiting })}</span> : null}
          </div>
        ) : (
          <div>
            <span className="mn-muted small">{t('Заработано')}</span>
            <strong className="num">{money(referral.earned)}</strong>
          </div>
        )}
        <RefMoney referral={referral} />
      </section>
      <MiniInvitedCards part={part} />
      {gift ? (
        <section className="mn-card mn-pad" aria-label={t('Подарок за друга')} data-part={part}>
          <p>{giftTerms(gift)}</p>
          {friend ? <span className="mn-muted small">{friend}</span> : null}
        </section>
      ) : rows.length ? (
        <section className="mn-card mn-pad" aria-label={t('Проценты')} data-part={part}>
          {line ? <span className="mn-muted small mn-lines-text">{line}</span> : null}
          <dl className="mn-levels">
            {rows.map((row) => (
              <div key={row.label}>
                <dt>{row.label}</dt>
                <dd>{row.percent}%</dd>
              </div>
            ))}
          </dl>
          {friend ? <span className="mn-muted small">{friend}</span> : null}
        </section>
      ) : friend ? (
        <section className="mn-card mn-pad" aria-label={t('Бонус другу')} data-part={part}>
          <p>{friend}</p>
        </section>
      ) : null}
    </>
  );
}

export function FriendsCard({ referral, part }: { referral: Referral; part?: string }) {
  const { title } = useFriendsText();
  return (
    <section className="mn-devsec mn-friends" aria-label={title} data-part={part}>
      <div className="mn-devsec-head">
        <h2>{title}</h2>
      </div>
      <FriendsParts referral={referral} />
    </section>
  );
}

export function MiniFriends() {
  const { config } = useMini();
  const referral = useReferral();
  const { title } = useFriendsText();
  const tab = config.tabs.some((item) => item.std === 'friends');
  const back = !tab && profileOn(profileBlock(config, 'friends')) ? sectionPath('profile') : sectionPath('home');
  return (
    <main className="mn-page friends">
      <BackHead title={title} to={back} />
      {referral === undefined ? <p className="mn-muted">{t('Загружаем…')}</p> : null}
      {referral === null ? <p className="mn-note">{t('Приглашать друзей сейчас нельзя.')}</p> : null}
      {referral ? <FriendsParts referral={referral} part="friends" /> : null}
    </main>
  );
}
