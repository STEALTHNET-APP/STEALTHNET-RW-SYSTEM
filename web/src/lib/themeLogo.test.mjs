import assert from 'node:assert/strict';
import { test } from 'node:test';
import { servedThemeLogo, withThemeLogo } from './themeLogo.ts';

const page = (content) => ({ querySelector: () => (content === null ? null : { getAttribute: () => content }) });

test('логотип темы берётся только со своего адреса', () => {
  const good = '/api/public/theme/0123456789abcdef.png';
  assert.equal(servedThemeLogo(page(good)), good);
  for (const bad of [null, '', 'https://example.com/a.png', '//example.com/a.png', '/api/public/theme/0123456789abcdef.svg', 'javascript:alert(1)']) {
    assert.equal(servedThemeLogo(page(bad)), null);
  }
  assert.equal(servedThemeLogo(null), null);
});

test('без темы сайт не меняется', () => {
  const site = { brand_name: 'A', logo_url: '/own.png' };
  assert.equal(withThemeLogo(site, null), site);
  assert.deepEqual(withThemeLogo(site, '/t.png'), { brand_name: 'A', logo_url: '/t.png' });
});
