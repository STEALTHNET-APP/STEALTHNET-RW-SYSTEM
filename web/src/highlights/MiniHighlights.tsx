import { useEffect } from 'react';
import { useMini } from '../mini/MiniApp';
import { useLinkTarget, type Extras } from '../mini/sections';
import { openExternal, paintTelegram, webApp } from '../mini/telegram';
import { Highlights } from './Highlights';
import { highlightsIn, inTheme } from './model';

const DARK = '#0b0c0f';
const LIT = '#f1f3f7';

function TelegramFrame({ lit, onBack }: { lit: boolean; onBack: () => void }) {
  useEffect(() => {
    const app = webApp();
    if (!app) {
      return;
    }
    paintTelegram(app, lit ? LIT : DARK);
    return () => paintTelegram(app, getComputedStyle(document.querySelector('.mn') ?? document.documentElement).getPropertyValue('--bg').trim());
  }, [lit]);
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
  const { site, demo, theme } = useMini();
  const target = useLinkTarget(extras);
  return demo ? null : <Highlights list={inTheme(highlightsIn(site.highlights, 'miniapp'), theme)} target={target} onUrl={openExternal} frame={(close, lit) => <TelegramFrame lit={lit} onBack={close} />} />;
}
