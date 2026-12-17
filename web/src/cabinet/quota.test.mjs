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

const { quotaMeter } = await import('./model.ts');
const { doneText, leftoverText, removalText, spentText } = await import('./extras.ts');

const GB = 1024 ** 3;
const plain = (text) => text.replace(/ /g, ' ');
const year = new Date().getFullYear();
const quota = (extra) => ({ rule_id: 1, title: 'Игры', used_bytes: 12 * GB, limit_bytes: 35 * GB, resets_at: new Date(year, 5, 1, 12).toISOString(), checked_at: null, cut: false, sell: true, ...extra });

test('остаток квоты: сколько осталось и когда обновится', () => {
  const meter = quotaMeter(quota());
  assert.deepEqual([plain(meter.used), plain(meter.limit), plain(meter.left), plain(meter.tail), meter.out], ['12 ГБ', '35 ГБ', '23 ГБ', 'обновится 1 июня', false]);
  assert.equal(meter.checked, null);
});

test('снятые серверы: когда вернутся', () => {
  const meter = quotaMeter(quota({ used_bytes: 36 * GB, cut: true }));
  assert.equal(plain(meter.tail), 'серверы вернутся 1 июня');
  assert.equal(meter.share, 1);
  assert.equal(meter.out, true);
});

test('перед оплатой названа квота, а не трафик подписки', () => {
  const offer = { packs: [], limit_bytes: null, used_bytes: null, extra_bytes: 0, leftover: 'burn', reset: 'no_reset', quotas: [quota()] };
  assert.equal(plain(spentText(offer)), 'Игры: 12 ГБ из 35 ГБ, обновится 1 июня.');
  assert.match(leftoverText(offer), /к этой квоте/);
  assert.match(leftoverText({ ...offer, quotas: [quota(), quota({ rule_id: 2 })] }), /к каждой/);
  assert.match(leftoverText({ ...offer, quotas: [quota({ carry: true })] }), /не сгорит/);
  assert.match(leftoverText({ ...offer, quotas: [quota({ carry: true }), quota({ rule_id: 2 })] }), /сгорит, когда/);
  assert.equal(doneText({ kind: 'traffic', gb: 10, quota: true }), 'Готово, к квоте прибавлено 10 ГБ.');
  assert.match(spentText({ ...offer, quotas: undefined, used_bytes: GB, limit_bytes: 2 * GB }), /^Израсходовано/);
});

test('отказ от устройства: лимит сразу или после оплаченного срока', () => {
  const removal = { included: 3, extra_now: 1, limit_after: 3 };
  assert.match(plain(removalText(removal)), /^Лимит сразу станет 3 устройства\./);
  const held = plain(removalText({ ...removal, limit_after: 5, held: { until: new Date(2027, 0, 5, 12).toISOString(), limit_later: 3 } }));
  assert.match(held, /^До 5 января 2027 останется 5 устройств: этот срок уже оплачен\. Потом — 3 устройства\./);
});
