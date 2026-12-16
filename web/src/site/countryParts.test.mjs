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

const { inLang, loadEnglish } = await import('../lib/i18n.ts');
const { countryParts } = await import('./countryParts.ts');
const { everywhere, normalizeBlocks, localize, findBlock, serverLines } = await import('./landingModel.ts');
await loadEnglish();

const offer = (countries) => ({ tariff: { id: 1, name: 'Стандарт', devices: { included: 5, extra: null }, traffic: { limit_bytes: null, reset: 'no_reset' } }, periods: [], countries });
const codes = (parts) => parts.filter((part) => part.code).map((part) => part.code);
const joined = (parts) => parts.map((part) => part.text).join('');

test('флаг встаёт у каждой страны, текст фразы не меняется', () => {
  for (const lang of ['ru', 'en']) {
    inLang(lang, () => {
      for (const countries of [['NL'], ['NL', 'FI'], ['US', 'DE', 'GB'], ['NL', 'IS', 'DE']]) {
        const phrase = everywhere(offer(countries));
        const parts = countryParts(phrase, countries);
        assert.equal(joined(parts), phrase);
        assert.deepEqual(codes(parts), countries);
        const [line] = serverLines([offer(countries)]);
        const listed = countryParts(line.text, line.countries);
        assert.equal(joined(listed), line.text);
        assert.deepEqual(codes(listed), countries);
      }
    });
  }
});

test('в тексте без стран флагов нет', () => {
  assert.deepEqual(countryParts('Во всех вариантах: 5 устройств.', ['NL']), [{ text: 'Во всех вариантах: 5 устройств.', code: null }]);
  assert.deepEqual(countryParts('', ['NL']), []);
});

test('флаги на лендинге выключены, пока их не включили', () => {
  const flags = (raw, kind) => findBlock(localize(normalizeBlocks(raw), 'ru'), kind).flags;
  assert.notEqual(flags([], 'plans'), true);
  assert.notEqual(flags([], 'servers'), true);
  assert.equal(flags([{ kind: 'plans', flags: true }], 'plans'), true);
  assert.equal(flags([{ kind: 'servers', flags: true }], 'servers'), true);
});
