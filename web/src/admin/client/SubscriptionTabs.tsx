import { useRef } from 'react';
import { useScrollRow, useShowPressed } from '../../lib/scrollRow';

type Props = {
  tabs: ReadonlyArray<{ id: number }>;
  shown: number | null;
  onPick: (id: number) => void;
  phone?: boolean;
  disabled?: boolean;
};

export function SubscriptionTabs({ tabs, shown, onPick, phone = false, disabled = false }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const row = useScrollRow(box);
  useShowPressed(box, `${shown}:${tabs.length}`);
  if (tabs.length < 2) {
    return null;
  }
  return (
    <div ref={row} role="group" aria-label="Подписки клиента" className={phone ? 'segs pc-subtabs' : 'segs'} style={phone ? undefined : { alignSelf: 'flex-start' }}>
      {tabs.map((s, index) => (
        <button key={s.id} type="button" className={phone ? 'press' : undefined} aria-pressed={s.id === shown} onClick={() => onPick(s.id)} disabled={disabled}>
          Подписка {index + 1}
        </button>
      ))}
    </div>
  );
}
