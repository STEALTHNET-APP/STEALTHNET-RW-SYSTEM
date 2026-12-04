import { registerHooks } from 'node:module';
import assert from 'node:assert/strict';
import { test } from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { mouseScroll, wheelStep } = await import('./scrollRow.ts');

class Row extends EventTarget {
  constructor({ scrollWidth = 600, clientWidth = 300, scrollLeft = 0 } = {}) {
    super();
    this.scrollWidth = scrollWidth;
    this.clientWidth = clientWidth;
    this.left = scrollLeft;
    this.style = { scrollSnapType: '', userSelect: '' };
    this.captured = new Set();
  }

  get scrollLeft() {
    return this.left;
  }

  set scrollLeft(value) {
    this.left = Math.min(this.scrollWidth - this.clientWidth, Math.max(0, value));
  }

  scrollBy({ left }) {
    this.scrollLeft = this.left + left;
  }

  setPointerCapture(id) {
    this.captured.add(id);
  }

  releasePointerCapture(id) {
    this.captured.delete(id);
  }

  hasPointerCapture(id) {
    return this.captured.has(id);
  }
}

const wheel = (over = {}) => ({ deltaX: 0, deltaY: 100, deltaMode: 0, shiftKey: false, ctrlKey: false, ...over });
const box = (over = {}) => ({ scrollLeft: 0, scrollWidth: 600, clientWidth: 300, ...over });
const pointer = (type, over = {}) => Object.assign(new Event(type, { cancelable: true }), { pointerType: 'mouse', button: 0, pointerId: 1, clientX: 0, ...over });
const wheelEvent = (over = {}) => Object.assign(new Event('wheel', { cancelable: true }), wheel(over));
const click = () => {
  const event = new Event('click', { cancelable: true });
  event.stopped = false;
  event.stopPropagation = () => {
    event.stopped = true;
  };
  return event;
};
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

test('a vertical wheel moves the row sideways', () => {
  assert.equal(wheelStep(wheel(), box()), 100);
  assert.equal(wheelStep(wheel({ deltaY: -100 }), box({ scrollLeft: 250 })), -100);
});

test('the wheel stops at the ends so the page can scroll on', () => {
  assert.equal(wheelStep(wheel(), box({ scrollLeft: 300 })), 0);
  assert.equal(wheelStep(wheel({ deltaY: -100 }), box()), 0);
  assert.equal(wheelStep(wheel(), box({ scrollLeft: 250 })), 50);
});

test('a row that fits leaves the wheel to the page', () => {
  assert.equal(wheelStep(wheel(), box({ scrollWidth: 300 })), 0);
});

test('sideways swipes, shift and pinch keep their own behaviour', () => {
  assert.equal(wheelStep(wheel({ deltaX: 120, deltaY: 30 }), box()), 0);
  assert.equal(wheelStep(wheel({ shiftKey: true }), box()), 0);
  assert.equal(wheelStep(wheel({ ctrlKey: true }), box()), 0);
});

test('line and page wheel steps are turned into pixels', () => {
  assert.equal(wheelStep(wheel({ deltaY: 3, deltaMode: 1 }), box()), 120);
  assert.equal(wheelStep(wheel({ deltaY: 1, deltaMode: 2 }), box({ clientWidth: 200, scrollWidth: 900 })), 200);
});

test('the wheel over the row scrolls it and keeps the page still', () => {
  const row = new Row();
  const stop = mouseScroll(row);
  const first = wheelEvent();
  row.dispatchEvent(first);
  assert.equal(row.scrollLeft, 100);
  assert.equal(first.defaultPrevented, true);
  row.scrollLeft = 300;
  const last = wheelEvent();
  row.dispatchEvent(last);
  assert.equal(last.defaultPrevented, false);
  stop();
});

test('dragging with the mouse scrolls the row and does not press the button under it', async () => {
  const row = new Row({ scrollLeft: 50 });
  row.style.scrollSnapType = 'x proximity';
  const stop = mouseScroll(row);
  row.dispatchEvent(pointer('pointerdown', { clientX: 200 }));
  row.dispatchEvent(pointer('pointermove', { clientX: 196 }));
  assert.equal(row.scrollLeft, 50);
  assert.equal(row.captured.size, 0);
  const move = pointer('pointermove', { clientX: 120 });
  row.dispatchEvent(move);
  assert.equal(row.scrollLeft, 130);
  assert.equal(move.defaultPrevented, true);
  assert.equal(row.style.scrollSnapType, 'none');
  assert.equal(row.style.userSelect, 'none');
  assert.equal(row.captured.has(1), true);
  row.dispatchEvent(pointer('pointerup', { clientX: 120 }));
  assert.equal(row.style.scrollSnapType, 'x proximity');
  assert.equal(row.style.userSelect, '');
  assert.equal(row.captured.size, 0);
  const swallowed = click();
  row.dispatchEvent(swallowed);
  assert.equal(swallowed.defaultPrevented, true);
  assert.equal(swallowed.stopped, true);
  await tick();
  const next = click();
  row.dispatchEvent(next);
  assert.equal(next.defaultPrevented, false);
  stop();
});

test('a plain click goes through untouched', () => {
  const row = new Row();
  const stop = mouseScroll(row);
  row.dispatchEvent(pointer('pointerdown', { clientX: 200 }));
  row.dispatchEvent(pointer('pointermove', { clientX: 203 }));
  row.dispatchEvent(pointer('pointerup', { clientX: 203 }));
  const plain = click();
  row.dispatchEvent(plain);
  assert.equal(plain.defaultPrevented, false);
  assert.equal(plain.stopped, false);
  stop();
});

test('touch keeps the native scrolling', () => {
  const row = new Row();
  const stop = mouseScroll(row);
  row.dispatchEvent(pointer('pointerdown', { pointerType: 'touch', clientX: 200 }));
  const move = pointer('pointermove', { pointerType: 'touch', clientX: 100 });
  row.dispatchEvent(move);
  assert.equal(row.scrollLeft, 0);
  assert.equal(move.defaultPrevented, false);
  stop();
});

test('a row that fits is not dragged', () => {
  const row = new Row({ scrollWidth: 300 });
  const stop = mouseScroll(row);
  row.dispatchEvent(pointer('pointerdown', { clientX: 200 }));
  const move = pointer('pointermove', { clientX: 100 });
  row.dispatchEvent(move);
  assert.equal(move.defaultPrevented, false);
  assert.equal(row.style.userSelect, '');
  stop();
});

test('a cancelled drag puts the row back without eating the next click', () => {
  const row = new Row();
  const stop = mouseScroll(row);
  row.dispatchEvent(pointer('pointerdown', { clientX: 200 }));
  row.dispatchEvent(pointer('pointermove', { clientX: 150 }));
  row.dispatchEvent(pointer('pointercancel', { clientX: 150 }));
  assert.equal(row.style.scrollSnapType, '');
  const next = click();
  row.dispatchEvent(next);
  assert.equal(next.defaultPrevented, false);
  stop();
});

test('cleanup removes the handlers and restores a row left mid-drag', () => {
  const row = new Row();
  const stop = mouseScroll(row);
  row.dispatchEvent(pointer('pointerdown', { clientX: 200 }));
  row.dispatchEvent(pointer('pointermove', { clientX: 150 }));
  stop();
  assert.equal(row.style.scrollSnapType, '');
  assert.equal(row.style.userSelect, '');
  assert.equal(row.captured.size, 0);
  const later = wheelEvent();
  row.dispatchEvent(later);
  assert.equal(later.defaultPrevented, false);
});

test('no element, nothing to clean up', () => {
  assert.equal(mouseScroll(null), undefined);
});
