import { registerHooks } from 'node:module';
import { test } from 'node:test';
import assert from 'node:assert/strict';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { backTarget } = await import('./back.ts');

test('на главном экране мини-приложения кнопки «Назад» нет', () => {
  assert.equal(backTarget('/app'), null);
  assert.equal(backTarget('/app/'), null);
  assert.equal(backTarget('/cabinet'), null);
});

test('с вложенного экрана назад ведёт на родительский', () => {
  assert.equal(backTarget('/app/plans'), '/app');
  assert.equal(backTarget('/app/profile/email'), '/app/profile');
  assert.equal(backTarget('/app/support/12'), '/app/support');
  assert.equal(backTarget('/app/support/12/'), '/app/support');
  assert.equal(backTarget('/app/m/game'), '/app');
  assert.equal(backTarget('/app/m/game', '?from=profile'), '/app/profile');
  assert.equal(backTarget('/app/m/game', '?from=https://example.com'), '/app');
});

test('с выбора тарифа назад ведёт к вопросу, а с вопроса на главную', () => {
  assert.equal(backTarget('/app/plans', '?ask=renew&sub=7'), '/app/plans?ask=renew');
  assert.equal(backTarget('/app/plans/', '?ask=renew'), '/app/plans');
  assert.equal(backTarget('/app/plans', '?ask=new'), '/app/plans');
  assert.equal(backTarget('/app/plans', ''), '/app');
  assert.equal(backTarget('/app/plans', '?sub=7'), '/app');
  assert.equal(backTarget('/app/profile/email', '?ask=new'), '/app/profile');
});
