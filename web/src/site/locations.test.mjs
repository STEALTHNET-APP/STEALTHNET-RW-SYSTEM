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

const { DEFAULT_APPS, menuLinks, serverLines, serversLabel, serversWhere, visibleSections, withContent } = await import('./landingModel.ts');
const { trialPlaces } = await import('../cabinet/trial.ts');
const { demoOf } = await import('../cabinet/preview/demo.ts');

const offer = (id, name, countries) => ({
  category: { id: 1, name: 'Тарифы', sort: 0 },
  tariff: { id, name, description: null, devices: { included: 3, extra: null }, traffic: { limit_bytes: null, reset: 'no_reset' } },
  periods: [],
  countries,
});

const blocks = (apps) => [
  { kind: 'hero' },
  { kind: 'plans', on: true },
  { kind: 'servers', on: true, menu: 'Серверы', apps },
  { kind: 'footer' },
];

test('без локаций в каталоге строк про серверы нет', () => {
  assert.deepEqual(serverLines([offer(1, 'Стандарт', []), offer(2, 'Максимум', [])]), []);
  assert.equal(serversWhere([]), null);
  const shown = serverLines([offer(1, 'Стандарт', ['NL', 'DE']), offer(1, 'Стандарт', ['NL', 'DE'])]);
  assert.equal(shown.length, 1);
  assert.equal(shown[0].name, 'Стандарт');
  assert.ok(shown[0].text.length > 0);
  assert.equal(serversWhere(['NL']), 'серверы в Нидерландах');
});

test('блок серверов без локаций остаётся с приложениями, а пустой уходит из меню', () => {
  const lines = serverLines([offer(1, 'Стандарт', [])]);
  const withApps = withContent(blocks(null), lines);
  assert.ok(withApps.some((block) => block.kind === 'servers'));
  assert.ok(DEFAULT_APPS.length > 0);
  assert.deepEqual(menuLinks(withApps), [
    { label: 'Тарифы', href: '#plans' },
    { label: 'Серверы', href: '#servers' },
  ]);
  const empty = withContent(blocks([]), lines);
  assert.ok(!empty.some((block) => block.kind === 'servers'));
  assert.deepEqual(menuLinks(empty), [{ label: 'Тарифы', href: '#plans' }]);
  assert.ok(!visibleSections(empty).has('servers'));
  const listed = withContent(blocks([]), serverLines([offer(1, 'Стандарт', ['NL'])]));
  assert.ok(listed.some((block) => block.kind === 'servers'));
  assert.equal(serversLabel(false, true), 'Приложения');
  assert.equal(serversLabel(true, true), 'Серверы и приложения');
  assert.equal(serversLabel(true, false), 'Серверы');
});

test('у варианта пробного периода без локаций нет строки про серверы', () => {
  const choice = { id: 1, name: 'Европа', days: 3, devices: 1, traffic: { limit_bytes: null, reset: 'no_reset' }, countries: [] };
  assert.deepEqual(trialPlaces(choice), []);
  assert.deepEqual(trialPlaces({ ...choice, countries: ['XX'] }), []);
  assert.deepEqual(trialPlaces({ ...choice, countries: ['NL', 'XX', 'FI'] }), ['NL', 'FI']);
});

test('превью кабинета прячет страны, когда локации скрыты', async () => {
  const site = (locations) => ({
    brand_name: 'STEALTHNET',
    currency: 'USD',
    support_url: null,
    bot_username: null,
    appearance: { admin: 'side', admin_theme: 'dark', client: 'accent', client_theme: 'client' },
    client_access: { miniapp: true, site_login: true, devices: true, reissue: true, locations },
  });
  const view = async (locations) => demoOf(site(locations), 'ru', 'active').answer('/api/client/subscriptions/1', { method: 'GET' });
  assert.deepEqual((await view(true)).countries, ['NL', 'DE', 'FI']);
  assert.deepEqual((await view(false)).countries, []);
  const old = { ...site(true), client_access: { miniapp: true, site_login: true, devices: true, reissue: true } };
  const oldView = await demoOf(old, 'ru', 'active').answer('/api/client/subscriptions/1', { method: 'GET' });
  assert.deepEqual(oldView.countries, ['NL', 'DE', 'FI']);
});
