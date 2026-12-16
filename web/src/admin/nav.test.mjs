import { registerHooks } from 'node:module';
import assert from 'node:assert/strict';
import { test } from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier === '../lib/icons') {
      return { url: 'data:text/javascript,export const isIconName = () => true;', shortCircuit: true };
    }
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { isCurrent, navItems } = await import('./nav.ts');
const me = (more = {}) => ({ admin: { role: 'owner' }, menu: [], ...more });
const all = () => true;

test('«На сайт» есть в меню, только когда сайт открыт', () => {
  const without = navItems(me(), all);
  assert.ok(!without.some((item) => item.key === 'site'));
  assert.deepEqual(navItems(me({ site_open: false }), all), without);
  const items = navItems(me({ site_open: true }), all);
  assert.deepEqual(items.slice(0, -1), without);
  const site = items.at(-1);
  assert.deepEqual([site.label, site.to, site.blank], ['На сайт', '/', true]);
});

test('«На сайт» не подсвечивается как открытый раздел', () => {
  const site = navItems(me({ site_open: true }), all).at(-1);
  for (const path of ['/', '/admin', '/admin/clients']) {
    assert.equal(isCurrent(site, path), false, path);
  }
});
