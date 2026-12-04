import { useCallback, useEffect, useRef, type RefObject } from 'react';

const LINE = 40;
const SLOP = 6;

export type WheelLike = { deltaX: number; deltaY: number; deltaMode: number; shiftKey: boolean; ctrlKey: boolean };
export type RowBox = { scrollLeft: number; scrollWidth: number; clientWidth: number };

export function wheelStep(wheel: WheelLike, box: RowBox): number {
  if (wheel.ctrlKey || wheel.shiftKey || Math.abs(wheel.deltaX) >= Math.abs(wheel.deltaY)) {
    return 0;
  }
  const room = box.scrollWidth - box.clientWidth;
  if (room < 1) {
    return 0;
  }
  const unit = wheel.deltaMode === 1 ? LINE : wheel.deltaMode === 2 ? box.clientWidth : 1;
  const next = Math.min(room, Math.max(0, box.scrollLeft + wheel.deltaY * unit));
  const step = next - box.scrollLeft;
  return Math.abs(step) < 1 ? 0 : step;
}

export function mouseScroll(el: HTMLElement | null): (() => void) | undefined {
  if (!el) {
    return undefined;
  }
  let drag: { id: number; x: number; left: number; moved: boolean } | null = null;
  let swallow = false;
  let snap = '';
  let select = '';

  const settle = (id: number) => {
    el.style.scrollSnapType = snap;
    el.style.userSelect = select;
    if (el.hasPointerCapture(id)) {
      el.releasePointerCapture(id);
    }
  };
  const onWheel = (event: WheelEvent) => {
    const step = wheelStep(event, el);
    if (step !== 0) {
      event.preventDefault();
      el.scrollBy({ left: step });
    }
  };
  const onDown = (event: PointerEvent) => {
    if (event.pointerType !== 'mouse' || event.button !== 0 || el.scrollWidth - el.clientWidth < 1) {
      return;
    }
    drag = { id: event.pointerId, x: event.clientX, left: el.scrollLeft, moved: false };
  };
  const onMove = (event: PointerEvent) => {
    if (!drag || event.pointerId !== drag.id) {
      return;
    }
    const shift = event.clientX - drag.x;
    if (!drag.moved) {
      if (Math.abs(shift) <= SLOP) {
        return;
      }
      drag.moved = true;
      snap = el.style.scrollSnapType;
      select = el.style.userSelect;
      el.style.scrollSnapType = 'none';
      el.style.userSelect = 'none';
      el.setPointerCapture(drag.id);
    }
    event.preventDefault();
    el.scrollLeft = drag.left - shift;
  };
  const onUp = (event: PointerEvent) => {
    if (!drag || event.pointerId !== drag.id) {
      return;
    }
    const moved = drag.moved;
    drag = null;
    if (!moved) {
      return;
    }
    settle(event.pointerId);
    swallow = event.type === 'pointerup';
    if (swallow) {
      setTimeout(() => {
        swallow = false;
      }, 0);
    }
  };
  const onClick = (event: MouseEvent) => {
    if (swallow) {
      swallow = false;
      event.preventDefault();
      event.stopPropagation();
    }
  };
  const onDragStart = (event: DragEvent) => {
    if (drag) {
      event.preventDefault();
    }
  };

  el.addEventListener('wheel', onWheel, { passive: false });
  el.addEventListener('pointerdown', onDown);
  el.addEventListener('pointermove', onMove);
  el.addEventListener('pointerup', onUp);
  el.addEventListener('pointercancel', onUp);
  el.addEventListener('click', onClick, true);
  el.addEventListener('dragstart', onDragStart);
  return () => {
    if (drag?.moved) {
      settle(drag.id);
    }
    drag = null;
    el.removeEventListener('wheel', onWheel);
    el.removeEventListener('pointerdown', onDown);
    el.removeEventListener('pointermove', onMove);
    el.removeEventListener('pointerup', onUp);
    el.removeEventListener('pointercancel', onUp);
    el.removeEventListener('click', onClick, true);
    el.removeEventListener('dragstart', onDragStart);
  };
}

export function useScrollRow<T extends HTMLElement>(box: RefObject<T | null>): (el: T | null) => () => void {
  return useCallback(
    (el: T | null) => {
      box.current = el;
      const stop = mouseScroll(el);
      return () => {
        box.current = null;
        stop?.();
      };
    },
    [box],
  );
}

export function useShowPressed(box: RefObject<HTMLElement | null>, key: string): void {
  const first = useRef(true);
  useEffect(() => {
    const el = box.current;
    const item = el?.querySelector<HTMLElement>('[aria-pressed="true"]');
    if (!el || !item) {
      return;
    }
    const smooth = !first.current;
    first.current = false;
    if (el.scrollWidth <= el.clientWidth) {
      return;
    }
    const pad = parseFloat(getComputedStyle(el).paddingLeft) || 0;
    const left = item.offsetLeft - pad;
    const right = item.offsetLeft + item.offsetWidth + pad - el.clientWidth;
    const next = left < el.scrollLeft ? left : right > el.scrollLeft ? right : null;
    if (next !== null) {
      el.scrollTo({ left: next, behavior: smooth ? 'smooth' : 'auto' });
    }
  }, [box, key]);
}
