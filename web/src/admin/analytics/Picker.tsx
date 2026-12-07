import { useEffect, useId, useRef, useState, type KeyboardEvent } from 'react';
import { Icon } from '../../lib/icons';
import { nextByLetter, step } from './pick';

export type Choice<T extends string> = [T, string];

type Props<T extends string> = {
  label: string;
  value: T;
  choices: Array<Choice<T>>;
  onChange: (value: T) => void;
};

export function Picker<T extends string>({ label, value, choices, onChange }: Props<T>) {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const box = useRef<HTMLDivElement | null>(null);
  const button = useRef<HTMLButtonElement | null>(null);
  const list = useRef<HTMLUListElement | null>(null);
  const id = useId();
  const at = Math.max(0, choices.findIndex(([v]) => v === value));
  const current = choices[at]?.[1] ?? '';

  useEffect(() => {
    if (!open) {
      return;
    }
    const click = (e: MouseEvent) => {
      if (box.current && !box.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    document.addEventListener('mousedown', click);
    return () => document.removeEventListener('mousedown', click);
  }, [open]);

  useEffect(() => {
    if (open) {
      list.current?.querySelector<HTMLElement>(`[data-i="${active}"]`)?.scrollIntoView({ block: 'nearest' });
    }
  }, [open, active]);

  const show = (i: number) => {
    setActive(i);
    setOpen(true);
  };
  const pick = (i: number) => {
    setOpen(false);
    button.current?.focus();
    const chosen = choices[i];
    if (chosen && chosen[0] !== value) {
      onChange(chosen[0]);
    }
  };
  const key = (e: KeyboardEvent<HTMLButtonElement>) => {
    if (e.altKey || e.ctrlKey || e.metaKey) {
      return;
    }
    const labels = choices.map(([, text]) => text);
    if (e.key.length === 1 && e.key !== ' ') {
      const found = nextByLetter(labels, open ? active : at, e.key);
      if (found !== null) {
        e.preventDefault();
        show(found);
      }
      return;
    }
    if (!open) {
      const start = step(e.key, at, choices.length, true);
      if (start !== null) {
        e.preventDefault();
        show(start);
      }
      return;
    }
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      setOpen(false);
      return;
    }
    if (e.key === 'Tab') {
      setOpen(false);
      return;
    }
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      pick(active);
      return;
    }
    const moved = step(e.key, active, choices.length, false);
    if (moved !== null) {
      e.preventDefault();
      setActive(moved);
    }
  };

  return (
    <div className="an-pick-box" ref={box}>
      <button
        ref={button}
        type="button"
        role="combobox"
        className="an-select an-pick hov"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? `${id}-list` : undefined}
        aria-activedescendant={open ? `${id}-${active}` : undefined}
        aria-labelledby={`${id}-label ${id}-value`}
        onClick={() => (open ? setOpen(false) : show(at))}
        onKeyDown={key}
      >
        <span id={`${id}-label`}>{label}</span>
        <span id={`${id}-value`} className="an-pick-value">
          {current}
        </span>
        <Icon name="chevron-down" size={15} stroke={2.2} />
      </button>
      {open ? (
        <ul id={`${id}-list`} ref={list} role="listbox" aria-labelledby={`${id}-label`} className="an-csv-menu an-pick-menu">
          {choices.map(([v, text], i) => (
            <li
              key={v}
              id={`${id}-${i}`}
              data-i={i}
              role="option"
              aria-selected={v === value}
              className={i === active ? 'on' : undefined}
              onMouseDown={(e) => e.preventDefault()}
              onMouseMove={() => {
                if (i !== active) {
                  setActive(i);
                }
              }}
              onClick={() => pick(i)}
            >
              <span>{text}</span>
              {v === value ? <Icon name="check" size={16} stroke={2.4} /> : null}
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
