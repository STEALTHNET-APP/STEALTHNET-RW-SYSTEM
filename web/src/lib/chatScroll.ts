import { useCallback, useLayoutEffect, useRef, type RefObject } from 'react';

const SLACK = 80;

export function nearEnd(bottom: number, viewport: number): boolean {
  return bottom <= viewport + SLACK;
}

export function useChatEnd(list: RefObject<HTMLElement | null>, end: RefObject<HTMLElement | null>, key: unknown, scope: unknown = null): () => void {
  const before = useRef<number | null>(null);
  const placed = useRef(false);
  const place = useRef(scope);

  const remember = useCallback(() => {
    const node = list.current;
    before.current = node ? node.getBoundingClientRect().bottom : null;
  }, [list]);

  useLayoutEffect(() => {
    const node = list.current;
    const was = before.current;
    before.current = null;
    if (place.current !== scope) {
      place.current = scope;
      placed.current = false;
    }
    if (!node) {
      return;
    }
    if (!placed.current) {
      placed.current = true;
      end.current?.scrollIntoView({ block: 'end' });
      return;
    }
    if (was !== null && nearEnd(was, window.innerHeight)) {
      const shift = node.getBoundingClientRect().bottom - was;
      if (shift > 0) {
        window.scrollBy(0, shift);
      }
    }
  }, [key, scope, list, end]);

  return remember;
}
