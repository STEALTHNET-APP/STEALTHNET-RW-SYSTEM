import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from 'react';
import { personTitle } from '../client/referralModel';
import { canOpen, fit, freeArea, keepPlace, labels, nearest, reveal, shownKids, spread, zoomAt, type Net, type NetNode, type Placed, type Plan, type Size, type View } from './layout';
import { shortName, tipLines } from './words';

const TAP = 6;
const READABLE = 0.62;

let ruler: CanvasRenderingContext2D | null | undefined;

function measure(text: string, bold: boolean): number {
  if (ruler === undefined) {
    ruler = document.createElement('canvas').getContext('2d');
  }
  if (!ruler) {
    return text.length * 8;
  }
  ruler.font = `${bold ? 700 : 500} 13px ${getComputedStyle(document.body).fontFamily}`;
  return ruler.measureText(text).width + 4;
}

type DrawProps = { net: Net; plan: Plan; scale: number; selected: string | null; hover: string | null; busy: number | null };

const Drawing = memo(function Drawing({ net, plan, scale, selected, hover, busy }: DrawProps) {
  const always = useMemo(() => new Set(selected ? [selected] : []), [selected]);
  const names = useMemo(() => {
    const wide = new Map<string, number>();
    const text = new Map<string, string>();
    for (const item of plan.items) {
      const node = item.more === 0 ? net.nodes.get(item.id) : undefined;
      if (node) {
        const name = shortName(node);
        text.set(item.key, name);
        wide.set(item.key, measure(name, item.depth < 2));
      }
    }
    return { wide, text };
  }, [net, plan]);
  const placed = useMemo(() => labels(plan.items, scale, (item) => names.wide.get(item.key) ?? 0, always), [plan, scale, names, always]);
  const crowds = useMemo(() => {
    const found = new Map<string, number>();
    for (const item of plan.items) {
      if (item.from) {
        const key = `${item.from.x}:${item.from.y}`;
        found.set(key, (found.get(key) ?? 0) + 1);
      }
    }
    return found;
  }, [plan]);
  const depth = useMemo(() => new Map(plan.items.map((item) => [item.key, item.depth])), [plan]);
  return (
    <>
      {plan.rings.map((ring) => (
        <circle key={ring} r={ring * scale} className="net-ring" />
      ))}
      {plan.items.map((item) =>
        item.from ? (
          <line key={`l-${item.key}`} x1={item.from.x * scale} y1={item.from.y * scale} x2={item.x * scale} y2={item.y * scale} className={item.more ? 'net-line more' : (crowds.get(`${item.from.x}:${item.from.y}`) ?? 0) > 60 ? 'net-line thin' : 'net-line'} />
        ) : null,
      )}
      {plan.items.map((item) => {
        const x = item.x * scale;
        const y = item.y * scale;
        const r = Math.max(item.r * scale, 2);
        if (item.more > 0) {
          const text = `+${item.more}`;
          return (
            <g key={item.key} data-key={item.key} className={hover === item.key ? 'net-more on' : 'net-more'}>
              <circle cx={x} cy={y} r={r} />
              {r > 8 ? (
                <text x={x} y={y} fontSize={Math.min(12, (r * 2.1) / Math.max(2, text.length * 0.62))} className="net-num">
                  {busy === item.id ? '…' : text}
                </text>
              ) : null}
            </g>
          );
        }
        const node = net.nodes.get(item.id) as NetNode;
        const closed = canOpen(net, item.id);
        return (
          <g key={item.key} data-key={item.key} className={`net-node ${node.deleted ? 'empty' : node.state}`}>
            {closed && r > 4 ? <circle cx={x} cy={y} r={r + 3.5} className="net-closed" /> : null}
            {selected === item.key || hover === item.key ? <circle cx={x} cy={y} r={r + (closed ? 7 : 5)} className={selected === item.key ? 'net-halo' : 'net-halo soft'} /> : null}
            <circle cx={x} cy={y} r={r} className="net-dot" />
            {node.invited > 0 && r > 8 ? (
              <text x={x} y={y} fontSize={Math.min(item.depth ? 13 : 19, (r * 2) / Math.max(1.6, String(node.invited).length * 0.72))} className="net-num">
                {busy === item.id ? '…' : node.invited}
              </text>
            ) : null}
          </g>
        );
      })}
      {placed.map((label) => (
        <text
          key={`t-${label.key}`}
          data-key={label.key}
          x={label.x}
          y={label.y}
          textAnchor={label.anchor}
          className={label.key === selected ? 'net-name on' : (depth.get(label.key) ?? 2) < 2 ? 'net-name strong' : 'net-name'}
        >
          {names.text.get(label.key)}
        </text>
      ))}
    </>
  );
});

type Props = {
  net: Net;
  plan: Plan;
  selected: number | null;
  busy: number | null;
  phone: boolean;
  anchor: Placed[] | null;
  onAnchored: () => void;
  onPick: (item: Placed | null) => void;
  card: ReactNode;
};

export function NetworkMap({ net, plan, selected, busy, phone, anchor, onAnchored, onPick, card }: Props) {
  const box = useRef<HTMLDivElement | null>(null);
  const cardBox = useRef<HTMLDivElement | null>(null);
  const [size, setSize] = useState<Size>({ width: 0, height: 0 });
  const [view, setView] = useState<View | null>(null);
  const [hover, setHover] = useState<string | null>(null);
  const touches = useRef(new Map<number, { x: number; y: number }>());
  const start = useRef<{ x: number; y: number; moved: boolean; key: string | null } | null>(null);
  const shown = useRef<{ root: number; size: Size } | null>(null);
  const planRef = useRef(plan);
  planRef.current = plan;
  const netRef = useRef(net);
  netRef.current = net;
  const hasCard = card !== null;

  const home = useCallback(
    (whole: boolean): View => {
      const free = !phone && size.width > 860 ? { width: size.width - 300, height: size.height } : size;
      return fit(planRef.current.bounds, free, whole ? 0 : phone ? READABLE : 0.5);
    },
    [size, phone],
  );

  useLayoutEffect(() => {
    const el = box.current;
    if (!el) {
      return;
    }
    const read = () => setSize((old) => (old.width === el.clientWidth && old.height === el.clientHeight ? old : { width: el.clientWidth, height: el.clientHeight }));
    read();
    const watch = new ResizeObserver(read);
    watch.observe(el);
    return () => watch.disconnect();
  }, []);

  useLayoutEffect(() => {
    if (size.width === 0) {
      return;
    }
    const last = shown.current;
    shown.current = { root: net.root, size };
    if (last?.root === net.root) {
      setView((old) => old && { ...old, x: old.x + (size.width - last.size.width) / 2, y: old.y + (size.height - last.size.height) / 2 });
    } else {
      setView(home(false));
    }
  }, [net.root, home, size]);

  useLayoutEffect(() => {
    if (!anchor) {
      return;
    }
    setView((old) => old && keepPlace(old, anchor, plan.items));
    onAnchored();
  }, [plan, anchor, onAnchored]);

  useLayoutEffect(() => {
    if (selected === null || anchor || !hasCard) {
      return;
    }
    const found = selected === net.root ? null : spread(planRef.current, netRef.current, selected);
    const el = cardBox.current;
    if (found) {
      const free = freeArea(size, el ? { left: el.offsetLeft, top: el.offsetTop, right: el.offsetLeft + el.offsetWidth, bottom: el.offsetTop + el.offsetHeight } : null);
      setView((old) => old && reveal(old, [found.branch, found.item], free));
    }
  }, [selected, anchor, hasCard, size, plan, net.root]);

  useEffect(() => {
    const el = box.current;
    if (!el) {
      return;
    }
    const onWheel = (event: WheelEvent) => {
      if ((event.target as Element).closest('.net-card, .net-tools')) {
        return;
      }
      event.preventDefault();
      const at = el.getBoundingClientRect();
      const factor = Math.exp(-Math.max(-60, Math.min(60, event.deltaY)) * (event.ctrlKey ? 0.012 : 0.004));
      setView((old) => old && zoomAt(old, factor, event.clientX - at.left, event.clientY - at.top));
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, []);

  const point = (event: PointerEvent) => {
    const at = (box.current as HTMLDivElement).getBoundingClientRect();
    return { x: event.clientX - at.left, y: event.clientY - at.top };
  };

  const keyUnder = (event: PointerEvent) => (event.target as Element).closest('[data-key]')?.getAttribute('data-key') ?? null;

  const down = (event: PointerEvent<SVGSVGElement>) => {
    const key = keyUnder(event);
    event.currentTarget.setPointerCapture(event.pointerId);
    const at = point(event);
    touches.current.set(event.pointerId, at);
    start.current = touches.current.size === 1 ? { ...at, moved: false, key } : { ...at, moved: true, key };
    setHover(null);
  };

  const move = (event: PointerEvent<SVGSVGElement>) => {
    const at = point(event);
    const before = touches.current.get(event.pointerId);
    if (!before) {
      if (event.pointerType === 'mouse' && view) {
        setHover(nearest(plan.items, view, at.x, at.y, 5)?.key ?? keyUnder(event));
      }
      return;
    }
    const begin = start.current;
    if (begin && !begin.moved) {
      if (Math.hypot(at.x - begin.x, at.y - begin.y) < TAP) {
        return;
      }
      begin.moved = true;
    }
    const others = [...touches.current].filter(([id]) => id !== event.pointerId).map(([, spot]) => spot);
    touches.current.set(event.pointerId, at);
    const other = others[0];
    setView((old) => {
      if (!old) {
        return old;
      }
      if (!other) {
        return { ...old, x: old.x + at.x - before.x, y: old.y + at.y - before.y };
      }
      const was = Math.hypot(before.x - other.x, before.y - other.y);
      const now = Math.hypot(at.x - other.x, at.y - other.y);
      const shifted = { ...old, x: old.x + (at.x - before.x) / 2, y: old.y + (at.y - before.y) / 2 };
      return zoomAt(shifted, was > 8 ? now / was : 1, (at.x + other.x) / 2, (at.y + other.y) / 2);
    });
  };

  const up = (event: PointerEvent<SVGSVGElement>) => {
    touches.current.delete(event.pointerId);
    const begin = start.current;
    if (begin && !begin.moved && event.type === 'pointerup' && view) {
      const at = point(event);
      const close = nearest(plan.items, view, at.x, at.y, 4);
      const named = plan.items.find((item) => item.key === begin.key) ?? null;
      onPick(close ?? named ?? (event.pointerType === 'mouse' ? null : nearest(plan.items, view, at.x, at.y, 20)));
    }
    if (touches.current.size === 0) {
      start.current = null;
    }
  };

  const middle = (factor: number) => setView((old) => old && zoomAt(old, factor, size.width / 2, size.height / 2));

  const keys = (event: KeyboardEvent) => {
    const people = plan.items.filter((item) => item.more === 0);
    const now = plan.items.find((item) => item.key === `c-${selected ?? net.root}`);
    if (!now) {
      return;
    }
    const peers = people.filter((item) => item.depth === now.depth);
    const at = peers.indexOf(now);
    const go: Record<string, () => Placed | undefined> = {
      ArrowRight: () => peers[(at + 1) % peers.length],
      ArrowLeft: () => peers[(at - 1 + peers.length) % peers.length],
      ArrowDown: () => people.find((item) => item.id === shownKids(net, now.id)[0]),
      ArrowUp: () => people.find((item) => item.id === net.nodes.get(now.id)?.parent),
      Enter: () => now,
    };
    const next = go[event.key];
    if (next) {
      event.preventDefault();
      const found = next();
      if (found) {
        onPick(found);
      }
    } else if (event.key === '+' || event.key === '=') {
      middle(1.3);
    } else if (event.key === '-') {
      middle(1 / 1.3);
    } else if (event.key === 'Escape') {
      onPick(null);
    }
  };

  const over = hover ? plan.items.find((item) => item.key === hover) : undefined;
  const overNode = over ? net.nodes.get(over.id) : undefined;
  const tip = over && overNode && view ? { x: over.x * view.scale + view.x, y: over.y * view.scale + view.y, r: over.r * view.scale } : null;
  const picked = selected === null ? undefined : net.nodes.get(selected);

  return (
    <div className="net-map">
      <div className="net-tools">
        <button type="button" className="net-tool press" aria-label="Приблизить" onClick={() => middle(1.35)}>
          +
        </button>
        <button type="button" className="net-tool press" aria-label="Отдалить" onClick={() => middle(1 / 1.35)}>
          −
        </button>
        <button type="button" className="net-tool press" onClick={() => setView(home(true))}>
          Вся сеть
        </button>
        {phone ? <b className="net-root">{personTitle(net.nodes.get(net.root) as NetNode)}</b> : null}
      </div>
      <div ref={box} className="net-stage">
        <svg
          width={size.width}
          height={size.height}
          tabIndex={0}
          role="application"
          aria-label="Карта приглашений. Стрелки переводят к соседям, друзьям и пригласившему, плюс и минус меняют масштаб"
          className={hover ? 'net-svg hit' : 'net-svg'}
          onPointerDown={down}
          onPointerMove={move}
          onPointerUp={up}
          onPointerCancel={up}
          onPointerLeave={() => setHover(null)}
          onKeyDown={keys}
        >
          {view ? (
            <g transform={`translate(${view.x} ${view.y})`}>
              <Drawing net={net} plan={plan} scale={view.scale} selected={selected === null ? null : `c-${selected}`} hover={hover} busy={busy} />
            </g>
          ) : null}
        </svg>
        <span className="sr-only" role="status">
          {picked ? `${personTitle(picked)}: ${tipLines(picked).join(', ')}` : ''}
        </span>
        {tip && over && overNode ? (
          <div
            className="net-tip"
            style={{
              left: Math.max(110, Math.min(size.width - 110, tip.x)),
              top: tip.y - tip.r > 110 ? tip.y - tip.r - 12 : tip.y + tip.r + 12,
              transform: tip.y - tip.r > 110 ? 'translate(-50%, -100%)' : 'translate(-50%, 0)',
            }}
          >
            {over.more > 0 ? (
              <>
                <b>Ещё {over.more}</b>
                <span>Нажмите, чтобы показать друзей: {personTitle(overNode)}</span>
              </>
            ) : (
              <>
                <b>{personTitle(overNode)}</b>
                {tipLines(overNode).map((line) => (
                  <span key={line}>{line}</span>
                ))}
              </>
            )}
          </div>
        ) : null}
        {card ? (
          <div ref={cardBox} className="net-card">
            {card}
          </div>
        ) : null}
      </div>
    </div>
  );
}
