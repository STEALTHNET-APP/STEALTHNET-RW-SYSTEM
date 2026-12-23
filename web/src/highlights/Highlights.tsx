import { useCallback, useState, type ReactNode } from 'react';
import { t, useLang } from '../lib/i18n';
import type { Highlight, HighlightPhrase, HighlightTarget } from './model';
import { HighlightsViewer } from './HighlightsViewer';
import './highlights.css';

export type HighlightsProps = {
  list: Highlight[];
  target: (to: string) => HighlightTarget | null;
  onUrl?: (url: string) => void;
  frame?: (close: () => void) => ReactNode;
};

export function wordsOf(phrase: HighlightPhrase, lang: 'ru' | 'en'): string {
  return (lang === 'en' && phrase.en) || phrase.ru || '';
}

export function HighlightsRow({ list, onOpen }: { list: Highlight[]; onOpen: (index: number) => void }) {
  const lang = useLang();
  return (
    <section className="hl" aria-label={t('Актуальное')} data-part="highlights">
      {list.map((item, index) => (
        <button key={index} type="button" className="hl-item" aria-haspopup="dialog" title={wordsOf(item.title, lang)} onClick={() => onOpen(index)}>
          <span className="hl-ring">
            <img src={item.cover} alt="" width={62} height={62} decoding="async" draggable={false} />
          </span>
          <span className="hl-name">{wordsOf(item.title, lang)}</span>
        </button>
      ))}
    </section>
  );
}

export function Highlights({ list, target, onUrl, frame }: HighlightsProps) {
  const [open, setOpen] = useState<number | null>(null);
  const close = useCallback(() => setOpen(null), []);
  if (list.length === 0) {
    return null;
  }
  return (
    <>
      <HighlightsRow list={list} onOpen={setOpen} />
      {open !== null && open < list.length ? (
        <HighlightsViewer list={list} start={open} target={target} onUrl={onUrl} onClose={close}>
          {frame?.(close)}
        </HighlightsViewer>
      ) : null}
    </>
  );
}
