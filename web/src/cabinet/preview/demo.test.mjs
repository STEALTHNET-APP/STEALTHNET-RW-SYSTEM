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

const { demoOf } = await import('./demo.ts');
const { DEFAULT_SITE } = await import('../../lib/site.ts');

test('превью оплаты получает тарифы тем же запросом, что и страница', async () => {
  const { answer } = demoOf(DEFAULT_SITE, 'ru', 'active');
  for (const path of ['/api/client/catalog', '/api/client/catalog?step=opened']) {
    const catalog = await answer(path, { method: 'GET' });
    assert.ok(catalog.tariffs.length > 0, path);
  }
  await assert.rejects(answer('/api/client/catalogs', { method: 'GET' }));
});
