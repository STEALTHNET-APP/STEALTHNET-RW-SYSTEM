import { useCallback, useEffect, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { dateTime } from '../../lib/format';
import { reachStateText, type ReachNode, type ReachStatusData } from './reach';

export function ReachStatus({ version }: { version: number }) {
  const [data, setData] = useState<ReachStatusData | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setData(await api<ReachStatusData>('/api/admin/m/reach/status'));
      setError(null);
    } catch (err) {
      if (err instanceof ApiError && err.status === 403) {
        setData(null);
        setError(null);
        return;
      }
      setError(err instanceof ApiError ? err.message : 'Состояние проверки не загрузилось');
    }
  }, []);

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => void load(), 60_000);
    return () => window.clearInterval(timer);
  }, [load, version]);

  if (!data) {
    return error ? (
      <p className="err" role="alert">
        {error}
      </p>
    ) : null;
  }

  const { point } = data;
  const from = data.via === 'direct' ? 'с сервера панели' : `через ${data.proxy ?? 'прокси'}`;

  return (
    <section className="card md-form" aria-labelledby="rc-h">
      <h2 id="rc-h" className="section-title">
        Как ноды видны из России
      </h2>
      <p className="ai-line">
        {point.checked_at
          ? `Последняя проверка ${from}: ${dateTime(point.checked_at).toLowerCase()}. Дальше — раз в ${data.every} мин.`
          : 'Ещё не проверялось: первая проверка начнётся в течение минуты.'}
      </p>
      {point.problem ? (
        <p className="ai-line rc-problem" role="status">
          Проверка не прошла: {point.problem}
          {point.passed_at ? `. Последняя удачная — ${dateTime(point.passed_at).toLowerCase()}` : ''}
        </p>
      ) : null}
      {data.nodes.length ? (
        <ul className="rc-list">
          {data.nodes.map((node) => (
            <ReachRow key={node.uuid} node={node} limit={data.fails_to_block} />
          ))}
        </ul>
      ) : point.checked_at ? (
        <p className="ai-line muted">Нод для проверки нет.</p>
      ) : null}
    </section>
  );
}

function ReachRow({ node, limit }: { node: ReachNode; limit: number }) {
  const state = reachStateText(node, limit);
  return (
    <li className="rc-row">
      <span className="rc-name">{node.name}</span>
      <span className={`rc-state ${node.state}`}>{state}</span>
      {node.problem ? (
        <span className="rc-why">
          {node.problem}
          {node.target ? ` (${node.target})` : ''}
        </span>
      ) : null}
    </li>
  );
}
