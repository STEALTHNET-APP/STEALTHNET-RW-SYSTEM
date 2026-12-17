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
const { asksFirst, buyStep } = await import('../buyAsk.ts');
const { PREVIEW_SCREENS, SCREEN_PATHS } = await import('./model.ts');

test('превью оплаты получает тарифы тем же запросом, что и страница', async () => {
  const { answer } = demoOf(DEFAULT_SITE, 'ru', 'active');
  for (const path of ['/api/client/catalog', '/api/client/catalog?step=opened']) {
    const catalog = await answer(path, { method: 'GET' });
    assert.ok(catalog.tariffs.length > 0, path);
  }
  await assert.rejects(answer('/api/client/catalogs', { method: 'GET' }));
});

test('тарифы после вопроса видны в превью у любого клиента', async () => {
  for (const state of ['new', 'active', 'ended']) {
    const { me, answer } = demoOf(DEFAULT_SITE, 'ru', state, true);
    const list = await answer('/api/client/subscriptions', { method: 'GET' });
    const catalog = await answer('/api/client/catalog', { method: 'GET' });
    const params = new URLSearchParams(SCREEN_PATHS.plans.split('?')[1]);
    const step = buyStep(me, list, catalog.tariffs, params, false);
    assert.equal(step.at, state === 'new' ? 'plain' : 'plans', state);
  }
  assert.deepEqual(Object.keys(SCREEN_PATHS).sort(), PREVIEW_SCREENS.filter((screen) => screen !== 'login').sort());
});

test('превью оплаты показывает вопрос, только когда настройка включена', async () => {
  const asked = async (state, asks) => {
    const { me, answer } = demoOf(DEFAULT_SITE, 'ru', state, asks);
    const list = await answer('/api/client/subscriptions', { method: 'GET' });
    const catalog = await answer('/api/client/catalog', { method: 'GET' });
    return asksFirst(me, list, catalog.tariffs);
  };
  assert.equal(await asked('active', true), true);
  assert.equal(await asked('ended', true), true);
  assert.equal(await asked('new', true), false);
  assert.equal(await asked('active', false), false);
  assert.ok(!('buy_ask' in demoOf(DEFAULT_SITE, 'ru', 'active').me));
});
