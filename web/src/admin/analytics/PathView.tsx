import { useState } from 'react';
import { Link } from 'react-router';
import { groupDigits } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { ROOT as BROADCASTS } from '../broadcast/model';
import type { Opened } from './ListDrawer';
import { dayText, percentText } from './model';
import { column, passed, sinceText, writeQuery, type PathReport, type PathStep, type PurchaseRow, type Stop } from './path';
import './path.css';

type Open = (opened: Opened) => void;
type Props = { path: PathReport; onList: Open; phone?: boolean };

const KINDS: Array<['first' | 'again', string]> = [
  ['first', 'Первая покупка'],
  ['again', 'Продление'],
];

function percent(value: number): string {
  return percentText(value < 10 ? Math.round(value * 10) / 10 : Math.round(value));
}

function Count({ stop, onList }: { stop: Stop; onList: Open }) {
  const text = groupDigits(stop.count);
  const list = stop.list;
  return list ? (
    <button type="button" className="ax-num num pt-count" onClick={() => onList({ ref: list, title: list.title ?? stop.text })}>
      {text}
    </button>
  ) : (
    <b className="num pt-count">{text}</b>
  );
}

function Write({ stop }: { stop: Stop }) {
  if (!stop.write) {
    return null;
  }
  return (
    <Link to={`${BROADCASTS}/new?${writeQuery(stop.write)}`} className="pt-write hov">
      <Icon name="send" size={15} stroke={2.1} />
      Написать им
    </Link>
  );
}

function StopLine({ stop, most, onList }: { stop: Stop; most: string; onList: Open }) {
  return (
    <div className={stop.most ? 'pt-stop most' : stop.lost ? 'pt-stop' : 'pt-stop wait'}>
      <span className="pt-why">
        {stop.lost ? null : stop.key.startsWith('early') ? 'у ' : 'ещё '}
        <Count stop={stop} onList={onList} /> {stop.text}
        {stop.most ? <span className="pt-most">{most}</span> : null}
      </span>
      <Write stop={stop} />
    </div>
  );
}

function Stops({ list, most, onList }: { list: Stop[]; most: string; onList: Open }) {
  return list.length ? (
    <div className="pt-stops">
      {list.map((stop) => (
        <StopLine key={stop.key} stop={stop} most={most} onList={onList} />
      ))}
    </div>
  ) : null;
}

function Bar({ value, base }: { value: number; base: number }) {
  const width = base > 0 ? Math.min(100, (value / base) * 100) : 0;
  return (
    <div className="pt-bar">
      <i style={{ width: `${width}%` }} />
      <b className="num" style={width < 14 ? { left: `calc(${width}% + 8px)` } : undefined}>{groupDigits(value)}</b>
    </div>
  );
}

const MOST = 'здесь теряется больше всего';

function Journey({ path, onList, phone }: Props) {
  const { steps, clicks, note } = path.journey;
  const base = steps[0]?.value ?? 0;
  const byTariff = steps[0]?.key === 'paid';
  const intro = (
    <>
      <h2 className="pt-title">Путь клиента</h2>
      <p className="pt-cap">{byTariff ? 'Клиенты, которые пришли за эти дни и купили выбранный тариф' : 'Клиенты, которые пришли за эти дни, и докуда они дошли к сегодняшнему дню'}</p>
      {clicks ? (
        <p className="pt-cap">
          По рекламным ссылкам перешли <b className="num">{groupDigits(clicks.clicks)}</b> раз, из них зарегистрировались <b className="num">{groupDigits(clicks.came)}</b>.
        </p>
      ) : null}
    </>
  );
  const notes = (
    <>
      {note ? <p className="pt-cap">{note}</p> : null}
      {path.ignored ? <p className="pt-cap">Посчитано {path.ignored}.</p> : null}
    </>
  );
  const share = (s: PathStep) => (s.share === undefined ? '' : percent(s.share));
  const from = (i: number) => {
    const value = steps[i - 1]?.passed;
    return value === undefined ? null : `${percent(value)} с прошлого шага`;
  };
  if (base === 0) {
    return (
      <section className={phone ? 'hp-card pt-card' : 'card pt-card'}>
        {intro}
        {notes}
        <p className="pt-empty">За эти дни никого нет.</p>
      </section>
    );
  }
  if (phone) {
    return (
      <section className="hp-card pt-card">
        {intro}
        {notes}
        {steps.map((s) => (
          <div key={s.key} className="pt-step">
            <div className="pt-step-head">
              <b>{s.title}</b>
              <span className="pt-cap num">
                {share(s)}
              </span>
            </div>
            {s.note ? <span className="pt-cap">{s.note}</span> : null}
            <Bar value={s.value} base={base} />
            <Stops list={s.stops} most={MOST} onList={onList} />
          </div>
        ))}
      </section>
    );
  }
  return (
    <section className="card pt-card">
      {intro}
      {notes}
      <table className="pt-table">
        <thead>
          <tr>
            <th scope="col" className="pt-c-step">
              Шаг
            </th>
            <th scope="col">Дошли</th>
            <th scope="col" className="r pt-c-share">
              {byTariff ? 'От купивших' : 'От пришедших'}
            </th>
            <th scope="col" className="pt-c-stop">
              Остановились на этом шаге
            </th>
          </tr>
        </thead>
        <tbody>
          {steps.map((s, i) => (
            <tr key={s.key}>
              <th scope="row">
                {s.title}
                {s.note ? <span className="pt-sub">{s.note}</span> : null}
              </th>
              <td>
                <Bar value={s.value} base={base} />
              </td>
              <td className="r num">
                {share(s)}
                {from(i) ? <span className="pt-sub">{from(i)}</span> : null}
              </td>
              <td className="pt-c-stop">
                {s.key === 'third' ? <span className="pt-sub">самые верные клиенты</span> : null}
                <Stops list={s.stops} most={MOST} onList={onList} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}

const MOST_LEFT = 'здесь бросают чаще всего';

function Cell({ rows, at, col }: { rows: PurchaseRow[]; at: number; col: number }) {
  const row = rows[at];
  if (!row) {
    return null;
  }
  const { share, low } = passed(rows, at, col);
  return (
    <>
      <b>{groupDigits(column(row, col))}</b>
      {share === null ? null : <span className={low ? 'pt-sub low' : 'pt-sub'}>{percent(share)}</span>}
    </>
  );
}

function Purchases({ path, onList, phone }: Props) {
  const [kind, setKind] = useState<'first' | 'again'>('first');
  const [col, setCol] = useState(0);
  const p = path.purchases;
  const rows = p[kind];
  const columns = ['Всего', ...p.channels];
  const since = sinceText(p, dayText);
  const empty = rows.every((r) => r.total === 0);
  const switcher = (
    <div className="segs pt-segs" role="group" aria-label="Какие покупки">
      {KINDS.map(([key, label]) => (
        <button key={key} type="button" aria-pressed={kind === key} onClick={() => setKind(key)}>
          {label}
        </button>
      ))}
    </div>
  );
  const nothing = <p className="pt-empty">{kind === 'first' ? 'За эти дни впервые никто не покупал.' : 'За эти дни никто не продлевал.'}</p>;
  if (phone) {
    return (
      <section className="hp-card pt-card">
        <h2 className="pt-title">Путь покупки</h2>
        {switcher}
        <div className="segs pt-segs" role="group" aria-label="Где покупали">
          {columns.map((title, i) => (
            <button key={title} type="button" aria-pressed={col === i} aria-label={title} onClick={() => setCol(i)}>
              {title === 'Мини-приложение' ? 'Мини' : title}
            </button>
          ))}
        </div>
        {since ? <p className="pt-cap">{since}</p> : null}
        {empty
          ? nothing
          : rows.map((r, i) => (
              <div key={r.key} className="pt-step">
                <div className="pt-step-head">
                  <b>{r.title}</b>
                  <span className="pt-buy num">
                    <Cell rows={rows} at={i} col={col} />
                  </span>
                </div>
                {r.stop && col === 0 ? <Stops list={[r.stop]} most={MOST_LEFT} onList={onList} /> : null}
              </div>
            ))}
      </section>
    );
  }
  return (
    <section className="card pt-card">
      <div className="pt-head">
        <h2 className="pt-title">Путь покупки</h2>
        {switcher}
      </div>
      <p className="pt-cap">Сколько клиентов дошло до каждого шага. Под числом — какая часть перешла с прошлого шага.</p>
      {since ? <p className="pt-cap">{since}</p> : null}
      {empty ? (
        nothing
      ) : (
        <table className="pt-table buy">
          <thead>
            <tr>
              <th scope="col" className="pt-c-step">
                Шаг
              </th>
              {columns.map((title) => (
                <th key={title} scope="col" className="r">
                  {title}
                </th>
              ))}
              <th scope="col" className="pt-c-stop">
                Бросили на этом шаге
              </th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r, i) => (
              <tr key={r.key}>
                <th scope="row">{r.title}</th>
                {columns.map((title, c) => (
                  <td key={title} className="r num">
                    <Cell rows={rows} at={i} col={c} />
                  </td>
                ))}
                <td className="pt-c-stop">{r.stop ? <Stops list={[r.stop]} most={MOST_LEFT} onList={onList} /> : null}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}

export function PathView(props: Props) {
  return (
    <div className={props.phone ? 'pt phone' : 'pt'}>
      <Journey {...props} />
      <Purchases {...props} />
    </div>
  );
}
