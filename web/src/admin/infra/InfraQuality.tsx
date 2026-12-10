import { Fragment, useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { Flag } from '../../lib/Flag';
import { dayMonthNumeric, timeHM } from '../../lib/format';
import { useSession } from '../session';
import { failText } from './hosts';
import { InfraHead } from './InfraHead';
import {
  axisText,
  cellLabel,
  explain,
  headline,
  kindText,
  METRICS,
  metricText,
  noteOf,
  peopleText,
  placeText,
  shortNumber,
  skippedGroups,
  skippedText,
  SPANS,
  titleOf,
  worsePlaces,
  type Cell,
  type HourSeries,
  type Metric,
  type Operator,
  type QualityServer,
  type QualityView,
  type Span,
} from './quality';
import { Chart } from './ServerCharts';
import { ServersOff, useNodes } from './serversShared';
import '../form.css';
import '../analytics/analytics.css';
import './infra.css';
import './servers.css';
import './quality.css';

const BASE = '/api/admin/m/servers';
const PLACES_SHOWN = 5;

export function InfraQuality() {
  const { me } = useSession();
  return (me.modules ?? []).includes('servers') ? <QualityPage /> : <ServersOff current="quality" />;
}

function QualityPage() {
  const nodes = useNodes();
  const [span, setSpan] = useState<Span>('hours');
  const [view, setView] = useState<QualityView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    const load = () =>
      api<QualityView>(`${BASE}/quality?span=${span}`)
        .then((next) => {
          if (alive) {
            setView(next);
            setError(null);
          }
        })
        .catch((err) => alive && setError(failText(err, 'Замеры не загрузились')));
    void load();
    const timer = window.setInterval(() => void load(), 60_000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [span]);

  if (view && !view.on) {
    return <QualityOff />;
  }
  const country = (server: QualityServer) => nodes.find((n) => n.uuid === server.node)?.country ?? null;
  const places = view ? worsePlaces(view) : [];

  return (
    <div className="inf">
      <InfraHead current="quality" />
      <div className="qa-top">
        <div className="inf-col" style={{ gap: 6 }}>
          <p className="inf-summary" aria-live="polite">
            {error && !view ? error : headline(view)}
          </p>
          {places.slice(0, PLACES_SHOWN).map((place) => (
            <p key={`${place.server.id}:${place.operator.key}`} className="sv-alarm">
              <strong className={place.cell.worse[0]?.level === 'warn' ? 'qa-warn' : undefined}>{titleOf(place.operator, place.server)}</strong>: {placeText(place)}
            </p>
          ))}
          {error && view ? (
            <p className="err" role="alert">
              {error}
            </p>
          ) : null}
        </div>
        <div className="segs" role="group" aria-label="За какое время">
          {SPANS.map((s) => (
            <button key={s.key} type="button" aria-pressed={span === s.key} onClick={() => setSpan(s.key)}>
              {s.label}
            </button>
          ))}
        </div>
      </div>
      {view && !view.ready ? (
        <p className="qa-note">
          База сетей ещё не загрузилась, без неё панель не знает, какому оператору принадлежит адрес. Она скачивается сама.{view.problem ? ` Последняя попытка: ${view.problem}.` : ''}
        </p>
      ) : null}
      {view && view.operators.length > 0 ? (
        <Matrix view={view} span={span} country={country} open={open} onOpen={(key) => setOpen(open === key ? null : key)} />
      ) : view && (view.servers.length > 0 || view.skipped.length === 0) ? (
        <section className="inf-card">
          <p className="inf-empty sv-off">
            {view.servers.length > 0 ? (
              'Панель покажет таблицу, когда к серверам подключится хотя бы несколько клиентов.'
            ) : (
              <>
                Здесь появятся серверы с агентом.{' '}
                <Link className="link" to="/admin/infra/servers">
                  Открыть серверы
                </Link>
              </>
            )}
          </p>
        </section>
      ) : null}
      {view ? <Skipped view={view} /> : null}
      <p className="muted qa-foot">
        Цвет только там, где заметно хуже обычного для этого оператора на этом сервере. Прочерк значит, что подключений мало. Hysteria2 и другой UDP не измеряется. Если клиенты приходят через мост или CDN, агент видит не их, а
        адрес моста.
      </p>
    </div>
  );
}

function QualityOff() {
  return (
    <div className="inf">
      <InfraHead current="quality" />
      <section className="inf-card">
        <div className="inf-empty sv-off inf-col" style={{ gap: 10 }}>
          <p>Раздел показывает, с какой скоростью и потерями клиенты каждого оператора работают с вашими серверами, и замечает, когда становится хуже обычного.</p>
          <p>Для этого агент раз в минуту смотрит подключения к портам VPN. Полные адреса клиентов с сервера не уходят, а в панели хранятся только операторы.</p>
          <p>
            <Link className="link" to="/admin/modules/servers">
              Включить в настройках модуля
            </Link>
          </p>
        </div>
      </section>
    </div>
  );
}

function Skipped({ view }: { view: QualityView }) {
  const groups = skippedGroups(view.skipped);
  if (groups.length === 0) {
    return null;
  }
  return (
    <ul className="qa-skipped">
      {groups.map(({ why, servers }) => (
        <li key={why}>
          {skippedText(why, servers.length > 1)}:{' '}
          {servers.map((server, i) => (
            <Fragment key={server.id}>
              {i > 0 ? ', ' : null}
              <Link className="link" to={`/admin/infra/servers?server=${server.id}`}>
                {server.name}
              </Link>
            </Fragment>
          ))}
        </li>
      ))}
    </ul>
  );
}

type MatrixProps = { view: QualityView; span: Span; country: (server: QualityServer) => string | null; open: string | null; onOpen: (key: string) => void };

function Matrix({ view, span, country, open, onOpen }: MatrixProps) {
  return (
    <section className="inf-card" aria-label="Качество связи по серверам и операторам">
      <div className="inf-scroll qa-scroll">
        <table className="qa">
          <caption>
            <span>Скорость скачивания у клиентов, Мбит/с</span>
          </caption>
          <thead>
            <tr>
              <th scope="col" className="qa-node">
                Сервер
              </th>
              {view.operators.map((operator) => (
                <th key={operator.key} scope="col">
                  {operator.name}
                  <span className="inf-sub">{kindText(operator)}</span>
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {view.servers.map((server) => {
              const flag = country(server);
              const index = view.operators.findIndex((operator) => open === `${server.id}:${operator.key}`);
              return (
                <Fragment key={server.id}>
                  <tr>
                    <th scope="row" className="qa-node">
                      <Link className="qa-name" to={`/admin/infra/servers?server=${server.id}`}>
                        {flag ? <Flag code={flag} /> : null}
                        {server.name}
                      </Link>
                      {server.state === 'ok' ? null : <span className="inf-sub">{server.state === 'lost' ? 'не на связи' : 'ждём замеров'}</span>}
                    </th>
                    {view.operators.map((operator, i) => (
                      <CellView key={operator.key} server={server} operator={operator} cell={server.cells[i] ?? null} open={index === i} onOpen={() => onOpen(`${server.id}:${operator.key}`)} />
                    ))}
                  </tr>
                  {index >= 0 && server.cells[index] ? (
                    <tr>
                      <td colSpan={view.operators.length + 1} className="qa-more">
                        <Pair key={open} view={view} server={server} index={index} span={span} />
                      </td>
                    </tr>
                  ) : null}
                </Fragment>
              );
            })}
          </tbody>
        </table>
      </div>
    </section>
  );
}

function CellView({ server, operator, cell, open, onOpen }: { server: QualityServer; operator: Operator; cell: Cell | null; open: boolean; onOpen: () => void }) {
  if (!cell) {
    return (
      <td>
        <span className="qa-none">—</span>
      </td>
    );
  }
  const note = noteOf(cell);
  const level = cell.worse[0]?.level ?? '';
  return (
    <td>
      <button type="button" className={`qa-c num ${level}${open ? ' open' : ''}`} aria-expanded={open} aria-label={cellLabel(server, operator, cell)} onClick={onOpen}>
        {cell.now.speed !== null || !note ? (cell.now.speed === null ? '—' : shortNumber(cell.now.speed)) : null}
        {note ? <span>{note}</span> : null}
      </button>
    </td>
  );
}

function Pair({ view, server, index, span }: { view: QualityView; server: QualityServer; index: number; span: Span }) {
  const operator = view.operators[index];
  const cell = server.cells[index];
  const [metric, setMetric] = useState<Metric>(cell?.worse[0]?.reason ?? 'speed');
  const [hours, setHours] = useState<HourSeries | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [hover, setHover] = useState<number | null>(null);
  const key = operator?.key ?? '';

  useEffect(() => {
    let alive = true;
    setHours(null);
    api<HourSeries>(`${BASE}/quality/${server.id}?span=${span}&operator=${encodeURIComponent(key)}`)
      .then((next) => {
        if (alive) {
          setHours(next);
          setProblem(null);
        }
      })
      .catch((err) => alive && setProblem(failText(err, 'График не загрузился')));
    return () => {
      alive = false;
    };
  }, [server.id, key, span]);

  if (!operator || !cell) {
    return null;
  }
  const times = SPANS.find((s) => s.key === span);
  const chosen = METRICS.find((m) => m.key === metric);
  const values = hours?.[metric] ?? [];
  const moment = hours && hover !== null ? new Date(Date.parse(hours.from) + Math.min(hover, values.length - 1) * hours.step * 1000).toISOString() : null;
  const whole = `${chosen?.chart} ${times?.chart}`;
  return (
    <div className="qa-pair">
      <div className="inf-col" style={{ gap: 12 }}>
        <div>
          <h2 className="inf-h2">{titleOf(operator, server)}</h2>
          <p className="muted">{explain(view, server, index)}</p>
        </div>
        <table className="qa-facts">
          <thead>
            <tr>
              <td />
              <th scope="col">{times?.column}</th>
              <th scope="col">обычно</th>
            </tr>
          </thead>
          <tbody>
            {METRICS.map(({ key: name, row }) => {
              const level = cell.worse.find((w) => w.reason === name)?.level;
              return (
                <tr key={name}>
                  <th scope="row">{row}</th>
                  <td className={`num${level ? ` qa-${level}` : ''}`}>{metricText(name, cell.now[name])}</td>
                  <td className="num muted">{metricText(name, cell.usual?.[name] ?? null)}</td>
                </tr>
              );
            })}
            <tr>
              <th scope="row">Клиентов одновременно</th>
              <td className="num">{peopleText(cell.people)}</td>
              <td />
            </tr>
          </tbody>
        </table>
      </div>
      <div className="inf-col qa-graph">
        <div className="segs small" role="group" aria-label="Что показать на графике">
          {METRICS.map((m) => (
            <button key={m.key} type="button" aria-pressed={metric === m.key} onClick={() => setMetric(m.key)}>
              {m.label}
            </button>
          ))}
        </div>
        {problem ? (
          <p className="err" role="alert">
            {problem}
          </p>
        ) : hours && chosen && times ? (
          <Chart
            title={moment ? `${chosen.chart} · ${span === 'week' ? `${dayMonthNumeric(moment)} ` : ''}${timeHM(moment)}` : whole}
            label={whole}
            series={[{ label: 'по часам', values, kind: 'main' }]}
            show={(v) => metricText(metric, v)}
            axis={(v) => axisText(metric, v)}
            least={metric === 'stuck' || metric === 'loss' ? 4 : 1}
            usual={cell.usual?.[metric] ?? null}
            frame={{ from: hours.from, step: hours.step, length: values.length, spans: [] }}
            hover={hover}
            onHover={setHover}
          />
        ) : (
          <p className="muted qa-wait">Загружаем график…</p>
        )}
      </div>
    </div>
  );
}
