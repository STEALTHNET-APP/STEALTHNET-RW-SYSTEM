import { useEffect, useLayoutEffect, useState } from 'react';
import { MemoryRouter, Route, Routes } from 'react-router';
import { setAnswer } from '../../lib/api';
import { servedThemeLogo, withThemeLogo } from '../../lib/themeLogo';
import { OpenPage } from '../../open/OpenPage';
import { PayPage } from '../../pay/PayPage';
import { demoAnswer } from './demo';
import { SCREEN_PREVIEW, type ScreenDraft } from './screenDraft';

const VISIT = '#k=demo&a=happ';
const KEPT = 'sn.open';

function keptVisit(): string | null {
  try {
    return window.sessionStorage.getItem(KEPT);
  } catch {
    return null;
  }
}

function restoreVisit(value: string | null): void {
  try {
    if (value === null) {
      window.sessionStorage.removeItem(KEPT);
    } else {
      window.sessionStorage.setItem(KEPT, value);
    }
  } catch {
    return;
  }
}

function DemoOpen() {
  const [before] = useState(() => {
    const kept = keptVisit();
    window.history.replaceState(null, '', VISIT);
    return kept;
  });
  useEffect(() => restoreVisit(before), [before]);
  return <OpenPage />;
}

export function ScreenPreview() {
  const [draft, setDraft] = useState<ScreenDraft | null>(null);
  const [shown, setShown] = useState<ScreenDraft | null>(null);

  useEffect(() => {
    const origin = window.location.origin;
    const onMessage = (event: MessageEvent) => {
      const data = event.data as ScreenDraft | null;
      if (event.origin === origin && event.source === window.parent && data?.type === SCREEN_PREVIEW.draft) {
        setDraft(data);
      }
    };
    window.addEventListener('message', onMessage);
    if (window.parent !== window) {
      window.parent.postMessage({ type: SCREEN_PREVIEW.ready }, origin);
    }
    return () => window.removeEventListener('message', onMessage);
  }, []);

  useLayoutEffect(() => {
    if (!draft) {
      return;
    }
    setAnswer(demoAnswer({ site: withThemeLogo(draft.site, servedThemeLogo(document)), theme: draft.theme }));
    setShown(draft);
    return () => setAnswer(null);
  }, [draft]);

  if (!shown) {
    return null;
  }
  return (
    <div onClickCapture={(event) => event.preventDefault()}>
      <MemoryRouter key={`${shown.screen}-${shown.theme}`} initialEntries={[shown.screen === 'pay' ? '/pay/demo' : '/open-app']}>
        <Routes>
          <Route path="/pay/:id" element={<PayPage />} />
          <Route path="/open-app" element={<DemoOpen />} />
        </Routes>
      </MemoryRouter>
    </div>
  );
}
