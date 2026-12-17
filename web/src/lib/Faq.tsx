import { useCallback, useEffect, useState } from 'react';
import { api, ApiError } from './api';
import { t } from './i18n';
import { Icon } from './icons';
import { TgText } from './TgText';

export type FaqItem = { question: string; answer: string };

export function useFaq(): { items: FaqItem[] | null; error: string | null; load: () => void } {
  const [items, setItems] = useState<FaqItem[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const load = useCallback(() => {
    setError(null);
    api<{ items: FaqItem[] }>('/api/client/faq')
      .then((found) => setItems(found.items))
      .catch((err: unknown) => setError(err instanceof ApiError ? err.message : t('Вопросы не загрузились')));
  }, []);
  useEffect(load, [load]);
  return { items, error, load };
}

type ListProps = { items: FaqItem[]; prefix: 'cb' | 'mn'; onLink?: (href: string) => void };

export function FaqList({ items, prefix, onLink }: ListProps) {
  return (
    <>
      {items.map((item, index) => (
        <details key={index} className={`${prefix}-faq-item`}>
          <summary>
            <span>{item.question}</span>
            <Icon name="chevron-down" size={18} />
          </summary>
          <TgText html={item.answer} className={`${prefix}-faq-answer`} onLink={onLink} />
        </details>
      ))}
    </>
  );
}
