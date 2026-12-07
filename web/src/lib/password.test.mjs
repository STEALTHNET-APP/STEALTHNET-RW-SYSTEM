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

const { PASSWORD_MAX, PASSWORD_MIN, passwordFits, passwordHint, passwordSize } = await import('./password.ts');
const { inLang, loadEnglish } = await import('./i18n.ts');

await loadEnglish();

const plain = (hint) => ({ ...hint, text: hint.text.replaceAll('\u00a0', ' ') });

test('the rule is the one the server checks', () => {
  assert.equal(PASSWORD_MIN, 10);
  assert.equal(PASSWORD_MAX, 256);
});

test('characters are counted like the server counts them', () => {
  assert.equal(passwordSize('пароль'), 6);
  assert.equal(passwordSize('😀😀😀😀😀'), 5);
  assert.equal(passwordFits('😀'.repeat(5)), false);
  assert.equal(passwordFits('😀'.repeat(10)), true);
});

test('both bounds are allowed, one step past them is not', () => {
  assert.equal(passwordFits(''), false);
  assert.equal(passwordFits('a'.repeat(9)), false);
  assert.equal(passwordFits('a'.repeat(10)), true);
  assert.equal(passwordFits('п'.repeat(256)), true);
  assert.equal(passwordFits('п'.repeat(257)), false);
});

test('an empty field shows the rule without alarm', () => {
  assert.deepEqual(plain(passwordHint('')), { text: 'Минимум 10 символов', bad: false });
});

test('a short password turns the rule red', () => {
  assert.deepEqual(plain(passwordHint('abc123')), { text: 'Минимум 10 символов', bad: true });
  assert.deepEqual(plain(passwordHint('a'.repeat(9))), { text: 'Минимум 10 символов', bad: true });
});

test('a long enough password calms the rule down', () => {
  assert.deepEqual(plain(passwordHint('a'.repeat(10))), { text: 'Минимум 10 символов', bad: false });
  assert.deepEqual(plain(passwordHint('п'.repeat(256))), { text: 'Минимум 10 символов', bad: false });
});

test('a too long password names the upper bound', () => {
  assert.deepEqual(plain(passwordHint('п'.repeat(257))), { text: 'Максимум 256 символов', bad: true });
});

test('the current password typed again as the new one is flagged', () => {
  assert.deepEqual(plain(passwordHint('пароль-лены-1', 'пароль-лены-1')), { text: 'Новый пароль совпадает с текущим', bad: true });
  assert.deepEqual(plain(passwordHint('пароль-лены-2', 'пароль-лены-1')), { text: 'Минимум 10 символов', bad: false });
  assert.deepEqual(plain(passwordHint('пароль-лены-1', '')), { text: 'Минимум 10 символов', bad: false });
  assert.deepEqual(plain(passwordHint('', '')), { text: 'Минимум 10 символов', bad: false });
});

test('the rule reads in English too', () => {
  inLang('en', () => {
    assert.deepEqual(plain(passwordHint('abc')), { text: 'At least 10 characters', bad: true });
    assert.deepEqual(plain(passwordHint('п'.repeat(300))), { text: 'At most 256 characters', bad: true });
    assert.deepEqual(plain(passwordHint('пароль-лены-1', 'пароль-лены-1')), { text: 'The new password is the same as the current one', bad: true });
  });
});
