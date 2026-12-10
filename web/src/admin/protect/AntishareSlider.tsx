import type { CSSProperties } from 'react';

type Props = { value: number; onChange: (value: number) => void; min: number; max: number; label: string; disabled?: boolean };

export function AntishareSlider({ value, onChange, min, max, label, disabled }: Props) {
  return (
    <input
      type="range"
      className="as-range"
      min={min}
      max={max}
      step={5}
      value={value}
      onChange={(event) => onChange(Number(event.target.value))}
      style={{ '--as-k': max > min ? (value - min) / (max - min) : 0 } as CSSProperties}
      aria-label={label}
      aria-valuetext={`${value} из 100`}
      disabled={disabled}
    />
  );
}
