import { useRef, useState } from 'react';
import { ApiError } from '../../lib/api';
import './slots.css';

export type Slot<T> = {
  key: string;
  name: string;
  src: string | null;
  back: 'dark' | 'light' | 'plain';
  size?: string;
  required?: boolean;
  onChange: (next: T | null) => void;
};

type Props<T> = {
  slots: Slot<T>[];
  shape: 'wide' | 'tall' | 'round';
  what: string;
  types: string[];
  send: (file: File) => Promise<T>;
  disabled?: boolean;
};

export function PictureSlots<T>({ slots, shape, what, types, send, disabled = false }: Props<T>) {
  const input = useRef<HTMLInputElement>(null);
  const target = useRef<string | null>(null);
  const latest = useRef(slots);
  latest.current = slots;
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const locked = disabled || busy !== null;

  const pick = (key: string) => {
    target.current = key;
    input.current?.click();
  };

  const load = async (file: File | undefined) => {
    const key = target.current;
    if (!file || !key) {
      return;
    }
    setBusy(key);
    setError(null);
    try {
      const saved = await send(file);
      latest.current.find((slot) => slot.key === key)?.onChange(saved);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Картинка не загрузилась');
    } finally {
      setBusy(null);
    }
  };

  return (
    <>
      <div className={`psl ${shape}`}>
        {slots.map((slot) => {
          const label = `${slot.name}, ${what}`;
          return (
            <div key={slot.key} className="psl-one">
              <span className="psl-name">{slot.name}</span>
              <button type="button" className={`psl-box ${slot.src ? `on-${slot.back}` : 'none'}`} onClick={() => pick(slot.key)} disabled={locked} title={slot.src ? slot.size : undefined} aria-label={`${slot.src ? 'Заменить картинку' : 'Загрузить картинку'}: ${label}`}>
                {busy === slot.key ? 'Загружаем…' : slot.src ? <img src={slot.src} alt="" draggable={false} /> : 'Загрузить'}
              </button>
              {slot.src ? (
                <span className="psl-acts">
                  <button type="button" onClick={() => pick(slot.key)} disabled={locked} aria-hidden="true" tabIndex={-1}>
                    Заменить
                  </button>
                  {slot.required ? null : (
                    <button type="button" onClick={() => slot.onChange(null)} disabled={locked} aria-label={`Убрать картинку: ${label}`}>
                      Убрать
                    </button>
                  )}
                </span>
              ) : null}
            </div>
          );
        })}
        <input
          ref={input}
          type="file"
          accept={types.join(',')}
          hidden
          onChange={(e) => {
            const file = e.target.files?.[0];
            e.target.value = '';
            void load(file);
          }}
        />
      </div>
      {error ? (
        <span className="err" role="alert">
          {error}
        </span>
      ) : null}
    </>
  );
}
