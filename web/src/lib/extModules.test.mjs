import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    try {
      return next(specifier, context);
    } catch (err) {
      if (specifier.startsWith('.')) {
        return next(`${specifier}.ts`, context);
      }
      throw err;
    }
  },
});

const { extIcon, extPath, withTelegram } = await import('./extModules.ts');

test('значок и адрес кнопки внешнего модуля', () => {
  assert.equal(extIcon('moon'), 'moon');
  assert.equal(extIcon('skull'), 'blocks');
  assert.equal(extPath('/cabinet', 'wolf-moons'), '/cabinet/m/wolf-moons');
});

test('в ссылку из Telegram уходят только версия и платформа, без данных входа', () => {
  const launch = { tgWebAppData: 'secret', tgWebAppVersion: '8.0', tgWebAppPlatform: 'ios' };
  assert.equal(
    withTelegram('https://shop.example/app/#launch=abc', launch, true),
    'https://shop.example/app/#launch=abc&tgWebAppVersion=8.0&tgWebAppPlatform=ios&tgWebAppFullscreen=1',
  );
  assert.equal(withTelegram('https://shop.example/app/', launch, false), 'https://shop.example/app/#tgWebAppVersion=8.0&tgWebAppPlatform=ios');
  assert.equal(withTelegram('https://shop.example/app/#launch=abc', {}, false), 'https://shop.example/app/#launch=abc');
});
