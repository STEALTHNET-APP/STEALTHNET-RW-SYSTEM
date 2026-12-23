import { useEffect } from 'react';
import { useMini } from '../mini/MiniApp';
import { useLinkTarget, type Extras } from '../mini/sections';
import { openExternal, paintTelegram, webApp } from '../mini/telegram';
import { Highlights } from './Highlights';
import { highlightsIn } from './model';

const DARK = '#0b0c0f';

function TelegramFrame({ onBack }: { onBack: () => void }) {
  useEffect(() => {
    const app = webApp();
    if (!app) {
      return;
    }
    paintTelegram(app, DARK);
    return () => paintTelegram(app, getComputedStyle(document.querySelector('.mn') ?? document.documentElement).getPropertyValue('--bg').trim());
  }, []);
  useEffect(() => {
    const back = webApp()?.BackButton;
    if (!back) {
      return;
    }
    back.onClick(onBack);
    back.show();
    return () => {
      back.offClick(onBack);
      back.hide();
    };
  }, [onBack]);
  return null;
}

export function MiniHighlights({ extras }: { extras: Extras }) {
  const { site, demo } = useMini();
  const target = useLinkTarget(extras);
  return demo ? null : <Highlights list={highlightsIn(site.highlights, 'miniapp')} target={target} onUrl={openExternal} frame={(close) => <TelegramFrame onBack={close} />} />;
}
