import { Link } from 'react-router';
import { count, money, type Money } from '../../lib/format';
import { Avatar } from '../Avatar';
import { arrival, leftBehind, otherLogins, ownerLine, ownerTitle, subscriptionLines, type LoginOwner } from './loginOwner';
import './login.css';

type Props = { owner: LoginOwner; kind: 'telegram' | 'email'; target: string; onOpen: () => void };

export function OwnerCard({ owner, kind, target, onOpen }: Props) {
  const title = ownerTitle(owner);
  const subscriptions = subscriptionLines(owner);
  const others = otherLogins(owner);
  const left = leftBehind(owner, kind);
  return (
    <>
      <div className="lo-card">
        <div className="lo-head">
          <Avatar id={owner.client_id} name={title} className="lo-ava" />
          <span className="lo-who">
            <span className="lo-name">{title}</span>
            <span className="cc-small muted">{ownerLine(owner)}</span>
          </span>
          <Link to={`/admin/clients/${owner.client_id}`} className="lo-open" onClick={onOpen}>
            Открыть карточку
          </Link>
        </div>
        <dl className="lo-facts">
          <div className="lo-fact">
            <dt>Подписка</dt>
            <dd>{subscriptions.length ? subscriptions.map((line) => <span key={line}>{line}</span>) : 'нет'}</dd>
          </div>
          {owner.balance ? (
            <div className="lo-fact">
              <dt>Баланс</dt>
              <dd>{money(owner.balance as Money)}</dd>
            </div>
          ) : null}
          {owner.paid_total && owner.payments_count !== undefined ? (
            <div className="lo-fact">
              <dt>Оплаты</dt>
              <dd>{owner.payments_count ? `${count(owner.payments_count, 'платёж', 'платежа', 'платежей')} на ${money(owner.paid_total as Money)}` : 'нет'}</dd>
            </div>
          ) : null}
          <div className="lo-fact">
            <dt>Другие способы входа</dt>
            <dd className={others || owner.closes ? undefined : 'lo-warn'}>{others || 'нет'}</dd>
          </div>
        </dl>
      </div>
      <p className={left.warn ? 'lo-note lo-warn' : 'lo-note'}>{left.text}</p>
      <p className="lo-note">{arrival(kind, target)}</p>
    </>
  );
}
