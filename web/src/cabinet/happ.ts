// Happ "crypto links": the subscription URL encrypted with Happ's public RSA key
// (PKCS#1 v1.5, base64), the same thing remnawave-subscription-page and Bedolaga
// hand out. Happ on Windows does not accept happ://add/https://… from the browser,
// but it does accept happ://crypt4/….

// Modulus of Happ's v4 public key (base64url), exponent 65537.
const HAPP_V4_N =
  '3UZ0M3L4K-WjM3vkbQnzozHg_cRbEXvQ6i4A8RVN4OM3rK9kU01FdjyoIgywve8OEKsFnVwERZAQZ1Trv60BhmaM76QQEE-EUlIOL9EpwKWGtTL5lYC1sT9XJMNP3_CI0gP5wwQI88cY_xedpOEBW72EmOOShHUm_b_3m-HPmqwc4ugKj5zWV5SyiT829aFA5DxSjmIIFBAms7DafmSqLFTYIQL5cShDY2u-_sqyAw9yZIOoqW2TFIgIHhLPWek_ocDU7zyOrlu1E0SmcQQbLFqHq02fsnH6IcqTv3N5Adb_CkZDDQ6HvQVBmqbKZKf7ZdXkqsc_Zw27xhG7OfXCtUmWsiL7zA-KoTd3avyOh93Q9ju4UQsHthL3Gs4vECYOCS9dsXXSHEY_1ngU_hjOWFF8QEE_rYV6nA4PTyUvo5RsctSQL_9DJX7XNh3zngvif8LsCN2MPvx6X-zLouBXzgBkQ9DFfZAGLWf9TR7KVjZC_3NsuUCDoAOcpmN8pENBbeB0puiKMMWSvll36-2MYR1Xs0MgT8Y9TwhE2-TnnTJOhzmHi_BxiUlY_w2E0s4ax9GHAmX0wyF4zeV7kDkcvHuEdc0d7vDmdw0oqCqWj0Xwq86HfORu6tm1A8uRATjb4SzjTKclKuoElVAVa5Jooh_uZMozC65SmDw-N5p6Su8';
const HAPP_V4_E = 65537n;

export const HAPP_ADD_LINK = 'happ://add/{url}';

type Random = (bytes: Uint8Array<ArrayBuffer>) => ArrayLike<number>;

const defaultRandom: Random = (bytes) => crypto.getRandomValues(bytes);

function fromBase64Url(text: string): Uint8Array {
  const b64 = text.replace(/-/g, '+').replace(/_/g, '/');
  const bin = atob(b64 + '='.repeat((4 - (b64.length % 4)) % 4));
  return Uint8Array.from(bin, (c) => c.charCodeAt(0));
}

function toBase64(bytes: Uint8Array): string {
  let bin = '';
  for (const b of bytes) {
    bin += String.fromCharCode(b);
  }
  return btoa(bin);
}

function toBigInt(bytes: Uint8Array): bigint {
  let n = 0n;
  for (const b of bytes) {
    n = (n << 8n) | BigInt(b);
  }
  return n;
}

function toBytes(n: bigint, length: number): Uint8Array {
  const out = new Uint8Array(length);
  for (let i = length - 1; i >= 0; i--) {
    out[i] = Number(n & 0xffn);
    n >>= 8n;
  }
  return out;
}

function modPow(base: bigint, exp: bigint, mod: bigint): bigint {
  let result = 1n;
  base %= mod;
  while (exp > 0n) {
    if (exp & 1n) {
      result = (result * base) % mod;
    }
    base = (base * base) % mod;
    exp >>= 1n;
  }
  return result;
}

/** RSAES-PKCS1-v1_5 encryption (RFC 8017, 7.2.1) with a raw public key. */
export function pkcs1Encrypt(message: Uint8Array, modulus: Uint8Array, exponent: bigint, random: Random = defaultRandom): Uint8Array | null {
  const k = modulus.length;
  if (message.length > k - 11) {
    return null;
  }
  const ps = new Uint8Array(k - 3 - message.length);
  let filled = 0;
  while (filled < ps.length) {
    const chunk = random(new Uint8Array(ps.length - filled));
    for (let i = 0; i < chunk.length && filled < ps.length; i++) {
      const b = chunk[i] ?? 0;
      if (b !== 0) {
        ps[filled++] = b;
      }
    }
  }
  const em = new Uint8Array(k);
  em[1] = 2;
  em.set(ps, 2);
  em.set(message, 3 + ps.length);
  const c = modPow(toBigInt(em), exponent, toBigInt(modulus));
  return toBytes(c, k);
}

/** happ://crypt4/<base64> for a subscription URL, or null if it cannot be built. */
export function happCrypt4(url: string, random: Random = defaultRandom): string | null {
  try {
    const sealed = pkcs1Encrypt(new TextEncoder().encode(url), fromBase64Url(HAPP_V4_N), HAPP_V4_E, random);
    return sealed ? 'happ://crypt4/' + toBase64(sealed) : null;
  } catch {
    return null;
  }
}

/** Crypto link for the standard Happ "add" template, null for every other link. */
export function happLink(link: string, url: string, random: Random = defaultRandom): string | null {
  return link.trim() === HAPP_ADD_LINK ? happCrypt4(url, random) : null;
}
