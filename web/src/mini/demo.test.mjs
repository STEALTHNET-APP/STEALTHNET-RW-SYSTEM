import assert from 'node:assert/strict';
import { test } from 'node:test';
import { shownBanners } from './config.ts';
import { demoExtras } from './demo.ts';

const banner = { image: { tag: 'a', kind: 'png' }, to: 'carryover' };

function previewed(off) {
  const extras = demoExtras({ off, percent: 10, state: 'active' }, { bot_username: null }, 'RUB');
  return shownBanners([banner], 'active', 'ru', 'light', (to) => (to === 'carryover' && extras.carryover ? { to } : null)).length;
}

test('в превью баннер на перенос виден, пока модуль включён', () => {
  assert.equal(previewed([]), 1);
  assert.equal(previewed(['gifts', 'faq']), 1);
  assert.equal(previewed(['carryover']), 0);
});
