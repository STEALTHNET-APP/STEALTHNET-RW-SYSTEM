import type { ReactNode } from 'react';
import { useSession } from '../session';
import { registrationText, UtmValue, type ClientUtm } from '../utm/ClientSource';
import { emailOf, oauthLogins, telegramOf, visitText } from './model';
import { botTitle, cameFrom } from './bots';
import { telegramTitle } from './TelegramDialog';
import type { ClientCard } from './types';
import './email.css';

function Row({ phone, label, children }: { phone: boolean; label: string; children: ReactNode }) {
  if (phone) {
    return (
      <div className="pc-fact">
        <dt>{label}</dt>
        <dd>{children}</dd>
      </div>
    );
  }
  return (
    <div className="cc-prof">
      <span className="muted">{label}</span>
      {children}
    </div>
  );
}

type Props = {
  card: ClientCard;
  utm: ClientUtm | null;
  phone?: boolean;
  onTelegram: () => void;
  onEmail: () => void;
};

export function ClientProfile({ card, utm, phone = false, onTelegram, onEmail }: Props) {
  const { can } = useSession();
  const emailOk = can('clients_login');
  const telegramOk = emailOk && can('clients_write');
  const tg = telegramOf(card);
  const email = emailOf(card);
  const stats = card.stats;

  const rows = (
    <>
      <Row phone={phone} label="Telegram">
        <span className="em-row">
          <span>{tg ? telegramTitle(tg) : 'нет'}</span>
          {telegramOk ? (
            <button type="button" className="em-edit" onClick={onTelegram}>
              {tg ? 'Изменить' : 'Указать'}
            </button>
          ) : null}
        </span>
      </Row>
      <Row phone={phone} label="Email">
        <span className="em-row">
          <span>{email ? email.value : 'нет'}</span>
          {email && !email.verified ? <span className="em-note">не подтверждена</span> : null}
          {emailOk ? (
            <button type="button" className="em-edit" onClick={onEmail}>
              {email ? 'Изменить' : 'Указать'}
            </button>
          ) : null}
        </span>
      </Row>
      {card.receipt_email ? (
        <Row phone={phone} label="Почта для чеков">
          <span>{card.receipt_email}</span>
        </Row>
      ) : null}
      {card.access_code ? (
        <Row phone={phone} label="Код доступа">
          <span>со старого сайта, ещё не использован</span>
        </Row>
      ) : null}
      {oauthLogins(card).map((login) => (
        <Row phone={phone} label={login.title} key={login.title}>
          <span>{login.account}</span>
        </Row>
      ))}
      <Row phone={phone} label="Язык">
        <span>{card.client.locale === 'en' ? 'English' : 'Русский'}</span>
      </Row>
      <Row phone={phone} label="Регистрация">
        <span>{registrationText(card.client.registration_source, card.client.created_at)}</span>
      </Row>
      {card.bots && cameFrom(card.bots, card.client.registration_source) ? (
        <Row phone={phone} label="Первый бот">
          <span>
            {cameFrom(card.bots, card.client.registration_source)}
            {card.bots.first && !card.bots.recorded ? (
              <span className="em-note cc-guess">по косвенным данным, точной записи нет</span>
            ) : null}
          </span>
        </Row>
      ) : null}
      {card.bots && card.bots.opened.length > 0 ? (
        <Row phone={phone} label="Открытые боты">
          <span>{card.bots.opened.map(botTitle).join(', ')}</span>
        </Row>
      ) : null}
      {utm ? (
        <Row phone={phone} label="Метка">
          <UtmValue found={utm} />
        </Row>
      ) : null}
      <Row phone={phone} label="Вход в кабинет">
        <span>{visitText(stats.cabinet_seen_at)}</span>
      </Row>
      {stats.miniapp_seen_at ? (
        <Row phone={phone} label="Мини-приложение">
          <span>{visitText(stats.miniapp_seen_at)}</span>
        </Row>
      ) : null}
    </>
  );

  if (phone) {
    return (
      <section className="pc-group" aria-labelledby="pc-prof">
        <h2 id="pc-prof" className="hp-h2">
          Профиль
        </h2>
        <dl className="pc-card pc-prof">{rows}</dl>
      </section>
    );
  }
  return (
    <section aria-labelledby="prof-h" className="cc-sec cc-box">
      <h2 id="prof-h" className="cc-h2" style={{ marginBottom: 6 }}>
        Профиль
      </h2>
      {rows}
    </section>
  );
}
