import { useEffect, useRef } from 'react';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { usePlainPay } from '../lib/themeStyles';
import type { Site } from '../lib/types';
import { BuyForm } from './BuyForm';
import type { BuyPick } from './model';
import './buy.css';

export function BuyWindow({ site, pick, onClose }: { site: Site; pick: BuyPick; onClose: () => void }) {
  const box = useRef<HTMLDialogElement>(null);
  usePlainPay();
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
      className="by by-window"
      aria-labelledby="by-title"
      onClose={onClose}
      onMouseDown={(event) => {
        if (event.target === box.current) {
          box.current?.close();
        }
      }}
    >
      <div className="by-window-in">
        <div className="by-head">
          <h2 id="by-title">{t('Оформление подписки')}</h2>
          <button type="button" className="by-close" aria-label={t('Закрыть')} onClick={() => box.current?.close()}>
            <Icon name="close" size={22} />
          </button>
        </div>
        <BuyForm site={site} pick={pick} headingId="by-title" />
      </div>
    </dialog>
  );
}
