import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from 'react';
import { useNavigate } from 'react-router';
import { t, useLang } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { wordsOf } from './Highlights';
import { gestureOf, imageAhead, shownWhile, stepFrom, type Gesture, type Highlight, type HighlightTarget, type Loaded, type Spot } from './model';
import { holdHighlights } from './openState';

type Props = {
  list: Highlight[];
  start: number;
  target: (to: string) => HighlightTarget | null;
  onUrl?: (url: string) => void;
  onClose: () => void;
  frame?: (close: () => void, lit: boolean) => ReactNode;
};

type Touch = { id: number; x: number; y: number; at: number };

const CALM = '(prefers-reduced-motion: reduce)';

function useCalm(): boolean {
  const [calm, setCalm] = useState(() => window.matchMedia(CALM).matches);
  useEffect(() => {
    const query = window.matchMedia(CALM);
    const update = () => setCalm(query.matches);
    query.addEventListener('change', update);
    return () => query.removeEventListener('change', update);
  }, []);
  return calm;
}

function useAway(): boolean {
  const [away, setAway] = useState(() => document.hidden);
  useEffect(() => {
    const update = () => setAway(document.hidden);
    document.addEventListener('visibilitychange', update);
    return () => document.removeEventListener('visibilitychange', update);
  }, []);
  return away;
}

export function HighlightsViewer({ list, start, target, onUrl, onClose, frame }: Props) {
  const lang = useLang();
  const navigate = useNavigate();
  const dialog = useRef<HTMLDialogElement>(null);
  const card = useRef<HTMLDivElement>(null);
  const stage = useRef<HTMLDivElement>(null);
  const touch = useRef<Touch | null>(null);
  const lifted = useRef<Gesture>(null);
  const act = useRef<(gesture: Gesture) => void>(() => undefined);
  const wanted = useRef('');
  const [at, setAt] = useState<Spot>({ item: start, banner: 0 });
  const [round, setRound] = useState(0);
  const [ready, setReady] = useState<Loaded | null>(null);
  const [stopped, setStopped] = useState(false);
  const [held, setHeld] = useState(false);
  const calm = useCalm();
  const away = useAway();

  const item = list[at.item] ?? list[0]!;
  const spot = list[at.item] ? Math.min(at.banner, item.banners.length - 1) : 0;
  const banner = item.banners[spot]!;
  const title = wordsOf(item.title, lang);
  const total = item.banners.length;
  const loaded = ready?.banner.image === banner.image;
  const shown = shownWhile(banner, ready);
  const pictures = shown.image === banner.image ? [banner.image] : [shown.image, banner.image];
  const ahead = loaded ? imageAhead(list, { item: at.item, banner: spot }) : null;
  const running = loaded && !stopped && !held && !away && !calm;
  const button = shown.button;
  const label = button ? wordsOf(button.label, lang) : '';
  const goal = button && label ? target(button.to) : null;

  useLayoutEffect(() => {
    const box = dialog.current;
    if (!box) {
      return;
    }
    const back = document.activeElement;
    if (!box.open) {
      box.showModal();
    }
    box.focus();
    const release = holdHighlights();
    const still = (event: Event) => event.preventDefault();
    box.addEventListener('wheel', still, { passive: false });
    box.addEventListener('touchmove', still, { passive: false });
    stage.current?.addEventListener(
      'touchend',
      (event) => {
        event.preventDefault();
        const gesture = lifted.current;
        lifted.current = null;
        act.current(gesture);
      },
      { passive: false },
    );
    return () => {
      box.removeEventListener('wheel', still);
      box.removeEventListener('touchmove', still);
      release();
      box.close();
      if (back instanceof HTMLElement && back.isConnected) {
        back.focus({ preventScroll: true });
      }
    };
  }, []);

  useEffect(() => {
    if (ahead) {
      const image = new Image();
      image.src = ahead;
    }
  }, [ahead]);

  useLayoutEffect(() => {
    wanted.current = banner.image;
  }, [banner.image]);

  const settle = (image: string, ok: boolean) => {
    if (wanted.current === image) {
      setReady({ banner, ok });
    }
  };

  const onLoad = (image: string, picture: HTMLImageElement) => {
    const done = () => settle(image, true);
    picture.decode().then(done, done);
  };

  const go = (way: 'next' | 'back') => {
    const next = stepFrom(list, { item: at.item, banner: spot }, way);
    if (!next) {
      onClose();
      return;
    }
    setAt(next);
    setRound((n) => n + 1);
  };

  const follow = () => {
    if (!goal) {
      return;
    }
    onClose();
    if (goal.to) {
      navigate(goal.to);
      if (!goal.to.includes('#')) {
        window.scrollTo(0, 0);
      }
    } else if (goal.url && onUrl) {
      onUrl(goal.url);
    }
  };

  const onKey = (event: KeyboardEvent) => {
    if (event.altKey || event.ctrlKey || event.metaKey) {
      return;
    }
    if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
      event.preventDefault();
      go(event.key === 'ArrowRight' ? 'next' : 'back');
    } else if (event.key === ' ' && !(event.target instanceof Element && event.target.closest('button, a'))) {
      event.preventDefault();
      if (!event.repeat) {
        setStopped((value) => !value);
      }
    }
  };

  const shift = (dy: number) => card.current?.style.setProperty('--hv-shift', `${Math.max(0, dy)}px`);

  const letGo = () => {
    touch.current = null;
    setHeld(false);
    shift(0);
  };

  const perform = (gesture: Gesture) => {
    if (gesture === 'close') {
      onClose();
    } else if (gesture) {
      go(gesture);
    }
  };

  useLayoutEffect(() => {
    act.current = perform;
  });

  const onDown = (event: PointerEvent<HTMLDivElement>) => {
    if (touch.current || event.button !== 0) {
      return;
    }
    lifted.current = null;
    touch.current = { id: event.pointerId, x: event.clientX, y: event.clientY, at: event.timeStamp };
    event.currentTarget.setPointerCapture(event.pointerId);
    setHeld(true);
  };

  const onMove = (event: PointerEvent) => {
    const from = touch.current;
    if (from?.id === event.pointerId) {
      const dy = event.clientY - from.y;
      shift(dy > Math.abs(event.clientX - from.x) ? dy : 0);
    }
  };

  const onUp = (event: PointerEvent<HTMLDivElement>) => {
    const from = touch.current;
    if (from?.id !== event.pointerId) {
      return;
    }
    const box = event.currentTarget.getBoundingClientRect();
    const gesture = gestureOf({ dx: event.clientX - from.x, dy: event.clientY - from.y, ms: event.timeStamp - from.at, x: from.x - box.left, width: box.width });
    letGo();
    if (event.pointerType === 'touch') {
      lifted.current = gesture;
    } else {
      perform(gesture);
    }
  };

  return (
    <dialog
      ref={dialog}
      className={shown.lit ? 'hv lit' : 'hv'}
      aria-label={title}
      tabIndex={-1}
      onKeyDown={onKey}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
      onClick={(event) => {
        if (event.target === dialog.current) {
          onClose();
        }
      }}
    >
      <button type="button" className="hv-side back" aria-label={t('Назад')} disabled={at.item === 0 && spot === 0} onClick={() => go('back')}>
        <Icon name="chevron-right" size={24} />
      </button>
      <div className="hv-card" ref={card}>
        <div className="hv-stage" ref={stage} onPointerDown={onDown} onPointerMove={onMove} onPointerUp={onUp} onPointerCancel={letGo} onContextMenu={(event) => event.preventDefault()}>
          {ready?.ok ? <div className="hv-fill" style={{ backgroundImage: `url("${shown.image}")` }} /> : null}
          {pictures.map((image) => (
            <img
              key={image}
              src={image}
              alt={image === banner.image ? t('Баннер {n} из {total}', { n: spot + 1, total }) : ''}
              draggable={false}
              data-ready={ready?.ok && image === shown.image ? '' : undefined}
              onLoad={(event) => onLoad(image, event.currentTarget)}
              onError={() => settle(image, false)}
            />
          ))}
          {loaded && !ready.ok ? <p className="hv-fail">{t('Картинка не загрузилась')}</p> : null}
        </div>
        <div className="hv-top">
          <div className="hv-bars" aria-hidden="true">
            {item.banners.map((_, index) => (
              <span key={index === spot ? `now-${at.item}-${round}` : index} className={index < spot || (index === spot && calm) ? 'hv-bar full' : 'hv-bar'}>
                {index === spot && !calm ? <i style={{ animationDuration: `${item.seconds}s`, animationPlayState: running ? 'running' : 'paused' }} onAnimationEnd={() => go('next')} /> : null}
              </span>
            ))}
          </div>
          <div className="hv-head">
            <img src={item.cover} alt="" width={32} height={32} draggable={false} />
            <strong>{title}</strong>
            {calm ? null : (
              <button type="button" className="hv-icon hv-pause" aria-label={stopped ? t('Продолжить') : t('Пауза')} onClick={() => setStopped(!stopped)}>
                <svg width="20" height="20" viewBox="0 0 20 20" fill="currentColor" aria-hidden="true">
                  <path d={stopped ? 'M6 3.5v13l10.5-6.5z' : 'M4 3h4v14H4zM12 3h4v14h-4z'} />
                </svg>
              </button>
            )}
            <button type="button" className="hv-icon" aria-label={t('Закрыть')} onClick={onClose}>
              <Icon name="close" size={24} />
            </button>
          </div>
        </div>
        {goal ? (
          goal.url && !onUrl ? (
            <a className="hv-go" href={goal.url} target="_blank" rel="noreferrer" onClick={onClose}>
              {label}
            </a>
          ) : (
            <button type="button" className="hv-go" onClick={follow}>
              {label}
            </button>
          )
        ) : null}
      </div>
      <button type="button" className="hv-side" aria-label={t('Дальше')} onClick={() => go('next')}>
        <Icon name="chevron-right" size={24} />
      </button>
      {frame?.(onClose, shown.lit === true)}
    </dialog>
  );
}
