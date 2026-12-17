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

const { consentDevice, consentPlace } = await import('./consentModel.ts');

const record = (extra = {}) => ({ at: '2026-01-05T10:00:00Z', channel: 'site', current: true, documents: [], ip: null, user_agent: null, ...extra });

test('место согласия названо словами', () => {
  assert.equal(consentPlace('site'), 'на сайте');
  assert.equal(consentPlace('miniapp'), 'в мини-приложении');
  assert.equal(consentPlace('bot'), 'в боте');
  assert.equal(consentPlace('terminal'), 'в другом месте');
});

test('адрес и браузер показаны, только если они известны', () => {
  assert.equal(consentDevice(record({ channel: 'bot' })), null);
  assert.equal(consentDevice(record({ ip: '203.0.113.7' })), 'IP 203.0.113.7');
  assert.equal(
    consentDevice(record({ ip: '203.0.113.7', user_agent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1' })),
    'IP 203.0.113.7 · Safari 18.2, iOS 18.2',
  );
});
