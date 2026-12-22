import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { servedThemeStyles, themeSheets } from './themeStyles.ts';

const page = (content) => ({ querySelector: () => (content === null ? null : { getAttribute: () => content }) });
const A = '/api/public/theme/0123456789abcdef.css';

test('стили темы берутся только со своего адреса', () => {
  assert.deepEqual(servedThemeStyles(page(`landing=${A} mini=${A}`)), { landing: A, mini: A });
  assert.deepEqual(servedThemeStyles(page(`pay=${A} cabinet=https://example.com/a.css connect=/api/public/theme/x.css`)), {});
  assert.deepEqual(servedThemeStyles(page(null)), {});
  assert.deepEqual(servedThemeStyles(null), {});
});

test('на шаге оплаты стили темы выключены, после него возвращаются', () => {
  const sheets = themeSheets();
  const first = { media: '' };
  const drop = sheets.add(first);
  assert.equal(first.media, 'all');
  const one = sheets.hold();
  const two = sheets.hold();
  assert.equal(first.media, 'not all');
  const late = { media: '' };
  sheets.add(late);
  assert.equal(late.media, 'not all');
  one();
  one();
  assert.equal(first.media, 'not all');
  two();
  assert.equal(first.media, 'all');
  assert.equal(late.media, 'all');
  drop();
  sheets.hold();
  assert.equal(first.media, 'all');
});

test('экраны с оплатой просят обычный вид', () => {
  const pays = ['cabinet/Pay', 'cabinet/TopUp', 'cabinet/Addons', 'cabinet/Gifts', 'mini/MiniPlans', 'mini/MiniTopUp', 'mini/MiniAddons', 'mini/MiniGifts'];
  for (const name of pays) {
    const text = readFileSync(new URL(`../${name}.tsx`, import.meta.url), 'utf8');
    assert.match(text, /\/checkout'|\/topup'/, name);
    assert.match(text, /\n {2}usePlainPay\(\);\n/, name);
  }
  const pay = readFileSync(new URL('../pay/PayPage.tsx', import.meta.url), 'utf8');
  assert.doesNotMatch(pay, /useThemeStyles/);
});
