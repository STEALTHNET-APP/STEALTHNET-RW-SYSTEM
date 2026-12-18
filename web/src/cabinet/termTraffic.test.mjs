import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { periodGb, periodLimit, termsTraffic } = await import('./model.ts');

const GB = 1024 ** 3;
const plain = (text) => text.replace(/ /g, ' ');

test('объём срока: свой у срока, иначе общий у тарифа', () => {
  const offer = { tariff: { traffic: { limit_bytes: 100 * GB } }, periods: [{ traffic_limit_bytes: 50 * GB }, { traffic_limit_bytes: null }, {}] };
  assert.equal(termsTraffic(offer), true);
  assert.equal(plain(periodGb(offer, offer.periods[0])), '50 ГБ');
  assert.equal(plain(periodGb(offer, offer.periods[1])), '100 ГБ');
  assert.equal(periodLimit(offer, offer.periods[2]), 100 * GB);
  assert.equal(periodLimit(offer, null), 100 * GB);
  const open = { tariff: { traffic: { limit_bytes: null } }, periods: [{ traffic_limit_bytes: 20 * GB }, {}] };
  assert.equal(periodGb(open, open.periods[1]), 'без лимита');
  assert.equal(termsTraffic({ tariff: { traffic: { limit_bytes: 100 * GB } }, periods: [{}, { traffic_limit_bytes: null }] }), false);
  assert.equal(termsTraffic({ tariff: {}, periods: [] }), false);
  assert.equal(termsTraffic(null), false);
});
