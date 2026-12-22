import { Fragment, useState } from 'react';
import { Link } from 'react-router';
import { dateTime } from '../../lib/format';
import { useShortList } from '../../lib/useShortList';
import { Avatar } from '../Avatar';
import { personName, type Person } from '../home/model';
import { contactLine } from './model';
import { countsText, emptyRewards, givenText, reasonText, REWARD_FILTERS, rewardAt, rewardState, type Reward, type RewardCounts } from './giftModel';
import type { RewardsState } from './useGifts';

type Props = { data: RewardsState; counts: RewardCounts | undefined };

function Who({ id, person }: { id: number; person: Person | null }) {
  const name = personName(person, id);
  const contact = contactLine(person);
  return (
    <Link to={`/admin/clients/${id}`} className="rf-who">
      <Avatar id={id} name={name} className="rf-ava" />
      <span className="pr-cell">
        <span className="rf-name">{name}</span>
        {contact ? <span className="pr-sub">{contact}</span> : null}
      </span>
    </Link>
  );
}

const RISKY = 'Панель не знает, успели ли добавиться дни. Проверьте срок подписки получателя: если дни уже на месте, повторять не нужно.';
const WELCOME = 'Бонус приглашённому';

function sides(r: Reward) {
  const referrer = { id: r.referrer_id, person: r.referrer };
  const referral = { id: r.referral_id, person: r.referral };
  return r.for_friend ? { to: referral, other: referrer } : { to: referrer, other: referral };
}

export function GiftsCard({ data, counts }: Props) {
  const [asking, setAsking] = useState<number | null>(null);
  const items = data.items ?? [];
  const retry = (r: Reward) => {
    if (r.reason === 'interrupted') {
      setAsking(asking === r.id ? null : r.id);
    } else {
      void data.retry(r);
    }
  };
  return (
    <section className="card pr-list" aria-labelledby="rf-g-h">
      <div className="pr-top">
        <span className="rf-ghead">
          <h2 id="rf-g-h" className="section-title">
            Подарки
          </h2>
          <span className="muted">{countsText(counts)}</span>
        </span>
        <div role="group" aria-label="Какие подарки показать" className="segs">
          {REWARD_FILTERS.map(([key, label]) => (
            <button key={key} type="button" aria-pressed={data.filter === key} onClick={() => data.setFilter(key)}>
              {label}
            </button>
          ))}
        </div>
      </div>
      {data.error ? (
        <p className="pr-pad" role="alert">
          <span className="err">{data.error}</span>
        </p>
      ) : null}
      {data.items === null ? <p className="muted pr-pad">Загружаем подарки…</p> : null}
      {data.items !== null && items.length === 0 && !data.error ? <p className="muted pr-pad">{emptyRewards(data.filter)}</p> : null}
      {items.length ? (
        <div role="table" aria-label="Подарки за друзей">
          <div role="row" className="rf-row rf-grow pr-th">
            <span role="columnheader">Кому</span>
            <span role="columnheader">За кого</span>
            <span role="columnheader">Подарок</span>
            <span role="columnheader">Статус</span>
            <span role="columnheader">
              <span className="sr-only">Действие</span>
            </span>
          </div>
          {items.map((r) => {
            const state = rewardState(r);
            const reason = reasonText(r);
            const { to, other } = sides(r);
            return (
              <Fragment key={r.id}>
                <div role="row" className="rf-row rf-grow">
                  <span role="cell" className="pr-cell">
                    <Who id={to.id} person={to.person} />
                  </span>
                  <span role="cell" className="pr-cell">
                    <Who id={other.id} person={other.person} />
                  </span>
                  <span role="cell" className="pr-cell">
                    {givenText(r)}
                    {r.for_friend ? <span className="pr-sub">{WELCOME}</span> : null}
                  </span>
                  <span role="cell" className="pr-cell">
                    <span className={`pr-state ${state.tone}`}>{state.text}</span>
                    {reason ? <span className="pr-sub">{reason}</span> : null}
                    <span className="pr-sub">{dateTime(rewardAt(r))}</span>
                  </span>
                  <span role="cell" className="pr-cell rf-acts">
                    {r.status === 'failed' ? (
                      <button type="button" className="b34 hov" disabled={data.busy !== null} aria-expanded={asking === r.id} onClick={() => retry(r)}>
                        {data.busy === r.id ? 'Выдаём…' : 'Повторить'}
                      </button>
                    ) : null}
                  </span>
                </div>
                {asking === r.id && r.status === 'failed' ? (
                  <div role="row" className="pr-ask-row">
                    <div role="cell" className="pr-ask">
                      <span>{RISKY}</span>
                      <span className="pr-ask-btns">
                        <button
                          type="button"
                          className="b34 on-surface hov"
                          disabled={data.busy !== null}
                          onClick={() => {
                            setAsking(null);
                            void data.retry(r);
                          }}
                        >
                          Повторить
                        </button>
                        <button type="button" className="b34 on-surface hov" onClick={() => setAsking(null)}>
                          Отменить
                        </button>
                      </span>
                    </div>
                  </div>
                ) : null}
              </Fragment>
            );
          })}
        </div>
      ) : null}
      {data.next !== null ? (
        <div className="pr-pad">
          <button type="button" className="b40 hov" onClick={() => void data.more()} disabled={data.loading}>
            {data.loading ? 'Загружаем…' : 'Показать ещё'}
          </button>
        </div>
      ) : null}
    </section>
  );
}

export function GiftsPhone({ data, counts }: Props) {
  const [asking, setAsking] = useState<number | null>(null);
  const items = data.items ?? [];
  const total = countsText(counts);
  const list = useShortList(items, true, (r) => r.status === 'failed', 5);
  return (
    <section className="hp-group" aria-labelledby="rf-pg">
      <h2 id="rf-pg" className="hp-h2">
        Подарки
      </h2>
      {total ? <p className="rf-pcount">{total}</p> : null}
      <div role="group" aria-label="Какие подарки показать" className="pf-psegs rf-pfilter">
        {REWARD_FILTERS.map(([key, label]) => (
          <button key={key} type="button" aria-pressed={data.filter === key} onClick={() => data.setFilter(key)}>
            {label}
          </button>
        ))}
      </div>
      {data.error ? (
        <p className="hp-quiet hp-card" role="alert">
          <span className="err">{data.error}</span>
        </p>
      ) : null}
      {data.items !== null && items.length === 0 && !data.error ? <p className="hp-quiet hp-card">{emptyRewards(data.filter)}</p> : null}
      {items.length ? (
        <ul className="hp-card hp-list np-ul">
          {list.rows.map((r) => {
            const { to, other } = sides(r);
            const name = personName(to.person, to.id);
            const state = rewardState(r);
            const reason = reasonText(r);
            return (
              <li key={r.id} className="hp-pay">
                <Avatar id={to.id} name={name} className="hp-ava" />
                <span className="hp-pay-body">
                  <Link to={`/admin/clients/${to.id}`} className="rf-pplain hp-title hp-ell">
                    {name}
                  </Link>
                  <span className="hp-note">{givenText(r)}</span>
                  <span className="hp-note muted">
                    {r.for_friend ? `${WELCOME}, пригласивший:` : 'За друга:'}{' '}
                    <Link to={`/admin/clients/${other.id}`} className="rf-pplain">
                      {personName(other.person, other.id)}
                    </Link>
                  </span>
                  <span className="hp-note">
                    <span className={`pr-state ${state.tone}`}>{state.text}</span>
                    <span className="muted"> · {dateTime(rewardAt(r))}</span>
                  </span>
                  {reason ? <span className="hp-note muted">{reason}</span> : null}
                  {r.status === 'failed' ? (
                    <span className="rf-pretry">
                      {asking === r.id ? <span className="hp-note">{RISKY}</span> : null}
                      <button
                        type="button"
                        className="hp-pill"
                        disabled={data.busy !== null}
                        onClick={() => {
                          if (r.reason === 'interrupted' && asking !== r.id) {
                            setAsking(r.id);
                          } else {
                            setAsking(null);
                            void data.retry(r);
                          }
                        }}
                      >
                        <span>{data.busy === r.id ? 'Выдаём…' : 'Повторить'}</span>
                      </button>
                    </span>
                  ) : null}
                </span>
              </li>
            );
          })}
        </ul>
      ) : null}
      {list.rest > 0 ? (
        <button type="button" className="pr-padd press" onClick={list.showAll}>
          Показать ещё {list.rest}
        </button>
      ) : data.next !== null ? (
        <button type="button" className="pr-padd press" onClick={() => void data.more()} disabled={data.loading}>
          {data.loading ? 'Загружаем…' : 'Показать ещё'}
        </button>
      ) : null}
    </section>
  );
}
