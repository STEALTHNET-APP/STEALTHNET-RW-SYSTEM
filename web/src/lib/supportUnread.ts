import { useCallback, useEffect, useRef, useState } from 'react';
import { api } from './api';
import { CLIENT_LIVE, useEvery, useLive, usePoke } from './live';
import { unreadTurns } from './unreadTurns';

const EVERY = 60_000;

export function useSupportUnread(on: boolean, page = ''): [number, (tickets: number) => void] {
  const [unread, show] = useState(0);
  const [turns] = useState(() => unreadTurns(show));
  const shown = useRef(page);

  const check = useCallback(() => {
    if (document.visibilityState === 'visible') {
      void turns.ask(async () => (await api<{ tickets: number }>('/api/client/support/unread')).tickets);
    }
  }, [turns]);

  const poke = usePoke(check, 400);
  const live = useLive(on ? CLIENT_LIVE : null, (event) => {
    if (event.type === 'resync' || event.changes.some((change) => change.kind === 'message' || change.kind === 'deleted')) {
      poke();
    }
  });
  useEvery(on && live !== 'live', EVERY, check);

  useEffect(() => {
    if (!on) {
      return;
    }
    return () => turns.drop();
  }, [on, turns]);

  useEffect(() => {
    if (shown.current === page) {
      return;
    }
    shown.current = page;
    if (on && live !== 'live') {
      check();
    }
  }, [on, page, check, live]);

  return [unread, turns.put];
}
