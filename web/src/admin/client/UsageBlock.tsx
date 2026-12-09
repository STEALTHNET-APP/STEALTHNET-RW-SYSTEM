import { useState } from 'react';
import { count, dateLong, traffic } from '../../lib/format';
import { barHeight, usageDay, usageRows, usageTotal, type Usage } from './usage';
import './usage.css';

const FIRST_NODES = 3;

export function UsageBlock({ usage }: { usage: Usage }) {
  const [day, setDay] = useState<number | null>(null);
  const [all, setAll] = useState(false);
  const max = Math.max(...usage.days);
  const last = usage.days.length - 1;
  const rows = usageRows(usage, day);
  const top = usage.days.indexOf(max);
  const shown = all ? rows : rows.slice(0, FIRST_NODES);
  const rest = rows.length - shown.length;
  return (
    <div className="cu">
      <div
        className="cu-bars"
        role="img"
        aria-label={`Трафик по дням, больше всего ${dateLong(usageDay(usage, top))}: ${traffic(max)}`}
        onPointerLeave={(event) => (event.pointerType === 'mouse' ? setDay(null) : undefined)}
      >
        {usage.days.map((bytes, index) => (
          <span
            key={index}
            className={`cu-day${index === day ? ' on' : ''}${index === last ? ' live' : ''}`}
            onPointerEnter={(event) => (event.pointerType === 'mouse' ? setDay(index) : undefined)}
            onPointerUp={(event) => (event.pointerType === 'mouse' ? undefined : setDay(index === day ? null : index))}
          >
            <span style={{ height: `${barHeight(bytes, max)}%` }} />
          </span>
        ))}
      </div>
      <div className="cu-axis">
        <span>{dateLong(usageDay(usage, 0))}</span>
        <span className="cu-now">{day === null ? null : `${dateLong(usageDay(usage, day))}: ${traffic(usageTotal(usage, day))}`}</span>
        <span>{dateLong(usageDay(usage, last))}</span>
      </div>
      <div className="cu-nodes">
        {shown.map((row) => (
          <div key={row.name} className="cu-node">
            <span className="cu-name">{row.name}</span>
            <span className="cu-share" aria-hidden="true">
              <span style={{ width: `${row.share}%` }} />
            </span>
            <span className="cu-sum">{traffic(row.bytes)}</span>
          </div>
        ))}
        {day !== null && rows.length === 0 ? <span className="muted">В этот день трафика не было</span> : null}
      </div>
      {rest > 0 || all ? (
        <button type="button" className="cu-more" onClick={() => setAll(!all)}>
          {all ? 'Свернуть' : `Ещё ${count(rest, 'нода', 'ноды', 'нод')}`}
        </button>
      ) : null}
    </div>
  );
}
