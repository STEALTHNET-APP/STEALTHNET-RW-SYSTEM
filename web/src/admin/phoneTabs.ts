import { useEffect, useRef } from 'react';
import { usePhone } from '../lib/media';
import { useScrollRow } from '../lib/scrollRow';

export function usePhoneTabs(key: string) {
  const phone = usePhone();
  const box = useRef<HTMLElement>(null);
  const row = useScrollRow<HTMLElement>(box);
  useEffect(() => {
    const el = box.current;
    const item = el?.querySelector<HTMLElement>('[aria-current="page"]');
    if (phone && el && item) {
      el.scrollLeft += item.getBoundingClientRect().left - el.getBoundingClientRect().left - (el.clientWidth - item.offsetWidth) / 2;
    }
  }, [phone, key]);
  return { phone, row };
}
