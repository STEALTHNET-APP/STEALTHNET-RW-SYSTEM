import { test } from 'node:test';
import assert from 'node:assert/strict';
import { generateKeyPairSync, randomFillSync } from 'node:crypto';
import { happCrypt4, happLink, pkcs1Encrypt } from './happ.ts';

const b64u = (s) => Uint8Array.from(Buffer.from(s, 'base64url'));
const big = (bytes) => BigInt('0x' + Buffer.from(bytes).toString('hex'));
const modPow = (b, e, m) => {
  let r = 1n;
  b %= m;
  for (; e > 0n; e >>= 1n) {
    if (e & 1n) r = (r * b) % m;
    b = (b * b) % m;
  }
  return r;
};
const random = (bytes) => randomFillSync(bytes);

test('PKCS#1 v1.5: расшифровка закрытым ключом возвращает исходную ссылку', () => {
  const { privateKey } = generateKeyPairSync('rsa', { modulusLength: 2048 });
  const jwk = privateKey.export({ format: 'jwk' });
  const n = b64u(jwk.n);
  const url = 'https://sub.lucky-internet.com/qKJ_SeKmw4tQm5hB';
  for (let i = 0; i < 5; i++) {
    const sealed = pkcs1Encrypt(new TextEncoder().encode(url), n, 65537n, random);
    assert.equal(sealed.length, n.length);
    const m = modPow(big(sealed), big(b64u(jwk.d)), big(n));
    const em = Buffer.from(m.toString(16).padStart(n.length * 2, '0'), 'hex');
    assert.equal(em[0], 0);
    assert.equal(em[1], 2);
    const sep = em.indexOf(0, 2);
    assert.ok(sep >= 10, 'не меньше 8 байт случайного заполнения');
    assert.ok(!em.subarray(2, sep).includes(0));
    assert.equal(em.subarray(sep + 1).toString('utf8'), url);
  }
});

test('слишком длинное сообщение не шифруется', () => {
  const { privateKey } = generateKeyPairSync('rsa', { modulusLength: 1024 });
  const n = b64u(privateKey.export({ format: 'jwk' }).n);
  assert.equal(pkcs1Encrypt(new Uint8Array(n.length - 10), n, 65537n, random), null);
});

test('ссылка Happ: crypt4 на 512 байт, каждый раз разная', () => {
  const a = happCrypt4('https://sub.lucky-internet.com/abc', random);
  const b = happCrypt4('https://sub.lucky-internet.com/abc', random);
  assert.match(a, /^happ:\/\/crypt4\/[A-Za-z0-9+/]+=*$/);
  assert.equal(Buffer.from(a.slice('happ://crypt4/'.length), 'base64').length, 512);
  assert.notEqual(a, b);
});

test('кнопка Happ получает crypt4, остальные приложения — обычную ссылку', () => {
  const url = 'https://sub.lucky-internet.com/abc';
  assert.match(happLink('happ://add/{url}', url, random), /^happ:\/\/crypt4\//);
  assert.equal(happLink('hiddify://import/{url}#{name}', url, random), null);
  assert.equal(happLink('incy://add/{url}', url, random), null);
  assert.equal(happLink('happ://add/{url}?x=1', url, random), null);
});
