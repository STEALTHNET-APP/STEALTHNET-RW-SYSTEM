import { useEffect, useRef, type ReactNode } from 'react';
import './ownsub.css';

type Props = { label: string; sheet: boolean; busy?: boolean; onClose: () => void; children: ReactNode };

export function Window({ label, sheet, busy = false, onClose, children }: Props) {
  const box = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = box.current;
    if (dialog && !dialog.open) {
      dialog.showModal();
    }
    const before = document.body.style.overflow;
    document.body.style.overflow = 'hidden';
    return () => {
      document.body.style.overflow = before;
    };
  }, []);
  return (
    <dialog
      ref={box}
      className={sheet ? 'os-win sheet' : 'os-win'}
      aria-label={label}
      onClose={onClose}
      onCancel={(event) => {
        if (busy) {
          event.preventDefault();
        }
      }}
      onMouseDown={(event) => {
        if (event.target === box.current && !busy) {
          onClose();
        }
      }}
    >
      <div className="os-in">{children}</div>
    </dialog>
  );
}
