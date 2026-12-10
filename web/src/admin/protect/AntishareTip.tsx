import { useLayoutEffect, useRef } from 'react';
import { placed, type BarTip, type MomentTip } from './shareTip';

const EDGE = 8;

export type Anchor = { x: number; top: number; bottom: number };

type Props = { tip: BarTip | MomentTip; anchor: Anchor; phone: boolean; onClose: () => void };

function Bar({ title, sub, when, look, text }: BarTip) {
  return (
    <>
      <b>{title}</b>
      <span className="muted">{sub}</span>
      <span className="as-tip-when">{when}</span>
      <span className="as-tip-mean">
        <i className={`as-key ${look}`} />
        {text}
      </span>
    </>
  );
}

function Moment({ tip, phone }: { tip: MomentTip; phone: boolean }) {
  return (
    <>
      <b>{tip.title}</b>
      {tip.lanes.length ? (
        <ul>
          {tip.lanes.map((lane, index) => (
            <li key={index}>
              <span>{lane.name}</span>
              <span className="muted">{lane.sub}</span>
            </li>
          ))}
        </ul>
      ) : null}
      {tip.weak ? <span className="muted">{tip.weak}</span> : null}
      {tip.text ? (
        <span className={phone ? undefined : 'as-tip-mean'}>
          {phone ? null : <i className="as-key back" />}
          {tip.text}
        </span>
      ) : null}
      {tip.notes.map((note) => (
        <span key={note} className="muted">
          {note}
        </span>
      ))}
    </>
  );
}

export function AntishareTip({ tip, anchor, phone, onClose }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const moment = 'lanes' in tip;
  useLayoutEffect(() => {
    const node = ref.current;
    const origin = node?.offsetParent?.getBoundingClientRect();
    const card = node?.closest('.as-case, .as-pcase')?.getBoundingClientRect();
    if (!node || !origin || !card) {
      return;
    }
    const head = document.querySelector('.topbar, .ph-head')?.getBoundingClientRect().bottom ?? 0;
    const nav = document.querySelector('.pnav')?.getBoundingClientRect();
    const foot = nav?.height ? nav.top : window.innerHeight;
    const room = {
      left: card.left + EDGE - origin.left,
      right: card.right - EDGE - origin.left,
      top: Math.max(card.top, head) + EDGE - origin.top,
      bottom: Math.min(card.bottom, foot) - EDGE - origin.top,
    };
    const { left, top } = placed(anchor, { width: node.offsetWidth, height: node.offsetHeight }, room, moment, phone);
    node.style.left = `${left}px`;
    node.style.top = `${top}px`;
  });
  return (
    <div ref={ref} className="as-tip" aria-hidden="true" onClick={onClose}>
      {moment ? <Moment tip={tip} phone={phone} /> : <Bar {...tip} />}
    </div>
  );
}
