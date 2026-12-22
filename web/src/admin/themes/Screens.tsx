import { useEffect, useMemo, useState } from 'react';
import { CABINET_PREVIEW } from '../../cabinet/preview/model';
import { api } from '../../lib/api';
import { useSite } from '../../lib/site';
import type { Theme } from '../../lib/theme';
import type { Site } from '../../lib/types';
import { MINI_PREVIEW } from '../../mini/config';
import { normalizeBlocks, PREVIEW_MESSAGES } from '../../site/landingModel';
import { CABINET_PLACES } from '../cabinet/places';
import { joinStyles, readTexts } from '../css/cssText';
import { MINI_PLACES } from '../miniapp/css';
import { canonical, fromView, type AdminView } from '../miniapp/model';
import { useSize } from '../miniapp/Preview';
import { CSS_PLACES } from '../pages/landingCss';
import { PreviewFail, usePreviewFrame } from '../previewFrame';
import { SCREENS, shownTheme, type ScreenKey, type ThemesView } from './model';
import { SCREEN_PREVIEW } from './screenDraft';

const DESKTOP = 1280;
const PHONE = 390;
const HEIGHTS = { wide: 270, narrow: 330, swipe: 440 } as const;

type Styled = { styles?: unknown };
type Pages = { landing: Styled & { blocks?: unknown }; cabinet: Styled; mini: AdminView };
type Frame = { path: string; ready: string; message: (theme: Theme) => unknown };

export type Sources = { pages: Pages; site: Site };

export function useSources(wanted: boolean): Sources | null {
  const site = useSite();
  const [pages, setPages] = useState<Pages | null>(null);
  useEffect(() => {
    if (!wanted) {
      return;
    }
    let alive = true;
    const load = <T,>(name: string, spare: T) => api<T>(`/api/admin/settings/${name}`).catch(() => spare);
    void Promise.all([load<Pages['landing']>('landing', {}), load<Styled>('cabinet', {}), load<AdminView>('miniapp', {})]).then(([landing, cabinet, mini]) => {
      if (alive) {
        setPages({ landing, cabinet, mini });
      }
    });
    return () => {
      alive = false;
    };
  }, [wanted]);
  return useMemo(() => (pages && site ? { pages, site } : null), [pages, site]);
}

function filled(css: unknown): boolean {
  return !!css && typeof css === 'object' && Object.values(css).some((text) => typeof text === 'string' && text.trim() !== '');
}

export function hasOwnCss({ pages }: Sources): boolean {
  return [pages.landing, pages.cabinet, pages.mini].some((page) => filled(page.styles));
}

function framesOf({ pages, site }: Sources): Record<ScreenKey, Frame> {
  const own = {
    landing: joinStyles(CSS_PLACES, readTexts(CSS_PLACES, pages.landing.styles)),
    cabinet: joinStyles(CABINET_PLACES, readTexts(CABINET_PLACES, pages.cabinet.styles)),
    mini: joinStyles(MINI_PLACES, readTexts(MINI_PLACES, pages.mini.styles)),
  };
  const { mini } = pages;
  const blocks = normalizeBlocks(pages.landing.blocks);
  const config = canonical(fromView(mini));
  const off = (mini.sections ?? []).filter((section) => section.off).map((section) => section.key);
  const plain = (screen: 'open' | 'pay'): Frame => ({
    path: '/admin/theme-preview',
    ready: SCREEN_PREVIEW.ready,
    message: (theme) => ({ type: SCREEN_PREVIEW.draft, screen, site, theme }),
  });
  return {
    landing: {
      path: '/admin/landing-preview',
      ready: PREVIEW_MESSAGES.ready,
      message: (theme) => ({ type: PREVIEW_MESSAGES.draft, blocks, theme, lang: 'ru', css: own.landing, focus: null }),
    },
    cabinet: {
      path: '/admin/cabinet-preview',
      ready: CABINET_PREVIEW.ready,
      message: (theme) => ({ type: CABINET_PREVIEW.draft, site: { ...site, cabinet: null }, css: own.cabinet, theme, lang: 'ru', state: 'active', screen: 'subscription', focus: null }),
    },
    mini: {
      path: '/admin/mini-preview',
      ready: MINI_PREVIEW.ready,
      message: (theme) => ({
        type: MINI_PREVIEW.draft,
        config,
        css: own.mini,
        theme,
        lang: 'ru',
        state: 'active',
        screen: 'home',
        off,
        percent: mini.friends_percent ?? 0,
        levels: mini.friends_levels ?? [],
        gift: mini.friends_gift ?? null,
        focus: null,
      }),
    },
    open: plain('open'),
    pay: plain('pay'),
  };
}

function Shot({ name, frame: source, theme, width: virtual, height }: { name: string; frame: Frame; theme: Theme; width: number; height: number }) {
  const [box, setBox] = useState<HTMLSpanElement | null>(null);
  const { width } = useSize(box);
  const scale = width > 0 ? width / virtual : 0;
  const { frame, ready, attempt, problem, retry, send } = usePreviewFrame(source.path, source.ready, scale > 0);
  useEffect(() => {
    if (ready) {
      send(source.message(theme));
    }
  }, [ready, send, source, theme]);
  return (
    <figure className="th-shot">
      <span ref={setBox} className="th-win" style={{ height }}>
        {scale > 0 ? (
          <iframe
            key={attempt}
            ref={frame}
            src={source.path}
            title={name}
            tabIndex={-1}
            scrolling="no"
            style={{ width: virtual, height: Math.ceil(height / scale), transform: `scale(${scale})` }}
          />
        ) : null}
        <PreviewFail problem={problem} onRetry={retry} />
      </span>
      <figcaption>{name}</figcaption>
    </figure>
  );
}

export function Screens({ view, fresh, theme, phone, sources }: { view: ThemesView; fresh: boolean; theme: Theme; phone: boolean; sources: Sources }) {
  const frames = useMemo(() => framesOf(sources), [sources]);
  const themed = useMemo(
    () => SCREENS.map(({ key, name }) => ({ key, name, frame: { ...frames[key], path: `${frames[key].path}?theme=${shownTheme(view, fresh, key)}` } })),
    [frames, view, fresh],
  );
  const shots = (wide: boolean) =>
    themed
      .filter(({ key }) => phone || (key === 'landing' || key === 'cabinet') === wide)
      .map(({ key, name, frame }) => (
        <Shot key={`${key} ${frame.path}`} name={name} frame={frame} theme={theme} width={wide ? DESKTOP : PHONE} height={phone ? HEIGHTS.swipe : wide ? HEIGHTS.wide : HEIGHTS.narrow} />
      ));
  if (phone) {
    return <div className="th-swipe">{shots(false)}</div>;
  }
  return (
    <>
      <div className="th-wide">{shots(true)}</div>
      <div className="th-narrow">{shots(false)}</div>
    </>
  );
}
