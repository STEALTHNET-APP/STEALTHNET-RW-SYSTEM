import { useLayoutEffect, useRef, useState } from 'react';
import { COPIES, tile, type Sector } from './roulette';

export type ReelLook = { prefix: string; tile: number; gap: number; edge: number };

export const MINI_REEL: ReelLook = { prefix: 'mr', tile: 96, gap: 10, edge: 10 };

type Props = { look: ReelLook; sectors: Sector[]; at: number; lit: number | null; moving: boolean; fast: boolean };

export function RouletteReel({ look, sectors, at, lit, moving, fast }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(343);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) {
      return;
    }
    const measure = () => setWidth(el.clientWidth);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  const p = look.prefix;
  const n = Math.max(sectors.length, 1);
  const shift = width / 2 - (look.edge + at * (look.tile + look.gap) + look.tile / 2);
  const tiles = Array.from({ length: n * COPIES }, (_, i) => i);
  return (
    <div ref={box} className={`${p}-reel`} aria-hidden="true">
      <span className={`${p}-mark top`} />
      <span className={`${p}-mark bottom`} />
      <div className={moving ? (fast ? `${p}-strip fast` : `${p}-strip moving`) : `${p}-strip`} style={{ transform: `translateX(${shift}px)` }}>
        {tiles.map((i) => {
          const s = sectors[i % n];
          if (!s) {
            return null;
          }
          const face = tile(s);
          const cls = [`${p}-tile`, face.empty ? 'empty' : '', face.long ? 'long' : '', lit === i ? 'lit' : ''].filter(Boolean).join(' ');
          return (
            <span key={i} className={cls}>
              <b>{face.big}</b>
              {face.small ? <span>{face.small}</span> : null}
            </span>
          );
        })}
      </div>
    </div>
  );
}
