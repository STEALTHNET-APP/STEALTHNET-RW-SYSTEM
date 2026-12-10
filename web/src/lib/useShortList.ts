import { useState } from 'react';
import { shortList } from './shortList';

export function useShortList<T>(items: T[], short: boolean, urgent: (item: T) => boolean = () => false, least?: number) {
  const [whole, setWhole] = useState(false);
  const rows = short && !whole ? shortList(items, urgent, least) : items;
  return { rows, rest: items.length - rows.length, showAll: () => setWhole(true) };
}
