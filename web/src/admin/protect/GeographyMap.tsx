import { useMemo, useState } from 'react';
import { count } from '../../lib/format';
import { useWidth } from '../analytics/charts';
import { plan, placeName, shareText, type Country } from './geoModel';
import { LAND } from './geoLand';

const WIDTH = 880;
const TIP_ROOM = 70;
const FINGER = 12;

type Props = { countries: Country[]; clients: number; picked: string | null; onPick: (code: string) => void };

export function GeographyMap({ countries, clients, picked, onPick }: Props) {
  const [ref, width] = useWidth<HTMLDivElement>();
  const [over, setOver] = useState<string | null>(null);
  const { frame, unit, font, dots, labels } = useMemo(() => plan(countries, width || WIDTH), [countries, width]);
  const tip = dots.find((dot) => dot.code === (over ?? picked));
  const high = tip ? (tip.y - tip.r - frame.y) / unit : 0;
  const below = high < TIP_ROOM;
  return (
    <div ref={ref} className="geo-map">
      <svg viewBox={`${frame.x} ${frame.y} ${frame.width} ${frame.height}`} role="img" aria-label="Карта: в каких странах клиенты">
        <path d={LAND} className="geo-land" />
        {dots.map((dot) => (
          <circle key={dot.code} cx={dot.x} cy={dot.y} r={dot.r} strokeWidth={1.4 * unit} className={dot.code === tip?.code ? 'geo-dot on' : 'geo-dot'} />
        ))}
        {labels
          .filter((label) => label.inside || label.code !== tip?.code)
          .map((label) => (
            <text key={label.code} x={label.x} y={label.y} dy="0.35em" textAnchor={label.anchor} fontSize={font * unit} strokeWidth={3.6 * unit}>
              {label.text}
            </text>
          ))}
        {dots.map((dot) => (
          <circle
            key={dot.code}
            cx={dot.x}
            cy={dot.y}
            r={Math.max(dot.r, FINGER * unit)}
            className="geo-hit"
            onPointerEnter={() => setOver(dot.code)}
            onPointerLeave={() => setOver(null)}
            onClick={() => onPick(dot.code)}
          />
        ))}
      </svg>
      {tip ? (
        <div
          className={below ? 'geo-tip below' : 'geo-tip'}
          style={{
            left: `clamp(84px, ${((tip.x - frame.x) / frame.width) * 100}%, calc(100% - 84px))`,
            top: `${((tip.y + (below ? tip.r : -tip.r) - frame.y) / frame.height) * 100}%`,
          }}
        >
          <b>{placeName(tip.code)}</b>
          <span>
            {count(tip.clients, 'клиент', 'клиента', 'клиентов')}, {shareText(tip.clients, clients)}
          </span>
        </div>
      ) : null}
    </div>
  );
}
